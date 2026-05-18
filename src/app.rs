//! 应用程序状态管理

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Instant;

use anyhow::Result;
use ratatui::widgets::ListState;

use git2::Oid;

use crate::{
    action::Action,
    config::Config,
    git::{
        build_graph,
        graph::GraphLayout,
        operations::{
            checkout_branch, checkout_commit, checkout_remote_branch, create_branch, delete_branch,
            fetch_origin, merge_branch, rebase_branch,
        },
        BranchInfo, CommitDiffInfo, CommitInfo, GitRepository, WorkingTreeStatus,
    },
    search::{fuzzy_search_branches, FuzzySearchResult},
};

/// 过滤分支名称，排除存在匹配本地分支的远程分支
/// 按顺序返回分支：本地分支在前，然后是仅远程的分支
fn filter_remote_duplicates(branch_names: &[String]) -> Vec<&str> {
    use std::collections::HashSet;

    let local_branches: HashSet<&str> = branch_names
        .iter()
        .filter(|n| !n.starts_with("origin/"))
        .map(|s| s.as_str())
        .collect();

    branch_names
        .iter()
        .filter(|name| {
            if let Some(local_name) = name.strip_prefix("origin/") {
                !local_branches.contains(local_name)
            } else {
                true
            }
        })
        .map(|s| s.as_str())
        .collect()
}

/// 应用程序模式
#[derive(Debug, Clone)]
pub enum AppMode {
    Normal,
    Help,
    Input {
        title: String,
        input: String,
        action: InputAction,
    },
    Confirm {
        message: String,
        action: ConfirmAction,
    },
    Error {
        message: String,
    },
}

/// 输入操作类型
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    CreateBranch,
    Search,
}

/// 确认操作类型
#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeleteBranch(String),
    Merge(String),
    Rebase(String),
}

/// 异步差异计算的结果
struct DiffResult {
    oid: Oid,
    diff: Option<CommitDiffInfo>,
}

/// 分支搜索功能的搜索状态
#[derive(Debug, Clone, Default)]
struct SearchState {
    /// 模糊搜索结果（按分数排序）
    fuzzy_matches: Vec<FuzzySearchResult>,
    /// 下拉列表中的选中索引（无结果时为 None）
    dropdown_selection: Option<usize>,
    /// 搜索开始前的位置（用于取消时恢复）
    original_position: Option<usize>,
    /// 搜索开始前的原始节点选择
    original_node: Option<usize>,
}

impl SearchState {
    /// 在下拉列表中向上移动选中项（支持循环）
    fn select_up(&mut self) {
        if self.fuzzy_matches.is_empty() {
            return;
        }
        self.dropdown_selection = Some(match self.dropdown_selection {
            Some(0) | None => self.fuzzy_matches.len() - 1,
            Some(idx) => idx - 1,
        });
    }

    /// 在下拉列表中向下移动选中项（支持循环）
    fn select_down(&mut self) {
        if self.fuzzy_matches.is_empty() {
            return;
        }
        let last_idx = self.fuzzy_matches.len() - 1;
        self.dropdown_selection = Some(match self.dropdown_selection {
            Some(idx) if idx < last_idx => idx + 1,
            _ => 0,
        });
    }

    /// 获取当前选中的结果
    fn selected_result(&self) -> Option<&FuzzySearchResult> {
        self.dropdown_selection
            .and_then(|idx| self.fuzzy_matches.get(idx))
    }

    /// 结果更新后将下拉选中项限制在有效范围内
    fn clamp_selection(&mut self) {
        if self.fuzzy_matches.is_empty() {
            self.dropdown_selection = None;
        } else if let Some(idx) = self.dropdown_selection {
            if idx >= self.fuzzy_matches.len() {
                self.dropdown_selection = Some(self.fuzzy_matches.len() - 1);
            }
        } else {
            // 如果有结果则自动选择第一个
            self.dropdown_selection = Some(0);
        }
    }
}

/// 应用程序状态
pub struct App {
    pub mode: AppMode,
    pub repo: GitRepository,
    pub repo_path: String,
    pub head_name: Option<String>,

    // 数据
    pub commits: Vec<CommitInfo>,
    pub branches: Vec<BranchInfo>,
    pub graph_layout: GraphLayout,

    // UI 状态
    pub graph_list_state: ListState,

