//! 图形视图组件

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, StatefulWidget},
};
use unicode_width::UnicodeWidthChar;

use crate::{
    app::App,
    git::graph::{CellType, GraphNode},
    graph::colors::get_color_by_index,
};

use super::{render_placeholder_block, MIN_WIDGET_HEIGHT, MIN_WIDGET_WIDTH};

/// 用于 Emoji 表现的 VS16 (U+FE0F) 变体选择符
const VS16: char = '\u{FE0F}';

/// 计算字符宽度，考虑 VS16 Emoji 表现序列。
/// 如果 `next_char` 是 VS16，则该字符具有 Emoji 表现宽度（2）。
/// VS16 自身宽度为零。
fn char_width_with_vs16(c: char, next_char: Option<char>) -> usize {
    if next_char == Some(VS16) {
        2
    } else if c == VS16 {
        0
    } else {
        UnicodeWidthChar::width(c).unwrap_or(0)
    }
}

/// 计算字符串的显示宽度。
/// 处理 VS16 将前一个字符转换为 Emoji 表现（宽度 2）的情况。
fn display_width(s: &str) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut width = 0;
    let mut i = 0;
    while i < chars.len() {
        let next_char = chars.get(i + 1).copied();
        let ch_width = char_width_with_vs16(chars[i], next_char);
        width += ch_width;
        // 跳过下一个字符（如果它是 VS16，因为其宽度已计入）
        if next_char == Some(VS16) {
            i += 2;
        } else {
            i += 1;
        }
    }
    width
}

pub struct GraphViewWidget<'a> {
    items: Vec<ListItem<'a>>,
}

impl<'a> GraphViewWidget<'a> {
    pub fn new(app: &App, width: u16) -> Self {
        let max_lane = app.graph_layout.max_lane;
        // 实际宽度减去边框
        let inner_width = width.saturating_sub(2) as usize;

        // 获取当前选中的分支名称
        let selected_branch_name = app.selected_branch_name();

        let items: Vec<ListItem> = app
            .graph_layout
            .nodes
            .iter()
            .enumerate()
            .map(|(idx, node)| {
                let is_selected = app.graph_list_state.selected() == Some(idx);
                let line = render_graph_line(
                    node,
                    max_lane,
                    is_selected,
                    inner_width,
                    selected_branch_name,
                );
                ListItem::new(line)
            })
            .collect();

        Self { items }
    }
}

