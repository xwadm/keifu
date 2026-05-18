//! keifu: 一个用于显示 Git 提交图的可视化终端工具

use anyhow::Result;
use clap::Parser;

use keifu::{
    action::Action,
    app::{App, AppMode},
    event::{coalesce_scroll_events, drain_events, get_key_event, scroll_delta_to_steps},
    keybindings::map_key_to_action,
    tui, ui,
};

#[derive(Parser)]
#[command(name = "keifu")]
#[command(
    version,
    about = "一个用于可视化 Git 提交图与分支谱系的终端工具"
)]
struct Cli {}

fn main() -> Result<()> {
    Cli::parse();
    // 在程序崩溃时恢复终端设置
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let _ = tui::restore();
        original_hook(panic_info);
    }));

    // 初始化应用程序
    let mut app = App::new()?;
    let scroll_events_per_notch = app.scroll_events_per_notch();
    let mut scroll_remainder = 0;

    // 初始化终端
    let mut terminal = tui::init()?;

    // 主循环
    loop {
        // 渲染
        terminal.draw(|frame| {
            ui::draw(frame, &mut app);
        })?;

        // 检查异步获取是否完成
        app.update_fetch_status();

        // 自动刷新检查
        app.check_auto_refresh();

        // 退出检查
        if app.should_quit {
            break;
        }

        // 事件处理 - 清空所有待处理事件以防止累积
        let events = drain_events()?;

        // 处理键盘事件
        for event in &events {
            if let Some(key) = get_key_event(event) {
                if let Some(action) = map_key_to_action(key, &app.mode) {
                    if let Err(e) = app.handle_action(action) {
                        app.show_error(format!("{e}"));
                    }
                }
            }
        }

        // 合并并处理滚动事件（仅普通模式）
        if matches!(app.mode, AppMode::Normal) {
            let scroll_delta = coalesce_scroll_events(&events);
            let scroll_steps =
                scroll_delta_to_steps(scroll_delta, scroll_events_per_notch, &mut scroll_remainder);
            if scroll_steps != 0 {
                if let Err(e) = app.handle_action(Action::ScrollMove(scroll_steps)) {
                    app.show_error(format!("{e}"));
                }
            }
        }
    }

    // 恢复终端设置
    tui::restore()?;

    Ok(())
}