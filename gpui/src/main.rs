// MSVC 链接器把「正在创建库 …」写到 stdout，rustc 会把它当成链接器消息警告；
// 统一在此静音。
#![allow(linker_messages)]
// release 按 Windows GUI 子系统链接，双击运行不弹黑色控制台；debug 保留控制台方便看日志
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "256"]

mod app;
mod error;
mod gameconfig;
mod i18n;
mod language;
mod models;
mod scanner;
mod service;
mod single_instance;
mod state;
mod storage;

use std::borrow::Cow;

use gpui_kit::component::TitleBar;
use gpui_kit::component::theme::Theme;
use gpui_kit::*;

use app::WowsApp;

const APP_ICON_ASSET: &str = "app-icon.png";
const APP_ICON_PNG: &[u8] = include_bytes!("../../src-tauri/icons/128x128.png");

/// 组合资源源：软件自带图标走内嵌字节，Lucide 等组件图标全部委托给 GPUI Kit 的完整图标包。
struct AppAssets;

impl gpui_kit::AssetSource for AppAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path == APP_ICON_ASSET {
            return Ok(Some(Cow::Borrowed(APP_ICON_PNG)));
        }
        assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        assets::AllAssets.list(path)
    }
}

fn main() {
    // 与 Tauri 版共用互斥量名，必须在 open_app_state（建库/迁移）之前获取，并活到应用退出。
    let _instance_guard = match single_instance::acquire(single_instance::SHARED_MUTEX_NAME) {
        Ok(single_instance::SingleInstance::First(guard)) => Some(guard),
        Ok(single_instance::SingleInstance::AlreadyRunning) => {
            i18n::apply_preference("auto");
            let titles = i18n::all_translations("AppDisplayName");
            if !single_instance::activate_existing_window(&titles) {
                rfd::MessageDialog::new()
                    .set_title(i18n::t("AppDisplayName"))
                    .set_description(i18n::t("Status/InstanceAlreadyRunning"))
                    .set_level(rfd::MessageLevel::Info)
                    .set_buttons(rfd::MessageButtons::Ok)
                    .show();
            }
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("[single-instance] 创建互斥量失败：{error}");
            None
        }
    };

    let state = match service::open_app_state() {
        Ok(state) => state,
        Err(error) => {
            // release 无控制台，必须用弹窗报错，否则双击后静默退出用户无从得知原因
            i18n::apply_preference("auto");
            rfd::MessageDialog::new()
                .set_title(i18n::t("Dialog/StartupError/Title"))
                .set_description(i18n::t_args("Status/DbInitFailed", &[error.to_string()]))
                .set_level(rfd::MessageLevel::Error)
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            std::process::exit(1);
        }
    };

    let pref = service::get_language_preference(&state);
    i18n::apply_preference(&pref);
    let native_title = i18n::t("AppDisplayName");

    gpui_kit::application()
        // AllAssets 内嵌完整 Lucide 图标包（默认 Assets 只含部分图标子集），外加软件自带图标
        .with_assets(AppAssets)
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

            let open_task = open_window(options, cx, move |window, cx| {
                cx.new(|cx| WowsApp::new(state, window, cx))
            });
            cx.spawn(async move |cx: &mut AsyncApp| {
                if let Err(error) = open_task.await {
                    i18n::apply_preference("auto");
                    rfd::MessageDialog::new()
                        .set_title(i18n::t("Dialog/StartupError/Title"))
                        .set_description(i18n::t_args("Status/WindowOpenFailed", &[error.to_string()]))
                        .set_level(rfd::MessageLevel::Error)
                        .set_buttons(rfd::MessageButtons::Ok)
                        .show();
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