    // 分支选择状态
    /// 所有分支的 (节点索引, 分支名称) 列表
    pub branch_positions: Vec<(usize, String)>,
    /// 当前选中的分支位置索引
    pub selected_branch_position: Option<usize>,

    // 搜索状态
    search_state: SearchState,

    // 差异缓存（异步加载）
    diff_cache: Option<CommitDiffInfo>,
    diff_cache_oid: Option<Oid>,
    diff_loading_oid: Option<Oid>,
    diff_receiver: Option<Receiver<DiffResult>>,

    // 未提交差异缓存
    uncommitted_diff_cache: Option<CommitDiffInfo>,
    uncommitted_diff_loading: bool,
    uncommitted_diff_receiver: Option<Receiver<Option<CommitDiffInfo>>>,
    /// 缓存键：缓存时的工作树状态（用于失效判断）
    uncommitted_cache_key: Option<WorkingTreeStatus>,

    // 标志
    pub should_quit: bool,

    // 带自动清除的状态消息
    message: Option<String>,
    message_time: Option<std::time::Instant>,

    // 异步获取
    fetch_receiver: Option<Receiver<Result<(), String>>>,
    /// 是否抑制获取失败的错误对话框（用于自动获取）
    fetch_silent: bool,

    // 自动刷新状态
    config: Config,
    last_refresh_time: Instant,
    last_fetch_time: Instant,
}

impl App {
    /// 创建新的应用程序
    pub fn new() -> Result<Self> {
        let config = Config::load();
        let now = Instant::now();

        let repo = GitRepository::discover()?;
        let repo_path = repo.path.clone();
        let head_name = repo.head_name();

        let commits = repo.get_commits(500)?;
        let branches = repo.get_branches()?;
        let uncommitted_count = repo
            .get_working_tree_status()
            .ok()
            .flatten()
            .map(|s| s.file_count);
        let head_commit_oid = repo.head_oid();
        let graph_layout = build_graph(&commits, &branches, uncommitted_count, head_commit_oid);

        let mut graph_list_state = ListState::default();
        graph_list_state.select(Some(0));

        // 构建分支位置
        let branch_positions = Self::build_branch_positions(&graph_layout);

        // 确定初始分支选择
        // 如果存在未提交节点（索引 0），则不选中任何分支
        // 否则，选择第一个分支（若存在）
        let has_uncommitted_node = graph_layout
            .nodes
            .first()
            .is_some_and(|node| node.is_uncommitted);
        let selected_branch_position = if has_uncommitted_node || branch_positions.is_empty() {
            None
        } else {
            Some(0)
        };

        Ok(Self {
            mode: AppMode::Normal,
            repo,
            repo_path,
            head_name,
            commits,
            branches,
            graph_layout,
            graph_list_state,
            branch_positions,
            selected_branch_position,
            search_state: SearchState::default(),
            diff_cache: None,
            diff_cache_oid: None,
            diff_loading_oid: None,
            diff_receiver: None,
            uncommitted_diff_cache: None,
            uncommitted_diff_loading: false,
            uncommitted_diff_receiver: None,
            uncommitted_cache_key: None,
            should_quit: false,
            message: None,
            message_time: None,
            fetch_receiver: None,
            fetch_silent: false,
            config,
            last_refresh_time: now,
            last_fetch_time: now,
        })
    }

    /// 配置的滚动归一化（每个滚轮刻度的滚动事件数）
    pub fn scroll_events_per_notch(&self) -> Option<i32> {
        self.config.scroll.events_per_notch
    }

    /// 清除所有差异缓存
    fn clear_all_diff_caches(&mut self) {
        self.diff_cache = None;
        self.diff_cache_oid = None;
        self.diff_loading_oid = None;
        self.diff_receiver = None;
        self.clear_uncommitted_diff_cache();
    }

    /// 仅清除未提交差异缓存
    fn clear_uncommitted_diff_cache(&mut self) {
        self.uncommitted_diff_cache = None;
        self.uncommitted_diff_loading = false;
        self.uncommitted_diff_receiver = None;
        self.uncommitted_cache_key = None;
    }

