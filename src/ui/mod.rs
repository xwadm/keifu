//! UI 组件

pub mod commit_detail;
pub mod dialog;
pub mod graph_view;
pub mod help_popup;
pub mod search_dropdown;
pub mod status_bar;

use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style},
    widgets::{Block, Borders, Paragraph, Widget},
    Frame,
};

use crate::app::{App, AppMode, InputAction};

use self::{
    commit_detail::CommitDetailWidget,
    dialog::{BranchInfoPopup, ConfirmDialog, InputDialog},
    graph_view::GraphViewWidget,
    help_popup::HelpPopup,
    search_dropdown::{calculate_dropdown_height, SearchDropdown},
    status_bar::StatusBar,
};

/// 渲染所需的最小终端宽度
const MIN_WIDTH: u16 = 20;
/// 渲染所需的最小终端高度
const MIN_HEIGHT: u16 = 6;

/// 组件安全渲染的最小尺寸
pub const MIN_WIDGET_WIDTH: u16 = 12;
pub const MIN_WIDGET_HEIGHT: u16 = 3;

/// 当组件区域太小时渲染占位块
pub fn render_placeholder_block(area: Rect, buf: &mut Buffer) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));
    block.render(area, buf);
}

/// 渲染主界面
pub fn draw(frame: &mut Frame, app: &mut App) {
    // 在渲染前更新一次差异缓存
    app.update_diff_cache();

    let area = frame.area();

    // 检查最小终端尺寸，防止缓冲区溢出崩溃
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let msg = format!(
            "终端窗口太小 ({}x{})，至少需要 {}x{}。",
            area.width, area.height, MIN_WIDTH, MIN_HEIGHT
        );
        let paragraph = Paragraph::new(msg).style(Style::default().fg(Color::Red));
        frame.render_widget(paragraph, area);
        return;
    }

    // 垂直分割：主区域 + 状态栏（1 行）
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(area);

    let main_area = vertical[0];
    let status_area = vertical[1];

    // 垂直分割主区域：图形 (70%) + 详情 (30%)
    let content_vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(70), Constraint::Percentage(30)])
        .split(main_area);

    let graph_area = content_vertical[0];
    let detail_area = content_vertical[1];

    // 渲染组件
    frame.render_stateful_widget(
        GraphViewWidget::new(app, graph_area.width),
        graph_area,
        &mut app.graph_list_state,
    );
    frame.render_widget(CommitDetailWidget::new(app), detail_area);
    frame.render_widget(StatusBar::new(app), status_area);

    // 分支信息弹窗（当选中节点存在多个分支时显示）
    render_branch_info_popup(frame, app, graph_area);

    // 弹窗
    match &app.mode {
        AppMode::Help => {
            let popup_area = centered_rect(60, 70, area);
            frame.render_widget(HelpPopup, popup_area);
        }
        AppMode::Input {
            input,
            action: InputAction::Search,
            ..
        } => {
            // 屏幕底部的搜索下拉列表
            let results = app.search_results();
            let height = calculate_dropdown_height(results.len());
            let popup_area = bottom_rect(60, height, area);
            frame.render_widget(
                SearchDropdown::new(
                    input,
                    results,
                    &app.branch_positions,
                    app.search_selection(),
                ),
                popup_area,
            );
        }
        AppMode::Input { title, input, .. } => {
            let popup_area = centered_rect(50, 20, area);
            frame.render_widget(InputDialog::new(title, input), popup_area);
        }
        AppMode::Confirm { message, .. } => {
            let popup_area = centered_rect(50, 20, area);
            frame.render_widget(ConfirmDialog::new(message), popup_area);
        }
        _ => {}
    }
}

/// 当选中的节点存在多个分支时，渲染分支信息弹窗
fn render_branch_info_popup(frame: &mut Frame, app: &App, graph_area: Rect) {
    let selected_branches = app.selected_node_branches();

    // 仅在普通模式且存在多个分支时显示弹窗
    if selected_branches.len() <= 1 || !matches!(app.mode, crate::app::AppMode::Normal) {
        return;
    }

    let popup_height = (selected_branches.len() + 2).min(10) as u16;
    let max_branch_len = selected_branches
        .iter()
        .map(|b| b.len())
        .max()
        .unwrap_or(10);
    let popup_width = (max_branch_len + 6).min(50) as u16;

    // 计算选中行的屏幕位置（为边框 + 1）
    let selected_idx = app.graph_list_state.selected().unwrap_or(0);
    let offset = app.graph_list_state.offset();
    let selected_screen_y = graph_area.y + 1 + selected_idx.saturating_sub(offset) as u16;

    // 将弹窗定位到图形区域的右侧
    let popup_x = graph_area.x + graph_area.width.saturating_sub(popup_width + 2);
    let default_popup_y = graph_area.y + 1;

    // 仅当弹窗与选中行重叠时才向下移动
    let overlaps_selected =
        selected_screen_y >= default_popup_y && selected_screen_y < default_popup_y + popup_height;
    let popup_y = if overlaps_selected {
        (selected_screen_y + 1).min(graph_area.y + graph_area.height - popup_height)
    } else {
        default_popup_y
    };

    let popup_area = Rect::new(popup_x, popup_y, popup_width, popup_height);
    frame.render_widget(
        BranchInfoPopup::new(&selected_branches, app.selected_branch_name()),
        popup_area,
    );
}

/// 计算居中矩形
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

/// 计算底部对齐的矩形（用于下拉列表）
fn bottom_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let clamped_height = height.min(area.height.saturating_sub(2));
    let y = area.y + area.height.saturating_sub(clamped_height + 1);

    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(area);

    Rect::new(horizontal[1].x, y, horizontal[1].width, clamped_height)
}