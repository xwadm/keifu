//! Git 操作 (checkout, merge, rebase, 分支操作)

use std::process::Command;

use anyhow::{bail, Context, Result};
use git2::{BranchType, Oid, Repository};

/// 检出分支
pub fn checkout_branch(repo: &Repository, branch_name: &str) -> Result<()> {
    let branch = repo
        .find_branch(branch_name, BranchType::Local)
        .context(format!("未找到分支 '{}'", branch_name))?;

    let reference = branch.get();
    let commit = reference.peel_to_commit()?;
    let tree = commit.tree()?;

    repo.checkout_tree(tree.as_object(), None)?;
    repo.set_head(reference.name().unwrap())?;

    Ok(())
}

/// 检出提交（分离头指针）
pub fn checkout_commit(repo: &Repository, oid: Oid) -> Result<()> {
    let commit = repo.find_commit(oid).context("未找到提交")?;
    let tree = commit.tree()?;

    repo.checkout_tree(tree.as_object(), None)?;
    repo.set_head_detached(oid)?;

    Ok(())
}

/// 检出远程分支（创建并跟踪本地分支）
pub fn checkout_remote_branch(repo: &Repository, remote_branch: &str) -> Result<()> {
    // 从 "origin/branch-name" 中提取 "branch-name"
    let local_name = remote_branch
        .strip_prefix("origin/")
        .context("远程分支格式无效")?;

    // 查找远程分支
    let remote_ref = repo
        .find_branch(remote_branch, BranchType::Remote)
        .context(format!("未找到远程分支 '{}'", remote_branch))?;

    let remote_commit = remote_ref.get().peel_to_commit()?;
    let remote_oid = remote_commit.id();
    let tree = remote_commit.tree()?;

    // 检查是否存在同名的本地分支
    if let Ok(local_branch) = repo.find_branch(local_name, BranchType::Local) {
        // 通过 peel_to_commit() 获取 OID 来进行可靠比较
        let local_commit = local_branch.get().peel_to_commit()?;
        let local_oid = local_commit.id();
        if local_oid == remote_oid {
            // 本地和远程指向同一提交 -> 检出本地分支
            return checkout_branch(repo, local_name);
        } else {
            // 指向不同提交 -> 更新本地分支并检出
            // 等效于: git checkout -B local_name origin/xxx
            let is_current_branch = local_branch.is_head();
            drop(local_branch); // 释放分支引用

            let refname = format!("refs/heads/{}", local_name);
            if is_current_branch {
                // 无法用 repo.branch() 强制更新当前分支
                // 检出后直接更新引用
                repo.checkout_tree(tree.as_object(), None)?;
                repo.reference(&refname, remote_oid, true, "Update to remote")?;
            } else {
                repo.branch(local_name, &remote_commit, true)?; // force=true 强制覆盖
                repo.checkout_tree(tree.as_object(), None)?;
                repo.set_head(&refname)?;
            }
            return Ok(());
        }
    }

    // 无本地分支 -> 创建并跟踪
    let mut local_branch = repo
        .branch(local_name, &remote_commit, false)
        .context(format!("创建本地分支 '{}' 失败", local_name))?;

    // 设置上游
    local_branch.set_upstream(Some(remote_branch))?;

    // 检出
    repo.checkout_tree(tree.as_object(), None)?;
    repo.set_head(&format!("refs/heads/{}", local_name))?;

    Ok(())
}

/// 创建新分支
pub fn create_branch(repo: &Repository, branch_name: &str, from_oid: Oid) -> Result<()> {
    let commit = repo.find_commit(from_oid).context("未找到提交")?;

    repo.branch(branch_name, &commit, false)
        .context(format!("创建分支 '{}' 失败", branch_name))?;

    Ok(())
}

/// 删除分支
pub fn delete_branch(repo: &Repository, branch_name: &str) -> Result<()> {
    let mut branch = repo
        .find_branch(branch_name, BranchType::Local)
        .context(format!("未找到分支 '{}'", branch_name))?;

    if branch.is_head() {
        bail!("无法删除当前分支");
    }

    branch.delete()?;
    Ok(())
}

/// 执行合并
pub fn merge_branch(repo: &Repository, branch_name: &str) -> Result<()> {
    let branch = repo
        .find_branch(branch_name, BranchType::Local)
        .context(format!("未找到分支 '{}'", branch_name))?;

    let reference = branch.get();
    let annotated_commit = repo.reference_to_annotated_commit(reference)?;

    let (analysis, _) = repo.merge_analysis(&[&annotated_commit])?;

    if analysis.is_up_to_date() {
        return Ok(());
    }

    if analysis.is_fast_forward() {
        // 快进合并
        let target_oid = reference.target().unwrap();
        let target_commit = repo.find_commit(target_oid)?;
        let tree = target_commit.tree()?;

        repo.checkout_tree(tree.as_object(), None)?;

        let mut head_ref = repo.head()?;
        head_ref.set_target(target_oid, &format!("Fast-forward merge: {}", branch_name))?;

        return Ok(());
    }

    if analysis.is_normal() {
        // 普通合并
        repo.merge(&[&annotated_commit], None, None)?;

        if repo.index()?.has_conflicts() {
            bail!("发生合并冲突，请手动解决。");
        }

        // 创建合并提交
        let signature = repo.signature()?;
        let head = repo.head()?;
        let head_commit = head.peel_to_commit()?;
        let merge_commit = repo.find_commit(annotated_commit.id())?;
        let tree_oid = repo.index()?.write_tree()?;
        let tree = repo.find_tree(tree_oid)?;

        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            &format!("Merge branch '{}'", branch_name),
            &tree,
            &[&head_commit, &merge_commit],
        )?;

        repo.cleanup_state()?;
    }

    Ok(())
}

/// 执行变基（简单实现）
pub fn rebase_branch(repo: &Repository, onto_branch: &str) -> Result<()> {
    let onto = repo
        .find_branch(onto_branch, BranchType::Local)
        .context(format!("未找到分支 '{}'", onto_branch))?;

    let onto_annotated = repo.reference_to_annotated_commit(onto.get())?;

    let mut rebase = repo.rebase(None, Some(&onto_annotated), None, None)?;

    while let Some(op) = rebase.next() {
        let _operation = op?;
        let signature = repo.signature()?;
        rebase.commit(None, &signature, None)?;
    }

    rebase.finish(None)?;

    Ok(())
}

/// 通过 git 命令从 origin 远程获取
pub fn fetch_origin(repo_path: &str) -> Result<()> {
    let output = Command::new("git")
        .args(["fetch", "origin"])
        .current_dir(repo_path)
        .output()
        .context("执行 git fetch 失败")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git fetch 失败: {}", stderr.trim());
    }

    Ok(())
}