    /// 刷新仓库数据
    /// 若 `force` 为 true，则始终清除差异缓存（用于手动刷新）
    /// 若 `force` 为 false，则在选择相同内容时保留缓存（用于自动刷新）
    pub fn refresh(&mut self, force: bool) -> Result<()> {
        // 保存当前选中状态以便恢复
        let was_uncommitted_selected = self
            .graph_list_state
            .selected()
            .and_then(|idx| self.graph_layout.nodes.get(idx))
            .is_some_and(|node| node.is_uncommitted);

        let prev_branch_name = self
            .selected_branch_position
            .and_then(|pos| self.branch_positions.get(pos))
            .map(|(_, name)| name.clone());

        // 获取工作树状态并复用
        let working_tree_status = self.repo.get_working_tree_status().ok().flatten();
        let uncommitted_count = working_tree_status.as_ref().map(|s| s.file_count);

        self.commits = self.repo.get_commits(500)?;
        self.branches = self.repo.get_branches()?;
        let head_commit_oid = self.repo.head_oid();
        self.graph_layout = build_graph(
            &self.commits,
            &self.branches,
            uncommitted_count,
            head_commit_oid,
        );
        self.head_name = self.repo.head_name();

        // 重建分支位置
        self.branch_positions = Self::build_branch_positions(&self.graph_layout);

        // 恢复选中状态
        // 检查未提交节点在新图中是否仍然存在
        let has_uncommitted_node = self
            .graph_layout
            .nodes
            .first()
            .is_some_and(|node| node.is_uncommitted);

        if was_uncommitted_selected && has_uncommitted_node {
            // 恢复未提交节点选中
            self.graph_list_state.select(Some(0));
            self.selected_branch_position = None;
        } else {
            // 如果分支仍然存在则恢复分支选中
            self.selected_branch_position = prev_branch_name
                .and_then(|name| self.branch_positions.iter().position(|(_, n)| n == &name));

            // 将节点选中与分支选中同步
            if let Some(pos) = self.selected_branch_position {
                if let Some((node_idx, _)) = self.branch_positions.get(pos) {
                    self.graph_list_state.select(Some(*node_idx));
                }
            }
        }

        // 根据 force 标志处理差异缓存
        if force {
            self.clear_all_diff_caches();
        } else {
            // 自动刷新：智能缓存——仅在选中内容变化时清除
            let selected_oid = self
                .graph_list_state
                .selected()
                .and_then(|idx| self.graph_layout.nodes.get(idx))
                .and_then(|n| n.commit.as_ref())
                .map(|c| c.oid);

            // 如果同一提交仍然选中，则保留提交差异缓存
            if self.diff_cache_oid != selected_oid {
                self.diff_cache = None;
                self.diff_cache_oid = None;
                self.diff_loading_oid = None;
                self.diff_receiver = None;
            }

            // 仅在以下条件满足时保留未提交差异缓存：
            // 1. 未提交节点仍被选中（was_uncommitted_selected && has_uncommitted_node）
            // 2. 工作树状态未发生变化（相同文件和修改时间）
            let uncommitted_still_selected = was_uncommitted_selected && has_uncommitted_node;
            if !uncommitted_still_selected || self.uncommitted_cache_key != working_tree_status {
                self.clear_uncommitted_diff_cache();
            }
        }

        // 刷新时清除搜索状态以避免过期索引
        // 如果处于搜索模式则跳过，防止清除活动搜索结果
        if !self.is_in_search_mode() {
            self.search_state = SearchState::default();
        }

        // 限制选中范围
        let max_commit = self.graph_layout.nodes.len().saturating_sub(1);
        if let Some(selected) = self.graph_list_state.selected() {
            if selected > max_commit {
                self.graph_list_state.select(Some(max_commit));
            }
        }

        Ok(())
    }

    /// 根据给定查询更新模糊搜索结果
    fn update_fuzzy_search(&mut self, query: &str) {
        self.search_state.fuzzy_matches = fuzzy_search_branches(query, &self.branch_positions);
        self.search_state.clamp_selection();
    }

    /// 跳转到当前选中的搜索结果
    fn jump_to_search_result(&mut self) {
        let Some(result) = self.search_state.selected_result() else {
            return;
        };
        let branch_idx = result.branch_idx;
        let Some((node_idx, _)) = self.branch_positions.get(branch_idx) else {
            return;
        };

        self.selected_branch_position = Some(branch_idx);
        self.graph_list_state.select(Some(*node_idx));
    }