/// 优化分支名称显示
/// - 如果本地分支与其 origin/xxx 分支匹配，则显示 "xxx ↔ origin"
/// - 否则逐个显示每个名称
/// - 用加粗的图形颜色渲染，置于方括号内
/// - 选中的分支以反转色显示
fn optimize_branch_display(
    branch_names: &[String],
    is_head: bool,
    color_index: usize,
    selected_branch_name: Option<&str>,
) -> Vec<(String, Style)> {
    use std::collections::HashSet;

    if branch_names.is_empty() {
        return Vec::new();
    }

    // 单个分支标签的最大宽度（如 "[fix/feature-name]"）
    const MAX_LABEL_WIDTH: usize = 40;

    // 分离本地和远程分支（HashSet 用于 O(1) 查找）
    let local_branches: HashSet<&str> = branch_names
        .iter()
        .filter(|n| !n.starts_with("origin/"))
        .map(|s| s.as_str())
        .collect();
    let remote_branches: HashSet<&str> = branch_names
        .iter()
        .filter(|n| n.starts_with("origin/"))
        .map(|s| s.as_str())
        .collect();

    // 确定基础颜色：主分支保持蓝色；其他 HEAD 为绿色
    let is_main_branch = color_index == crate::graph::colors::MAIN_BRANCH_COLOR;
    let base_color = if is_head && !is_main_branch {
        Color::Green
    } else {
        get_color_by_index(color_index)
    };

    // 根据选中状态创建样式的辅助函数
    let make_style = |branch_name: &str| -> Style {
        let style = Style::default().fg(base_color).add_modifier(Modifier::BOLD);
        if selected_branch_name == Some(branch_name) {
            style.fg(Color::Black).bg(base_color)
        } else {
            style
        }
    };

    // 创建带可选缩写的标签的辅助函数
    let make_label = |name: &str, suffix: Option<&str>| -> String {
        let (label, abbrev_width) = if let Some(s) = suffix {
            (format!("[{} {}]", name, s), MAX_LABEL_WIDTH - s.len() - 3)
        } else {
            (format!("[{}]", name), MAX_LABEL_WIDTH)
        };

        if display_width(&label) <= MAX_LABEL_WIDTH {
            return label;
        }

        let abbrev = abbreviate_branch_label(name, abbrev_width, 0);
        if let Some(s) = suffix {
            abbrev.replace(']', &format!(" {}]", s))
        } else {
            abbrev
        }
    };

    // 按原始顺序处理分支（与 filter_remote_duplicates 中的标签顺序匹配）
    let mut result: Vec<(String, Style)> = Vec::new();
    for name in branch_names {
        if let Some(local_name) = name.strip_prefix("origin/") {
            // 远程分支：如果存在匹配的本地分支则跳过
            if local_branches.contains(local_name) {
                continue;
            }
            result.push((make_label(name, None), make_style(name)));
        } else {
            // 本地分支：检查是否有匹配的远程分支
            let remote_name = format!("origin/{}", name);
            let suffix = if remote_branches.contains(remote_name.as_str()) {
                Some("↔ origin")
            } else {
                None
            };
            result.push((make_label(name, suffix), make_style(name)));
        }
    }

    // 将多个分支折叠为单个分支名称 + 数量
    if result.len() > 1 {
        // 直接根据 branch_names 查找选中分支的索引，并限制在 result 范围内
        let selected_idx = selected_branch_name
            .and_then(|sel| {
                branch_names
                    .iter()
                    .position(|n| n == sel || n.ends_with(&format!("/{}", sel)))
            })
            .unwrap_or(0)
            .min(result.len().saturating_sub(1));

        let (label, style) = &result[selected_idx];
        let clean_name = label
            .trim_start_matches('[')
            .split([']', ' '])
            .next()
            .unwrap_or(label);
        let abbreviated = abbreviate_branch_label(clean_name, MAX_LABEL_WIDTH, result.len() - 1);

        return vec![(abbreviated, *style)];
    }

    result
}

/// 将字符串截断至指定显示宽度。
/// 处理 VS16 将前一个字符转换为 Emoji 表现（宽度 2）的情况。
fn truncate_to_width(s: &str, max_width: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut result = String::new();
    let mut current_width = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next_char = chars.get(i + 1).copied();
        let ch_width = char_width_with_vs16(c, next_char);
        if current_width + ch_width > max_width {
            break;
        }
        result.push(c);
        current_width += ch_width;
        if next_char == Some(VS16) {
            result.push(VS16);
            i += 2;
        } else {
            i += 1;
        }
    }
    result
}

/// 根据可用宽度决定显示哪些右侧元素（日期、作者、哈希值）。
/// 返回 (显示日期, 显示作者, 显示哈希值, 右侧总宽度)。
/// 优先级：作者 > 日期 > 哈希值（哈希值先消失，然后是日期，最后是作者）
fn compute_right_side_visibility(remaining_for_content: usize) -> (bool, bool, bool, usize) {
    // 各显示级别的宽度（右对齐块）
    const WIDTH_DATE_AUTHOR_HASH: usize = 31; // " YYYY-MM-DD  author    hash   "
    const WIDTH_DATE_AUTHOR: usize = 22; // " YYYY-MM-DD  author   "
    const WIDTH_AUTHOR_ONLY: usize = 11; // "  author   "

    // 在显示右侧信息之前，确保分支和提交消息有最小空间
    const CONTENT_MIN_WIDTH: usize = 50;
    let available = remaining_for_content.saturating_sub(CONTENT_MIN_WIDTH);

    if available >= WIDTH_DATE_AUTHOR_HASH {
        (true, true, true, WIDTH_DATE_AUTHOR_HASH)
    } else if available >= WIDTH_DATE_AUTHOR {
        (true, true, false, WIDTH_DATE_AUTHOR)
    } else if available >= WIDTH_AUTHOR_ONLY {
        (false, true, false, WIDTH_AUTHOR_ONLY)
    } else {
        (false, false, false, 0)
    }
}

