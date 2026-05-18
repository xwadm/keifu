//! 帮助弹窗组件

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};

pub struct HelpPopup;

impl Widget for HelpPopup {
    fn render(self, area: Rect, buf: &mut Buffer) {
        // 清除背景
        Clear.render(area, buf);

        let key_style = Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD);
        let desc_style = Style::default().fg(Color::White);
        let header_style = Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD);

        let lines = vec![
            Line::from(Span::styled("导航", header_style)),
            Line::from(vec![
                Span::styled("  j / ↓      ", key_style),
                Span::styled("向下移动", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  k / ↑      ", key_style),
                Span::styled("向上移动", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  ] / Tab    ", key_style),
                Span::styled("选择下一个分支", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  [ / S-Tab  ", key_style),
                Span::styled("选择上一个分支", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  h / ←      ", key_style),
                Span::styled("选择左侧分支（同一提交）", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  l / →      ", key_style),
                Span::styled("选择右侧分支（同一提交）", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  Ctrl+d     ", key_style),
                Span::styled("向下翻页", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  Ctrl+u     ", key_style),
                Span::styled("向上翻页", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  g / Home   ", key_style),
                Span::styled("跳到顶部", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  G / End    ", key_style),
                Span::styled("跳到底部", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  @          ", key_style),
                Span::styled("跳到 HEAD（当前分支）", desc_style),
            ]),
            Line::from(""),
            Line::from(Span::styled("Git 操作", header_style)),
            Line::from(vec![
                Span::styled("  Enter      ", key_style),
                Span::styled("检出选中的分支/提交", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  b          ", key_style),
                Span::styled("创建新分支", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  d          ", key_style),
                Span::styled("删除分支", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  f          ", key_style),
                Span::styled("从 origin 获取", desc_style),
            ]),
            // 待办：合并和变基功能将在未来实现
            // Line::from(vec![
            //     Span::styled("  m          ", key_style),
            //     Span::styled("合并分支", desc_style),
            // ]),
            // Line::from(vec![
            //     Span::styled("  r          ", key_style),
            //     Span::styled("变基至分支", desc_style),
            // ]),
            Line::from(""),
            Line::from(Span::styled("搜索", header_style)),
            Line::from(vec![
                Span::styled("  /          ", key_style),
                Span::styled("搜索分支", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  ↑ / C-k    ", key_style),
                Span::styled("选择上一个结果", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  ↓ / C-j    ", key_style),
                Span::styled("选择下一个结果", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  Enter      ", key_style),
                Span::styled("跳到选中的分支", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  Esc        ", key_style),
                Span::styled("取消搜索", desc_style),
            ]),
            Line::from(""),
            Line::from(Span::styled("其他", header_style)),
            Line::from(vec![
                Span::styled("  R          ", key_style),
                Span::styled("刷新", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  ?          ", key_style),
                Span::styled("切换此帮助", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  q / Esc    ", key_style),
                Span::styled("退出", desc_style),
            ]),
        ];

        let block = Block::default()
            .title(" 帮助 ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .style(Style::default().bg(Color::Black));

        let paragraph = Paragraph::new(lines).block(block);

        Widget::render(paragraph, area, buf);
    }
}