    /// 在开始搜索前保存当前位置
    fn save_search_position(&mut self) {
        self.search_state.original_position = self.selected_branch_position;
        self.search_state.original_node = self.graph_list_state.selected();
    }

    /// 恢复搜索前保存的位置（用于取消）
    fn restore_search_position(&mut self) {
        self.selected_branch_position = self.search_state.original_position;
        if let Some(node) = self.search_state.original_node {
            self.graph_list_state.select(Some(node));
        }
    }

    /// 获取当前搜索结果用于 UI 渲染
    pub fn search_results(&self) -> &[FuzzySearchResult] {
        &self.search_state.fuzzy_matches
    }

    /// 获取当前下拉选中索引
    pub fn search_selection(&self) -> Option<usize> {
        self.search_state.dropdown_selection
    }

    /// 检查当前是否处于搜索输入模式
    pub fn is_in_search_mode(&self) -> bool {
        matches!(
            &self.mode,
            AppMode::Input {
                action: InputAction::Search,
                ..
            }
        )
    }

    /// 跳转到当前检出的分支 (HEAD)
    fn jump_to_head(&mut self) {
        // 查找 HEAD 分支名称
        let Some(head_name) = &self.head_name else {
            return;
        };

        // 找到与 HEAD 匹配的分支位置索引
        let Some((branch_pos_idx, (node_idx, _))) = self
            .branch_positions
            .iter()
            .enumerate()
            .find(|(_, (_, name))| name == head_name)
        else {
            return;
        };

        self.selected_branch_position = Some(branch_pos_idx);
        self.graph_list_state.select(Some(*node_idx));
    }

    /// 检查异步获取是否已完成并处理结果
    pub fn update_fetch_status(&mut self) {
        let Some(rx) = &self.fetch_receiver else {
            return;
        };
        let Ok(fetch_result) = rx.try_recv() else {
            return;
        };

        let silent = self.fetch_silent;
        self.fetch_receiver = None;
        self.fetch_silent = false;

        match fetch_result {
            Ok(()) => {
                self.reset_timers();
                match self.refresh(true) {
                    Ok(()) => self.set_message("已从 origin 获取"),
                    Err(e) => self.show_error(format!("刷新失败: {e}")),
                }
            }
            Err(e) if !silent => self.show_error(e),
            Err(_) => {} // 静默模式：为自动获取抑制错误对话框
        }
    }

    /// 检查是否正在获取中
    pub fn is_fetching(&self) -> bool {
        self.fetch_receiver.is_some()
    }

    /// 检查并在间隔过去后执行自动刷新
    pub fn check_auto_refresh(&mut self) {
        if self.is_fetching() {
            return;
        }

        let now = Instant::now();
        let refresh_config = &self.config.refresh;

        // 自动获取（先检查，因为它包含刷新）
        if refresh_config.auto_fetch
            && now.duration_since(self.last_fetch_time).as_secs() >= refresh_config.fetch_interval
        {
            self.start_fetch(false, true); // silent=true 用于自动获取
            return;
        }

        // 自动刷新
        if refresh_config.auto_refresh
            && now.duration_since(self.last_refresh_time).as_secs()
                >= refresh_config.refresh_interval
        {
            let _ = self.refresh(false);
            self.last_refresh_time = now;
        }
    }

    /// 在后台启动获取
    /// 若 `show_message` 为 true，则显示 "正在从 origin 获取..."
    /// 若 `silent` 为 true，错误不会显示对话框（用于自动获取）
    fn start_fetch(&mut self, show_message: bool, silent: bool) {
        let (tx, rx) = mpsc::channel();
        let repo_path = self.repo_path.clone();

        thread::spawn(move || {
            let result = fetch_origin(&repo_path).map_err(|e| e.to_string());
            let _ = tx.send(result);
        });

        self.fetch_receiver = Some(rx);
        self.fetch_silent = silent;
        if show_message {
            self.set_message("正在从 origin 获取...");
        }
    }

    /// 重置两个计时器（在手动刷新/获取后调用）
    fn reset_timers(&mut self) {
        let now = Instant::now();
        self.last_refresh_time = now;
        self.last_fetch_time = now;
    }