/// 将分支名称缩写至最大宽度，如有额外分支则显示“+N”
/// 使用格式：前缀/头部...尾部（保留最后 5 个字符）
fn abbreviate_branch_label(name: &str, max_width: usize, extra_count: usize) -> String {
    const TAIL_LEN: usize = 5;
    const ELLIPSIS: &str = "...";

    let suffix = if extra_count > 0 {
        format!(" +{}", extra_count)
    } else {
        String::new()
    };

    let suffix_len = display_width(&suffix);
    let available = max_width.saturating_sub(suffix_len).saturating_sub(2); // -2 为方括号预留

    // 如果名称合适，直接返回
    if display_width(name) <= available {
        return format!("[{}]{}", name, suffix);
    }

    // 查找 "/" 的位置以保留前缀
    let slash_pos = name.find('/');

    // 拆分前缀和剩余部分
    let (prefix, rest) = match slash_pos {
        Some(pos) => (&name[..=pos], &name[pos + 1..]),
        None => ("", name),
    };

    let prefix_width = display_width(prefix);
    let ellipsis_width = display_width(ELLIPSIS);

    // 获取剩余部分最后的 TAIL_LEN 个字符
    let rest_chars: Vec<char> = rest.chars().collect();
    let tail: String = if rest_chars.len() > TAIL_LEN {
        rest_chars[rest_chars.len() - TAIL_LEN..].iter().collect()
    } else {
        rest.to_string()
    };
    let tail_width = display_width(&tail);

    // 计算头部部分可用的宽度
    let head_available = available.saturating_sub(prefix_width + ellipsis_width + tail_width);

    if head_available == 0 {
        // 头部没有足够空间，只显示截断后的名称
        let truncated = truncate_to_width(name, available.saturating_sub(3));
        return format!("[{}...]{}", truncated, suffix);
    }

    let head = truncate_to_width(rest, head_available);

    format!("[{}{}{}{}]{}", prefix, head, ELLIPSIS, tail, suffix)
}

