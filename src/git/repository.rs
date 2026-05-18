//! 仓库操作封装

use std::path::Path;
use std::time::SystemTime;

use anyhow::{Context, Result};
use git2::Repository;

use git2::Oid;

use super::{BranchInfo, CommitInfo};

pub struct GitRepository {
    pub repo: Repository,
    pub path: String,
}

impl GitRepository {
    /// 从当前目录发现仓库
    pub fn discover() -> Result<Self> {
        let repo = Repository::discover(".")
            .context("未找到 Git 仓库，请在 Git 仓库内运行。")?;
        let path = repo
            .workdir()
            .unwrap_or_else(|| repo.path())
            .to_string_lossy()
            .to_string();
        Ok(Self { repo, path })
    }

    /// 从指定路径打开仓库
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let repo = Repository::open(path.as_ref())
            .context("指定路径未找到 Git 仓库。")?;
        let path_str = repo
            .workdir()
            .unwrap_or_else(|| repo.path())
            .to_string_lossy()
            .to_string();
        Ok(Self {
            repo,
            path: path_str,
        })
    }

    /// 获取提交历史（最新提交在前）
    pub fn get_commits(&self, max_count: usize) -> Result<Vec<CommitInfo>> {
        let mut revwalk = self.repo.revwalk()?;
        revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;

        // 包含所有分支
        for branch_result in self.repo.branches(None)? {
            let (branch, _) = branch_result?;
            if let Some(oid) = branch.get().target() {
                revwalk.push(oid)?;
            }
        }

        let mut commits = Vec::new();
        for oid_result in revwalk.take(max_count) {
            let oid = oid_result?;
            let commit = self.repo.find_commit(oid)?;
            commits.push(CommitInfo::from_git2_commit(&commit));
        }

        Ok(commits)
    }

    /// 获取分支列表
    pub fn get_branches(&self) -> Result<Vec<BranchInfo>> {
        BranchInfo::list_all(&self.repo)
    }

    /// 获取当前 HEAD 名称
    pub fn head_name(&self) -> Option<String> {
        self.repo
            .head()
            .ok()
            .and_then(|h| h.shorthand().map(|s| s.to_string()))
    }

    /// 获取当前 HEAD 提交的 OID
    pub fn head_oid(&self) -> Option<Oid> {
        self.repo
            .head()
            .ok()
            .and_then(|h| h.peel_to_commit().ok())
            .map(|c| c.id())
    }

    /// 获取工作树状态（暂存区与未暂存的更改，不含未跟踪文件）
    /// 若无更改则返回 None
    pub fn get_working_tree_status(&self) -> Result<Option<WorkingTreeStatus>> {
        let mut opts = git2::StatusOptions::new();
        opts.include_untracked(false).include_ignored(false);

        let statuses = self.repo.statuses(Some(&mut opts))?;

        let mut file_paths = Vec::new();

        for entry in statuses.iter() {
            let status = entry.status();

            // 暂存的更改 (INDEX_*)
            let is_staged = status.intersects(
                git2::Status::INDEX_NEW
                    | git2::Status::INDEX_MODIFIED
                    | git2::Status::INDEX_DELETED
                    | git2::Status::INDEX_RENAMED
                    | git2::Status::INDEX_TYPECHANGE,
            );

            // 未暂存的更改 (WT_*)
            let is_unstaged = status.intersects(
                git2::Status::WT_MODIFIED
                    | git2::Status::WT_DELETED
                    | git2::Status::WT_RENAMED
                    | git2::Status::WT_TYPECHANGE,
            );

            if is_staged || is_unstaged {
                if let Some(path) = entry.path() {
                    file_paths.push(path.to_string());
                }
            }
        }

        if file_paths.is_empty() {
            Ok(None)
        } else {
            file_paths.sort();
            let file_count = file_paths.len();

            // 根据所有更改文件的修改时间计算哈希值
            let workdir = self.repo.workdir().unwrap_or_else(|| self.repo.path());
            let mtime_hash: u128 = file_paths
                .iter()
                .filter_map(|path| {
                    let full_path = workdir.join(path);
                    std::fs::metadata(&full_path)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis())
                })
                .sum();

            Ok(Some(WorkingTreeStatus {
                file_count,
                file_paths,
                mtime_hash,
            }))
        }
    }
}

/// 工作树状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingTreeStatus {
    pub file_count: usize,
    /// 排序后的更改文件路径列表（用作缓存键）
    pub file_paths: Vec<String>,
    /// 文件修改时间毫秒级求和（用作内容变更的缓存键）
    pub mtime_hash: u128,
}