    /// 设置状态消息（将在几秒后自动清除）
    pub fn set_message(&mut self, msg: impl Into<String>) {
        self.message = Some(msg.into());
        self.message_time = Some(std::time::Instant::now());
    }

    /// 获取当前消息（如果未过期，5 秒超时）
    pub fn get_message(&self) -> Option<&str> {
        const MESSAGE_TIMEOUT_SECS: u64 = 5;

        // 获取过程中不过期
        if self.is_fetching() {
            return self.message.as_deref();
        }

        let msg = self.message.as_deref()?;
        let time = self.message_time.as_ref()?;

        if time.elapsed().as_secs() < MESSAGE_TIMEOUT_SECS {
            Some(msg)
        } else {
            None
        }
    }

    /// 获取搜索匹配数量
    pub fn search_match_count(&self) -> usize {
        self.search_state.fuzzy_matches.len()
    }

    /// 更新选中提交的差异信息（异步）
    pub fn update_diff_cache(&mut self) {
        // 拉取已完成的提交差异结果
        if let Some(ref receiver) = self.diff_receiver {
            if let Ok(result) = receiver.try_recv() {
                self.diff_cache = result.diff;
                self.diff_cache_oid = Some(result.oid);
                self.diff_loading_oid = None;
                self.diff_receiver = None;
            }
        }

        // 拉取已完成的未提交差异结果
        if let Some(ref receiver) = self.uncommitted_diff_receiver {
            if let Ok(diff) = receiver.try_recv() {
                self.uncommitted_diff_cache = diff;
                self.uncommitted_diff_loading = false;
                self.uncommitted_diff_receiver = None;
            }
        }

        // 检查是否选中了未提交节点
        let selected_node = self
            .graph_list_state
            .selected()
            .and_then(|idx| self.graph_layout.nodes.get(idx));

        let Some(node) = selected_node else {
            return;
        };

        // 处理未提交节点
        if node.is_uncommitted {
            // 如果缓存已存在或正在加载则不做操作
            if self.uncommitted_diff_cache.is_some() || self.uncommitted_diff_loading {
                return;
            }

            // 在后台计算未提交差异
            let (tx, rx) = mpsc::channel();
            let repo_path = self.repo_path.clone();

            // 在开始计算前保存当前工作树状态作为缓存键
            self.uncommitted_cache_key = self.repo.get_working_tree_status().ok().flatten();

            self.uncommitted_diff_loading = true;
            self.uncommitted_diff_receiver = Some(rx);

            thread::spawn(move || {
                let diff = git2::Repository::open(&repo_path)
                    .ok()
                    .and_then(|repo| CommitDiffInfo::from_working_tree(&repo).ok());

                let _ = tx.send(diff);
            });
            return;
        }

        // 处理常规提交节点
        let Some(commit) = &node.commit else {
            return;
        };

        let oid = commit.oid;

        // 如果缓存有效则不做操作
        if self.diff_cache_oid == Some(oid) {
            return;
        }

        // 如果已经在加载则不做操作
        if self.diff_loading_oid == Some(oid) {
            return;
        }

        // 在后台计算差异
        let (tx, rx) = mpsc::channel();
        let repo_path = self.repo_path.clone();

        self.diff_loading_oid = Some(oid);
        self.diff_receiver = Some(rx);

        thread::spawn(move || {
            let diff = git2::Repository::open(&repo_path)
                .ok()
                .and_then(|repo| CommitDiffInfo::from_commit(&repo, oid).ok());

            let _ = tx.send(DiffResult { oid, diff });
        });
    }

    /// 获取当前选中节点的缓存差异信息
    pub fn cached_diff(&self) -> Option<&CommitDiffInfo> {
        let node = self
            .graph_list_state
            .selected()
            .and_then(|idx| self.graph_layout.nodes.get(idx))?;

        if node.is_uncommitted {
            self.uncommitted_diff_cache.as_ref()
        } else {
            self.diff_cache.as_ref()
        }
    }

    /// 差异信息是否正在为选中节点加载
    pub fn is_diff_loading(&self) -> bool {
        let node = self
            .graph_list_state
            .selected()
            .and_then(|idx| self.graph_layout.nodes.get(idx));

        match node {
            Some(n) if n.is_uncommitted => self.uncommitted_diff_loading,
            _ => self.diff_loading_oid.is_some(),
        }
    }

