// MSVC 链接器把「正在创建库 …」写到 stdout，rustc 会把它当成链接器消息警告；
// 统一在此静音。
#![allow(linker_messages)]
#![recursion_limit = "256"]

mod app;
mod error;
mod gameconfig;
mod i18n;
mod language;
mod models;
mod scanner;
mod service;
mod state;
mod storage;

use gpui_kit::component::TitleBar;
use gpui_kit::component::theme::Theme;
use gpui_kit::*;

use app::WowsApp;

fn main() {
    let state = match service::open_app_state() {
        Ok(state) => state,
        Err(error) => {
            eprintln!("初始化设置数据库失败：{error}");
            std::process::exit(1);
        }
    };

    let pref = service::get_language_preference(&state);
    i18n::apply_preference(&pref);
    let native_title = i18n::t("AppDisplayName");

    gpui_kit::application()
        // AllAssets 内嵌完整 Lucide 图标包（默认 Assets 只含部分图标子集）
        .with_assets(assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::sync_system_appearance(None, cx);

            // 单条自定义标题栏：隐藏系统原生标题栏，由 TitleBar 组件绘制标题与窗口按钮；
            // WindowControlArea 在 Windows 走 HTCAPTION / HTMINBUTTON 等系统命中测试。
            let mut options = TitleBar::window_options();
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1000.), px(720.)),
                cx,
            )));
            options.window_min_size = Some(size(px(860.), px(600.)));
            if let Some(titlebar) = options.titlebar.as_mut() {
                titlebar.title = Some(native_title.into());
            }

            open_window(options, cx, move |window, cx| {
                cx.new(|cx| WowsApp::new(state, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
