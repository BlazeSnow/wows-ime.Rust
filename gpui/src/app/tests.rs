//! 无头 UI 测试：驱动完整 WowsApp 渲染、步骤流转、弹窗、写入与多语言切换。
// 注意：不要在此模块用通配 glob 导入 super 或 gpui_kit，否则会把宏名 test 带进作用域，
// 让 gpui::test 宏内部生成的裸 #[test] 解析成宏自身而无限自递归。
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

// 不用 `use super::*`：避免把根模块里 `gpui_kit::*` 导入的宏 `test` 带进作用域，
// 否则 `#[gpui::test]` 生成的裸 `#[test]` 会解析成宏自身导致无限自递归。
use super::{
    AppState, Entity, ImeCategory, Page, PersistedGamePath, PersistedInputMethod,
    STEAM_DEFAULT_PATH, WowsApp,
    i18n, storage,
};
use gpui::{TestAppContext, VisualTestContext};
use gpui_kit::{AppContext as _, component::WindowExt as _};

fn test_state(tag: &str) -> (AppState, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "wows-ime-gpui-app-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db = storage::open(&dir.join("settings.db")).unwrap();
    storage::save_custom_game_paths(
        &db,
        &[PersistedGamePath {
            display_name: "MyCustom".into(),
            path: r"D:\CustomWoWS".into(),
        }],
    )
    .unwrap();
    storage::set_setting(&db, storage::SETTING_SELECTED_GAME_PATH, r"D:\CustomWoWS").unwrap();
    storage::save_custom_input_methods(
        &db,
        &[PersistedInputMethod {
            display_name: "SavedCustomIme".into(),
            category: "Japanese".into(),
        }],
    )
    .unwrap();
    (
        AppState {
            data_dir: dir.clone(),
            db: Mutex::new(db),
        },
        dir,
    )
}

fn draw(vtest: &mut VisualTestContext) {
    vtest.update(|window, cx| window.draw(cx).clear(cx));
}

fn setup<'a>(
    cx: &'a mut TestAppContext,
    tag: &str,
) -> (Entity<WowsApp>, &'a mut VisualTestContext, PathBuf) {
    cx.update(gpui_kit::init);
    let (state, temp_dir) = test_state(tag);
    let holder: std::rc::Rc<std::cell::RefCell<Option<Entity<WowsApp>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let holder_inner = holder.clone();
    let (_, vtest) = cx.add_window_view(move |window, cx| {
        let app = cx.new(|cx| WowsApp::new(state, window, cx));
        *holder_inner.borrow_mut() = Some(app.clone());
        gpui_kit::base::Root::new(app, window, cx)
    });
    let app = holder.borrow().clone().unwrap();
    for _ in 0..100 {
        vtest.run_until_parked();
        if !app.read_with(vtest, |this, _| this.scan_in_flight) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    draw(vtest);
    // 回归守护：扫描后台任务结果必须通过弱引用正确回到 WowsApp 并合并自定义项
    app.update(vtest, |this, _| {
        assert!(!this.scan_in_flight, "扫描完成后 scan_in_flight 必须复位");
        assert!(this.scan_outcome.is_some(), "扫描回调必须写回 scan_outcome");
        assert!(this
            .input_methods
            .iter()
            .any(|i| i.display_name == "SavedCustomIme" && i.is_custom));
    });
    (app, vtest, temp_dir)
}

fn run_steps(app: &Entity<WowsApp>, vtest: &mut VisualTestContext) {
    vtest.update(|window, cx| app.update(cx, |this, cx| this.go_next(window, cx)));
    draw(vtest);
}

#[gpui::test]
fn wizard_writes_config_and_adds_custom_ime(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "wizard");

    app.update(vtest, |this, _| {
        assert_eq!(this.step, 1);
        assert_eq!(this.selected_game_path, r"D:\CustomWoWS");
        assert!(this
            .game_paths
            .iter()
            .any(|p| p.display_name == "MyCustom" && p.is_custom));
    });

    run_steps(&app, vtest);
    app.update(vtest, |this, _| assert_eq!(this.step, 2));

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.add_custom_ime("GPUI测试输入法", ImeCategory::Japanese, window, cx)
        });
    });
    run_steps(&app, vtest);
    app.update(vtest, |this, _| assert_eq!(this.step, 3));

    let game_root = temp_dir.join("FakeGame");
    fs::create_dir_all(game_root.join("bin").join("8888888")).unwrap();
    fs::write(game_root.join("WorldOfWarships.exe"), b"stub").unwrap();
    let game_root_str = game_root.to_string_lossy().to_string();
    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.select_game_path(&game_root_str, window, cx);
            this.prepare_write(window, cx);
        });
    });
    vtest.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "写入前确认对话框应已打开");
        window.draw(cx).clear(cx);
    });
    vtest.update(|window, cx| {
        window.close_dialog(cx);
        app.update(cx, |this, cx| this.confirm_write(window, cx));
    });

    let xml_path = game_root
        .join("bin")
        .join("8888888")
        .join("res_mods")
        .join("ime_config.xml");
    let xml = fs::read_to_string(&xml_path).expect("ime_config.xml should be written");
    assert!(xml.contains("<Japanese>\n      <imeName>GPUI测试输入法</imeName>"), "{xml}");

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn dialogs_language_switch_and_deletion(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "dialogs");

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| this.open_add_ime_dialog(window, cx));
    });
    draw(vtest);
    vtest.update(|window, cx| {
        assert!(window.has_active_dialog(cx));
        window.close_all_dialogs(cx);
    });

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.add_custom_ime("待删除测试", ImeCategory::ChineseSimplified, window, cx);
            let item = this
                .input_methods
                .iter()
                .find(|i| i.display_name == "待删除测试")
                .unwrap()
                .clone();
            this.request_delete_ime(item, window, cx);
        });
    });
    draw(vtest);
    vtest.update(|window, cx| window.close_all_dialogs(cx));

    app.update(vtest, |this, _| this.page = Page::Settings);
    draw(vtest);

    for (mode, home) in [("zh-Hant", "主頁"), ("ja", "ホーム"), ("zh-Hans", "主页")] {
        vtest.update(|window, cx| {
            app.update(cx, |this, cx| this.change_language(mode, window, cx));
        });
        assert_eq!(i18n::t("Nav/Home"), home);
        draw(vtest);
    }

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.confirm_delete_game_path(r"D:\CustomWoWS", window, cx);
        });
    });
    app.update(vtest, |this, _| {
        assert!(!this.game_paths.iter().any(|p| p.path == r"D:\CustomWoWS"));
        assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
    });

    let _ = fs::remove_dir_all(&temp_dir);
}