fn render_graph_line<'a>(
    node: &GraphNode,
    max_lane: usize,
    is_selected: bool,
    total_width: usize,
    selected_branch_name: Option<&str>,
) -> Line<'a> {
    let mut spans: Vec<Span> = Vec::new();

    // 图形起始标记（与边框区分）
    spans.push(Span::raw(" "));
    let mut left_width: usize = 1;

    // 渲染单元格
    for cell in &node.cells {
        let (ch, color) = match cell {
            CellType::Empty => (' ', Color::Reset),
            CellType::Pipe(color_idx) => ('│', get_color_by_index(*color_idx)),
            CellType::Commit(color_idx) => {
                // HEAD 使用双圈，其他使用实心圆
                let ch = if node.is_head { '◉' } else { '●' };
                // 主分支（蓝色）保持蓝色；其他 HEAD 为绿色
                let is_main = *color_idx == crate::graph::colors::MAIN_BRANCH_COLOR;
                let color = if node.is_head && !is_main {
                    Color::Green
                } else {
                    get_color_by_index(*color_idx)
                };
                (ch, color)
            }
            CellType::BranchRight(color_idx) => ('╭', get_color_by_index(*color_idx)),
            CellType::BranchLeft(color_idx) => ('╮', get_color_by_index(*color_idx)),
            CellType::MergeRight(color_idx) => ('╰', get_color_by_index(*color_idx)),
            CellType::MergeLeft(color_idx) => ('╯', get_color_by_index(*color_idx)),
            CellType::Horizontal(color_idx) => ('─', get_color_by_index(*color_idx)),
            CellType::HorizontalPipe(_h_color_idx, p_color_idx) => {
                // 垂直和水平线交叉（使用管道颜色）
                ('┼', get_color_by_index(*p_color_idx))
            }
            CellType::TeeRight(color_idx) => ('├', get_color_by_index(*color_idx)),
            CellType::TeeLeft(color_idx) => ('┤', get_color_by_index(*color_idx)),
            CellType::TeeUp(color_idx) => ('┴', get_color_by_index(*color_idx)),
        };

        // 所有线条符号以加粗绘制
        let style = Style::default().fg(color).add_modifier(Modifier::BOLD);

        let ch_str = ch.to_string();
        let ch_width = display_width(&ch_str);
        spans.push(Span::styled(ch_str, style));
        left_width += ch_width;
    }

    // 填充以对齐图形宽度（基于显示宽度）
    let graph_display_width = (max_lane + 1) * 2;
    if left_width < graph_display_width + 1 {
        // +1 为起始标记预留
        let padding = graph_display_width + 1 - left_width;
        spans.push(Span::raw(" ".repeat(padding)));
        left_width += padding;
    }

    // 图形与提交信息之间的分隔符
    spans.push(Span::raw(" "));
    left_width += 1;

    // 处理未提交更改行
    if node.is_uncommitted {
        let text = format!("未提交的更改 ({})", node.uncommitted_count);
        let style = Style::default().fg(Color::White);
        spans.push(Span::styled(text, style));
        return Line::from(spans);
    }

    // 仅连接符的行提前返回
    let commit = match &node.commit {
        Some(c) => c,
        None => return Line::from(spans),
    };

    // 样式定义
    let hash_style = Style::default().fg(Color::Yellow);
    let author_style = Style::default().fg(Color::Cyan);
    let date_style = Style::default().fg(Color::DarkGray);
    let msg_style = if is_selected {
        Style::default().add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };

    // === 左对齐：分支名称 + 消息 ===

    // 优化分支名称（当本地分支与 origin/local 匹配时压缩显示）
    let branch_display = optimize_branch_display(
        &node.branch_names,
        node.is_head,
        node.color_index,
        selected_branch_name,
    );

    // === 右对齐：日期 作者 哈希值（固定宽度） ===
    let date = commit.timestamp.format("%Y-%m-%d").to_string(); // 10 个字符
    let author = truncate_to_width(&commit.author_name, 8);
    let author_formatted = format!("{:<8}", author); // 固定 8 个字符
    let hash = truncate_to_width(&commit.short_id, 7);
    let hash_formatted = format!("{:<7}", hash); // 固定 7 个字符

    // 先计算分支宽度（渲染前）
    let branch_width: usize = branch_display
        .iter()
        .enumerate()
        .map(|(i, (label, _))| display_width(label) + if i > 0 { 1 } else { 0 })
        .sum::<usize>()
        + if !branch_display.is_empty() { 1 } else { 0 };

    // 计算分支 + 消息 + 右侧信息的剩余空间
    let graph_width = left_width;
    let remaining_for_content = total_width.saturating_sub(graph_width);

    // 根据可用空间决定显示哪些右侧元素
    let (show_date, show_author, show_hash, right_width) =
        compute_right_side_visibility(remaining_for_content);

    // 渲染分支标签
    for (i, (label, style)) in branch_display.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
            left_width += 1;
        }
        left_width += display_width(label);
        spans.push(Span::styled(label.clone(), *style));
    }
    if !branch_display.is_empty() {
        spans.push(Span::raw(" "));
        left_width += 1;
    }

    // 计算消息的最大宽度（分支和右侧内容之后剩余的空间）
    let available_for_message = remaining_for_content
        .saturating_sub(branch_width)
        .saturating_sub(right_width);
    let message = truncate_to_width(&commit.message, available_for_message);
    let message_width = display_width(&message);
    spans.push(Span::styled(message, msg_style));
    left_width += message_width;

    // 填充，使右对齐块从固定列开始
    let padding = total_width
        .saturating_sub(left_width)
        .saturating_sub(right_width);
    if padding > 0 {
        spans.push(Span::raw(" ".repeat(padding)));
    }

    // === 追加右对齐块（显示：日期、作者、哈希值） ===
    if show_date {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(date, date_style));
    }
    if show_author {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(author_formatted, author_style));
    }
    if show_hash {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(hash_formatted, hash_style));
    }
    if show_date || show_author || show_hash {
        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

impl<'a> StatefulWidget for GraphViewWidget<'a> {
    type State = ListState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        if area.width < MIN_WIDGET_WIDTH || area.height < MIN_WIDGET_HEIGHT {
            render_placeholder_block(area, buf);
            return;
        }

        let block = Block::default()
            .title(" 提交 ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::DarkGray));

        let highlight_style = Style::default()
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD);

        let list = List::new(self.items)
            .block(block)
            .highlight_style(highlight_style);

        StatefulWidget::render(list, area, buf, state);
    }
}