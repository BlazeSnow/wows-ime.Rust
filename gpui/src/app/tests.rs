//! 无头 UI 测试：驱动完整 WowsApp 渲染、步骤流转、弹窗、写入与多语言切换。
// 注意：不要在此模块用通配 glob 导入 super 或 gpui_kit，否则会把宏名 test 带进作用域，
// 让 gpui::test 宏内部生成的裸 #[test] 解析成宏自身而无限自递归。
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

// 不用 `use super::*`：避免把根模块里 `gpui_kit::*` 导入的宏 `test` 带进作用域，
// 否则 `#[gpui::test]` 生成的裸 `#[test]` 会解析成宏自身导致无限自递归。
use super::{
    i18n, service, storage, AppState, Entity, ImeCategory, Page, PersistedGamePath,
    PersistedInputMethod, WowsApp, STEAM_DEFAULT_PATH,
};
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use gpui_kit::{component::WindowExt as _, AppContext as _};

fn test_state(tag: &str) -> (AppState, PathBuf) {
    let dir = std::env::temp_dir().join(format!("wows-ime-gpui-app-{tag}-{}", std::process::id()));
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
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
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
    assert!(
        xml.contains("<Japanese>\n      <imeName>GPUI测试输入法</imeName>"),
        "{xml}"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn dialogs_language_switch_and_deletion(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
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

fn click_selector(vtest: &mut VisualTestContext, selector: &str) {
    // 测试进程内少量泄漏字符串换取 &'static str 选择器，用完进程退出即释放
    let leaked: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let bounds = vtest
        .debug_bounds(leaked)
        .unwrap_or_else(|| panic!("找不到选择器 {selector} 的边界，检查是否已 draw"));
    let center = bounds.center();
    vtest.simulate_click(center, Modifiers::default());
    vtest.run_until_parked();
    draw(vtest);
}

#[gpui::test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "debug_selector 仅在 debug_assertions 下记录边界"
)]
fn pointer_clicks_drive_steps_nav_and_rows(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "ptr-nav");

    // 点击第 1 步路径行，选择预设路径
    click_selector(vtest, "game-path-row-1");
    app.update(vtest, |this, _| {
        assert_eq!(this.selected_game_path, r"C:\Games\World_of_Warships");
    });

    // 点击「下一步」按钮进入第 2 步
    click_selector(vtest, "step-next-btn");
    app.update(vtest, |this, _| assert_eq!(this.step, 2));

    // 取预置在库中的自定义输入法所在行索引（确保存在且当前未勾选）
    let idx = app.read_with(vtest, |this, _| {
        this.input_methods
            .iter()
            .position(|i| i.display_name == "SavedCustomIme")
            .expect("SavedCustomIme 应在列表中")
    });
    let check_sel = format!("ime-check-wrap-{idx}");
    let row_sel = format!("ime-row-{idx}");

    // 直接点复选框：切一次（防二次切换回归）
    click_selector(vtest, &check_sel);
    app.update(vtest, |this, _| {
        assert!(this.input_methods[idx].is_selected, "点复选框应勾选一次");
    });
    click_selector(vtest, &check_sel);
    app.update(vtest, |this, _| {
        assert!(!this.input_methods[idx].is_selected, "再点复选框应取消一次");
    });

    // 点行整体切换
    click_selector(vtest, &row_sel);
    app.update(vtest, |this, _| {
        assert!(this.input_methods[idx].is_selected)
    });

    // 已勾选项时点击「下一步」进入第 3 步，再点「上一步」退回第 2 步
    click_selector(vtest, "step-next-btn");
    app.update(vtest, |this, _| assert_eq!(this.step, 3));
    click_selector(vtest, "step-previous-btn");
    app.update(vtest, |this, _| assert_eq!(this.step, 2));

    // 切到设置页再切回主页：步骤和勾选状态保留
    click_selector(vtest, "nav-settings");
    app.update(vtest, |this, _| assert_eq!(this.page, Page::Settings));
    click_selector(vtest, "nav-home");
    app.update(vtest, |this, _| {
        assert_eq!(this.page, Page::Home);
        assert_eq!(this.step, 2);
        assert!(this.input_methods[idx].is_selected);
    });

    // 最后点分类下拉列：不应改变该行勾选状态（防冒泡误触）
    let select_sel = format!("ime-select-cell-{idx}");
    click_selector(vtest, &select_sel);
    app.update(vtest, |this, _| {
        assert!(this.input_methods[idx].is_selected)
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "debug_selector 仅在 debug_assertions 下记录边界"
)]
fn pointer_clicks_drive_ime_dialog_add_duplicate_delete(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "ptr-dialog");

    click_selector(vtest, "step-next-btn");
    app.update(vtest, |this, _| assert_eq!(this.step, 2));

    let count_before = app.read_with(vtest, |this, _| this.input_methods.len());

    // 空名称提交：弹窗按原行为关闭，列表不变，并有警告 toast
    click_selector(vtest, "add-custom-ime-btn");
    click_selector(vtest, "confirm-add-ime-btn");
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));
    app.update(vtest, |this, _| {
        assert_eq!(this.input_methods.len(), count_before);
    });

    // 点击输入框聚焦后真实模拟键盘输入，再点「添加」
    click_selector(vtest, "add-custom-ime-btn");
    click_selector(vtest, "add-ime-input");
    vtest.simulate_input("鼠标点击添加的输入法");
    vtest.update(|_, cx| app.update(cx, |_, _| {}));
    click_selector(vtest, "confirm-add-ime-btn");

    app.update(vtest, |this, _| {
        assert!(this
            .input_methods
            .iter()
            .any(|i| i.display_name == "鼠标点击添加的输入法" && i.is_custom && i.is_selected));
    });

    // 重名添加被拒，数量不增加
    click_selector(vtest, "add-custom-ime-btn");
    click_selector(vtest, "add-ime-input");
    vtest.simulate_input("鼠标点击添加的输入法");
    click_selector(vtest, "confirm-add-ime-btn");
    app.update(vtest, |this, _| {
        assert_eq!(
            this.input_methods
                .iter()
                .filter(|i| i.display_name == "鼠标点击添加的输入法")
                .count(),
            1,
            "重名不应重复加入"
        );
    });

    // 删除：先点取消保留，再点确认移除且落库
    let idx = app.read_with(vtest, |this, _| {
        this.input_methods
            .iter()
            .position(|i| i.display_name == "鼠标点击添加的输入法")
            .unwrap()
    });
    let del_sel = format!("delete-ime-btn-{idx}");

    click_selector(vtest, &del_sel);
    click_selector(vtest, "cancel-delete-ime-btn");
    app.update(vtest, |this, _| {
        assert!(this
            .input_methods
            .iter()
            .any(|i| i.display_name == "鼠标点击添加的输入法"));
    });

    click_selector(vtest, &del_sel);
    click_selector(vtest, "confirm-delete-ime-btn");
    app.update(vtest, |this, _| {
        assert!(!this
            .input_methods
            .iter()
            .any(|i| i.display_name == "鼠标点击添加的输入法"));
    });
    let persisted = app.read_with(vtest, |this, _| {
        let conn = this.state.db.lock().unwrap();
        storage::load_custom_input_methods(&conn)
            .into_iter()
            .map(|m| m.display_name)
            .collect::<Vec<_>>()
    });
    assert!(!persisted.iter().any(|n| n == "鼠标点击添加的输入法"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "debug_selector 仅在 debug_assertions 下记录边界"
)]
fn pointer_clicks_write_config_new_then_overwrite(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "ptr-write");

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.add_custom_ime("点击写入输入法", ImeCategory::ChineseSimplified, window, cx);
        });
    });

    let game_root = temp_dir.join("FakeGame");
    fs::create_dir_all(game_root.join("bin").join("12345")).unwrap();
    fs::write(game_root.join("WorldOfWarships.exe"), b"stub").unwrap();
    let game_root_str = game_root.to_string_lossy().to_string();
    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.select_game_path(&game_root_str, window, cx)
        });
    });

    // 进入第 3 步，点击「写入配置」按钮弹出新增确认，再点确认按钮
    click_selector(vtest, "step-next-btn");
    click_selector(vtest, "step-next-btn");
    app.update(vtest, |this, _| assert_eq!(this.step, 3));

    click_selector(vtest, "write-config-btn");
    vtest.update(|window, cx| assert!(window.has_active_dialog(cx)));
    click_selector(vtest, "confirm-write-btn");

    let xml_path = game_root
        .join("bin")
        .join("12345")
        .join("res_mods")
        .join("ime_config.xml");
    let xml = fs::read_to_string(&xml_path).expect("点击确认后应生成配置文件");
    assert!(xml.contains("点击写入输入法"), "{xml}");

    // 已有配置文件时再次点击写入，走覆盖确认弹窗
    click_selector(vtest, "write-config-btn");
    vtest.update(|window, cx| assert!(window.has_active_dialog(cx)));
    click_selector(vtest, "confirm-write-btn");
    assert!(xml_path.is_file());

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn language_preference_normalization_and_roundtrip() {
    let (state, dir) = test_state("lang-pref");
    service::set_language_preference(&state, "zh-Hant").unwrap();
    assert_eq!(service::get_language_preference(&state), "zh-Hant");
    service::set_language_preference(&state, "fr-FR").unwrap();
    assert_eq!(service::get_language_preference(&state), "auto");

    // 外部写入非法值时读取回退 auto
    storage::set_setting(
        &state.db.lock().unwrap(),
        storage::SETTING_LANGUAGE,
        "bogus",
    )
    .unwrap();
    assert_eq!(service::get_language_preference(&state), "auto");

    service::save_selected_game_path(&state, r"E:\Games\WoWS").unwrap();
    drop(state);

    // 重新打开同一个库文件验证持久化
    let reopened = storage::open(&dir.join("settings.db")).unwrap();
    assert_eq!(
        storage::get_setting(&reopened, storage::SETTING_SELECTED_GAME_PATH, ""),
        r"E:\Games\WoWS"
    );
    let _ = fs::remove_dir_all(&dir);
}