    /// 处理操作
    pub fn handle_action(&mut self, action: Action) -> Result<()> {
        match &self.mode {
            AppMode::Normal => self.handle_normal_action(action)?,
            AppMode::Help => self.handle_help_action(action),
            AppMode::Input { .. } => self.handle_input_action(action)?,
            AppMode::Confirm { .. } => self.handle_confirm_action(action)?,
            AppMode::Error { .. } => self.handle_error_action(action),
        }
        Ok(())
    }

    /// 显示错误
    pub fn show_error(&mut self, message: String) {
        self.mode = AppMode::Error { message };
    }

    fn handle_normal_action(&mut self, action: Action) -> Result<()> {
        match action {
            Action::Quit => {
                self.should_quit = true;
            }
            Action::MoveUp => {
                self.move_selection(-1);
            }
            Action::MoveDown => {
                self.move_selection(1);
            }
            Action::ScrollMove(steps) => {
                self.move_selection(steps);
            }
            Action::PageUp => {
                self.move_selection(-10);
            }
            Action::PageDown => {
                self.move_selection(10);
            }
            Action::GoToTop => {
                self.select_first();
            }
            Action::GoToBottom => {
                self.select_last();
            }
            Action::JumpToHead => {
                self.jump_to_head();
            }
            Action::NextBranch => {
                self.move_to_next_branch();
            }
            Action::PrevBranch => {
                self.move_to_prev_branch();
            }
            Action::BranchLeft => {
                self.move_branch_left();
            }
            Action::BranchRight => {
                self.move_branch_right();
            }
            Action::ToggleHelp => {
                self.mode = AppMode::Help;
            }
            Action::Refresh => {
                self.refresh(true)?;
                self.reset_timers();
            }
            Action::Fetch => {
                if !self.is_fetching() {
                    self.start_fetch(true, false); // silent=false 用于手动获取
                }
            }
            Action::Checkout => {
                self.do_checkout()?;
            }
            Action::CreateBranch => {
                self.mode = AppMode::Input {
                    title: "新建分支名称".to_string(),
                    input: String::new(),
                    action: InputAction::CreateBranch,
                };
            }
            Action::Search => {
                // 保存位置以便取消恢复
                self.save_search_position();
                self.mode = AppMode::Input {
                    title: "搜索分支".to_string(),
                    input: String::new(),
                    action: InputAction::Search,
                };
            }
            Action::DeleteBranch => {
                if let Some(branch) = self.selected_branch() {
                    if !branch.is_head && !branch.is_remote {
                        self.mode = AppMode::Confirm {
                            message: format!("确认删除分支 '{}'？", branch.name),
                            action: ConfirmAction::DeleteBranch(branch.name.clone()),
                        };
                    }
                }
            }
            Action::Merge => {
                if let Some(branch) = self.selected_branch() {
                    if !branch.is_head {
                        self.mode = AppMode::Confirm {
                            message: format!("确认将 '{}' 合并到当前分支？", branch.name),
                            action: ConfirmAction::Merge(branch.name.clone()),
                        };
                    }
                }
            }
            Action::Rebase => {
                if let Some(branch) = self.selected_branch() {
                    if !branch.is_head {
                        self.mode = AppMode::Confirm {
                            message: format!("确认将当前分支变基到 '{}'？", branch.name),
                            action: ConfirmAction::Rebase(branch.name.clone()),
                        };
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_help_action(&mut self, action: Action) {
        if matches!(action, Action::ToggleHelp | Action::Quit | Action::Cancel) {
            self.mode = AppMode::Normal;
        }
    }

    fn handle_error_action(&mut self, action: Action) {
        // 按任意键关闭错误
        if matches!(action, Action::Quit | Action::Cancel | Action::Confirm) {
            self.mode = AppMode::Normal;
        }
    }

    fn handle_input_action(&mut self, action: Action) -> Result<()> {
        let AppMode::Input {
            title,
            input,
            action: input_action,
        } = &self.mode
        else {
            return Ok(());
        };
        let (title, mut input, input_action) = (title.clone(), input.clone(), input_action.clone());

        match action {
            Action::Confirm => {
                match input_action {
                    InputAction::CreateBranch => {
                        if !input.is_empty() {
                            if let Some(node) = self.selected_commit_node() {
                                if let Some(commit) = &node.commit {
                                    create_branch(&self.repo.repo, &input, commit.oid)?;
                                    self.refresh(true)?;
                                }
                            }
                        }
                    }
                    InputAction::Search => {
                        // 跳转到选中的结果并退出搜索模式
                        self.jump_to_search_result();
                    }
                }
                // 确认后清除搜索状态
                self.search_state = SearchState::default();
                self.mode = AppMode::Normal;
            }
            Action::Cancel => {
                // 取消搜索时恢复位置
                if matches!(input_action, InputAction::Search) {
                    self.restore_search_position();
                }
                self.search_state = SearchState::default();
                self.mode = AppMode::Normal;
            }
            Action::InputChar(c) => {
                input.push(c);

                // 实时增量模糊搜索
                if matches!(input_action, InputAction::Search) {
                    self.update_fuzzy_search(&input);
                    self.jump_to_search_result();
                }

                self.mode = AppMode::Input {
                    title,
                    input,
                    action: input_action,
                };
            }
            Action::InputBackspace => {
                // 空输入 + 退格 = 取消（类似 Esc）
                if input.is_empty() {
                    if matches!(input_action, InputAction::Search) {
                        self.restore_search_position();
                    }
                    self.search_state = SearchState::default();
                    self.mode = AppMode::Normal;
                    return Ok(());
                }

                input.pop();

                // 退格时更新模糊搜索并实时预览
                if matches!(input_action, InputAction::Search) {
                    self.update_fuzzy_search(&input);
                    self.jump_to_search_result();
                }

                self.mode = AppMode::Input {
                    title,
                    input,
                    action: input_action,
                };
            }
            Action::SearchSelectUp => {
                self.search_state.select_up();
                self.jump_to_search_result();
            }
            Action::SearchSelectDown => {
                self.search_state.select_down();
                self.jump_to_search_result();
            }
            Action::SearchSelectUpQuiet => {
                self.search_state.select_up();
                // 无图形跳转——仅在下拉中移动
            }
            Action::SearchSelectDownQuiet => {
                self.search_state.select_down();
                // 无图形跳转——仅在下拉中移动
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_confirm_action(&mut self, action: Action) -> Result<()> {
        let AppMode::Confirm {
            action: confirm_action,
            ..
        } = &self.mode
        else {
            return Ok(());
        };
        let confirm_action = confirm_action.clone();

        match action {
            Action::Confirm => {
                match confirm_action {
                    ConfirmAction::DeleteBranch(name) => {
                        delete_branch(&self.repo.repo, &name)?;
                    }
                    ConfirmAction::Merge(name) => {
                        merge_branch(&self.repo.repo, &name)?;
                    }
                    ConfirmAction::Rebase(name) => {
                        rebase_branch(&self.repo.repo, &name)?;
                    }
                }
                self.refresh(true)?;
                self.mode = AppMode::Normal;
            }
            Action::Cancel => {
                self.mode = AppMode::Normal;
            }
            _ => {}
        }
        Ok(())
    }

    fn move_selection(&mut self, delta: i32) {
        let max = self.graph_layout.nodes.len().saturating_sub(1);
        let current = self.graph_list_state.selected().unwrap_or(0);
        let new = (current as i32 + delta).clamp(0, max as i32) as usize;
        self.graph_list_state.select(Some(new));
        self.sync_branch_selection_to_node(new);
    }

    fn select_first(&mut self) {
        self.graph_list_state.select(Some(0));
        self.sync_branch_selection_to_node(0);
    }

    fn select_last(&mut self) {
        let max = self.graph_layout.nodes.len().saturating_sub(1);
        self.graph_list_state.select(Some(max));
        self.sync_branch_selection_to_node(max);
    }

    /// 将分支选择同步到给定节点的第一个分支
    fn sync_branch_selection_to_node(&mut self, node_idx: usize) {
        self.selected_branch_position = self
            .branch_positions
            .iter()
            .position(|(idx, _)| *idx == node_idx);
    }

    /// 移动到下一个分支（跨所有提交）
    fn move_to_next_branch(&mut self) {
        if self.branch_positions.is_empty() {
            return;
        }

        let next = match self.selected_branch_position {
            Some(pos) => {
                if pos + 1 < self.branch_positions.len() {
                    pos + 1
                } else {
                    return; // 已在最后一个分支
                }
            }
            None => 0, // 未选中分支，选择第一个
        };

        self.selected_branch_position = Some(next);
        if let Some((node_idx, _)) = self.branch_positions.get(next) {
            self.graph_list_state.select(Some(*node_idx));
        }
    }

    /// 移动到上一个分支（跨所有提交）
    fn move_to_prev_branch(&mut self) {
        if self.branch_positions.is_empty() {
            return;
        }

        let prev = match self.selected_branch_position {
            Some(pos) => {
                if pos > 0 {
                    pos - 1
                } else {
                    return; // 已在第一个分支
                }
            }
            None => self.branch_positions.len() - 1, // 未选中分支，选择最后一个
        };

        self.selected_branch_position = Some(prev);
        if let Some((node_idx, _)) = self.branch_positions.get(prev) {
            self.graph_list_state.select(Some(*node_idx));
        }
    }

    /// 在同一提交内移动到相邻的分支
    fn move_branch_within_node(&mut self, delta: isize) {
        let Some(pos) = self.selected_branch_position else {
            return;
        };

        let new_pos = (pos as isize + delta) as usize;
        if new_pos >= self.branch_positions.len() {
            return;
        }

        let Some((current_node, _)) = self.branch_positions.get(pos) else {
            return;
        };
        let Some((target_node, _)) = self.branch_positions.get(new_pos) else {
            return;
        };

        // 仅在同一提交内移动
        if current_node == target_node {
            self.selected_branch_position = Some(new_pos);
        }
    }

    /// 在同一提交内移动到左侧分支
    fn move_branch_left(&mut self) {
        self.move_branch_within_node(-1);
    }

    /// 在同一提交内移动到右侧分支
    fn move_branch_right(&mut self) {
        self.move_branch_within_node(1);
    }

    /// 获取当前选中的分支
    fn selected_branch(&self) -> Option<&BranchInfo> {
        let (_, branch_name) = self
            .selected_branch_position
            .and_then(|pos| self.branch_positions.get(pos))?;
        self.branches.iter().find(|b| &b.name == branch_name)
    }

    /// 获取当前选中分支的名称
    pub fn selected_branch_name(&self) -> Option<&str> {
        self.selected_branch_position
            .and_then(|pos| self.branch_positions.get(pos))
            .map(|(_, name)| name.as_str())
    }

    /// 返回当前选中节点的所有分支名称
    pub fn selected_node_branches(&self) -> Vec<&str> {
        let Some(node_idx) = self.graph_list_state.selected() else {
            return vec![];
        };
        self.branch_positions
            .iter()
            .filter(|(idx, _)| *idx == node_idx)
            .map(|(_, name)| name.as_str())
            .collect()
    }

    fn selected_commit_node(&self) -> Option<&crate::git::graph::GraphNode> {
        self.graph_list_state
            .selected()
            .and_then(|i| self.graph_layout.nodes.get(i))
    }

    fn do_checkout(&mut self) -> Result<()> {
        if let Some(branch) = self.selected_branch() {
            let branch_name = branch.name.clone();
            if branch_name.starts_with("origin/") {
                // 对于远程分支，创建本地分支并检出
                checkout_remote_branch(&self.repo.repo, &branch_name)?;
            } else {
                checkout_branch(&self.repo.repo, &branch_name)?;
            }
            self.refresh(true)?;
        } else if let Some(node) = self.selected_commit_node() {
            if let Some(commit) = &node.commit {
                checkout_commit(&self.repo.repo, commit.oid)?;
                self.refresh(true)?;
            }
        }
        Ok(())
    }

    /// 构建所有分支的扁平列表（节点索引, 分支名称）
    /// 排除具有匹配本地分支的远程分支（例如，当 main 存在时排除 origin/main）
    /// 顺序与 optimize_branch_display 匹配：本地分支在前，然后是仅远程的分支
    fn build_branch_positions(graph_layout: &GraphLayout) -> Vec<(usize, String)> {
        graph_layout
            .nodes
            .iter()
            .enumerate()
            .flat_map(|(node_idx, node)| {
                filter_remote_duplicates(&node.branch_names)
                    .into_iter()
                    .map(move |name| (node_idx, name.to_string()))
            })
            .collect()
    }
}