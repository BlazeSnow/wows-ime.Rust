//! 无头 UI 测试：驱动完整 WowsApp 渲染、步骤流转、弹窗、写入与多语言切换。
// 注意：不要在此模块用通配 glob 导入 super 或 gpui_kit，否则会把宏名 test 带进作用域，
// 让 gpui::test 宏内部生成的裸 #[test] 解析成宏自身而无限自递归。
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

// 不用 `use super::*`：避免把根模块里 `gpui_kit::*` 导入的宏 `test` 带进作用域，
// 否则 `#[gpui::test]` 生成的裸 `#[test]` 会解析成宏自身导致无限自递归。
use super::{
    describe_app_error, i18n, service, storage, AppState, Entity, ImeCategory, ImeItem, IndexPath,
    Page, PersistedGamePath, PersistedInputMethod, WowsApp, STEAM_DEFAULT_PATH,
};
use crate::error::AppError;
use crate::models::{InputMethodScanResult, ScannedImeCandidate};
use gpui::{
    point, px, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext,
};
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

fn press_key(vtest: &mut VisualTestContext, key: &str) {
    let keystroke =
        vtest.update(|_, cx| Keystroke::parse_with_os(key, cx.platform_info().os).unwrap());
    vtest.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vtest.simulate_event(KeyUpEvent { keystroke });
    vtest.run_until_parked();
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

/// 有界等待后台任务回到主线程（最多约 6 秒），成功时补一次 draw 刷新 debug_bounds。
fn wait_for(vtest: &mut VisualTestContext, mut predicate: impl FnMut(&mut VisualTestContext) -> bool) -> bool {
    for _ in 0..600 {
        vtest.run_until_parked();
        if predicate(vtest) {
            draw(vtest);
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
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
    assert!(
        wait_for(vtest, |vtest| {
            let done_prep = app.read_with(vtest, |this, _| !this.prepare_in_flight);
            done_prep && vtest.update(|window, cx| window.has_active_dialog(cx))
        }),
        "后台写入前检查完成后应打开确认对话框且 prepare_in_flight 复位"
    );
    vtest.update(|window, cx| {
        window.close_dialog(cx);
        app.update(cx, |this, cx| {
            assert!(this.confirm_write(window, cx));
        });
    });
    assert!(
        wait_for(vtest, |vtest| {
            app.read_with(vtest, |this, _| !this.write_in_flight)
        }),
        "后台写入完成后 write_in_flight 必须复位"
    );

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
    click_sidebar_item(vtest, &i18n::t("Nav/Settings"));
    app.update(vtest, |this, _| assert_eq!(this.page, Page::Settings));
    click_sidebar_item(vtest, &i18n::t("Nav/Home"));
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

    // 空名称提交：弹窗保持打开，列表不变，并有警告 toast；取消后再继续
    click_selector(vtest, "add-custom-ime-btn");
    click_selector(vtest, "confirm-add-ime-btn");
    vtest.update(|window, cx| assert!(window.has_active_dialog(cx)));
    app.update(vtest, |this, _| {
        assert_eq!(this.input_methods.len(), count_before);
    });
    click_selector(vtest, "cancel-add-ime-btn");
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));

    // 点击输入框聚焦后真实模拟键盘输入，再点「添加」
    click_selector(vtest, "add-custom-ime-btn");
    click_selector(vtest, "add-ime-input");
    vtest.simulate_input("鼠标点击添加的输入法");
    vtest.update(|_, cx| app.update(cx, |_, _| {}));
    click_selector(vtest, "confirm-add-ime-btn");
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));

    app.update(vtest, |this, _| {
        assert!(this
            .input_methods
            .iter()
            .any(|i| i.display_name == "鼠标点击添加的输入法" && i.is_custom && i.is_selected));
    });

    // 重名添加被拒，弹窗保持打开且数量不增加；取消关闭后再继续删除步骤
    click_selector(vtest, "add-custom-ime-btn");
    click_selector(vtest, "add-ime-input");
    vtest.simulate_input("鼠标点击添加的输入法");
    click_selector(vtest, "confirm-add-ime-btn");
    vtest.update(|window, cx| assert!(window.has_active_dialog(cx)));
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
    click_selector(vtest, "cancel-add-ime-btn");
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));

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
    assert!(wait_for(vtest, |vtest| {
        app.read_with(vtest, |this, _| !this.prepare_in_flight)
            && vtest.update(|window, cx| window.has_active_dialog(cx))
    }));
    click_selector(vtest, "confirm-write-btn");
    assert!(wait_for(vtest, |vtest| {
        app.read_with(vtest, |this, _| !this.write_in_flight)
            && vtest.update(|window, cx| !window.has_active_dialog(cx))
    }));

    let xml_path = game_root
        .join("bin")
        .join("12345")
        .join("res_mods")
        .join("ime_config.xml");
    let xml = fs::read_to_string(&xml_path).expect("点击确认后应生成配置文件");
    assert!(xml.contains("点击写入输入法"), "{xml}");

    // 已有配置文件时再次点击写入，走覆盖确认弹窗
    click_selector(vtest, "write-config-btn");
    assert!(wait_for(vtest, |vtest| {
        app.read_with(vtest, |this, _| !this.prepare_in_flight)
            && vtest.update(|window, cx| window.has_active_dialog(cx))
    }));
    click_selector(vtest, "confirm-write-btn");
    assert!(wait_for(vtest, |vtest| {
        app.read_with(vtest, |this, _| !this.write_in_flight)
            && vtest.update(|window, cx| !window.has_active_dialog(cx))
    }));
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

#[gpui::test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "debug_selector 仅在 debug_assertions 下记录边界"
)]
fn pointer_clicks_delete_path_button_keeps_selection_and_confirm_rules(
    cx: &mut TestAppContext,
) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "del-path-btn");

    // 选中预设路径（非自定义路径），再点击另一条自定义路径的删除按钮
    click_selector(vtest, "game-path-row-0");
    app.update(vtest, |this, _| {
        assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
    });
    let custom_idx = app.read_with(vtest, |this, _| {
        this.game_paths
            .iter()
            .position(|p| p.path == r"D:\CustomWoWS" && p.is_custom)
            .expect("自定义路径 MyCustom 应在列表中")
    });
    let del_sel = format!("delete-path-btn-{custom_idx}");

    click_selector(vtest, &del_sel);
    vtest.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "点删除按钮应弹出确认框");
    });
    app.update(vtest, |this, _| {
        assert_eq!(
            this.selected_game_path, STEAM_DEFAULT_PATH,
            "点击删除按钮不得冒泡选中当前行路径"
        );
    });

    // 确认框遮罩点击不应绕过确认直接关闭
    vtest.simulate_click(point(px(20.), px(300.)), Modifiers::default());
    vtest.run_until_parked();
    draw(vtest);
    vtest.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "点击遮罩不得关闭确认框");
    });
    app.update(vtest, |this, _| {
        assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
    });

    // 取消按钮关闭且保留路径与选中项
    click_selector(vtest, "cancel-delete-path-btn");
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));
    app.update(vtest, |this, _| {
        assert!(this.game_paths.iter().any(|p| p.path == r"D:\CustomWoWS"));
        assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
    });

    // Esc 取消同样保留路径与选中项
    click_selector(vtest, &del_sel);
    vtest.update(|window, cx| assert!(window.has_active_dialog(cx)));
    vtest.simulate_keystrokes("escape");
    draw(vtest);
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));
    app.update(vtest, |this, _| {
        assert!(this.game_paths.iter().any(|p| p.path == r"D:\CustomWoWS"));
        assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
    });

    // Enter 默认确认删除未选中路径，原选中路径保持不变
    click_selector(vtest, &del_sel);
    draw(vtest);
    vtest.run_until_parked();
    draw(vtest);
    press_key(vtest, "enter");
    draw(vtest);
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));
    app.update(vtest, |this, _| {
        assert!(!this.game_paths.iter().any(|p| p.path == r"D:\CustomWoWS"));
        assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn add_ime_dialog_enter_submits_and_invalid_input_keeps_open(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "add-ime-enter");

    let settle_dialog = |vtest: &mut VisualTestContext| {
        draw(vtest);
        vtest.run_until_parked();
        draw(vtest);
        vtest.run_until_parked();
    };

    // 空名称按 Enter：弹窗保持打开且不新增
    let count_before = app.read_with(vtest, |this, _| this.input_methods.len());
    vtest.update(|window, cx| app.update(cx, |this, cx| this.open_add_ime_dialog(window, cx)));
    settle_dialog(vtest);
    vtest.simulate_keystrokes("enter");
    draw(vtest);
    vtest.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "空名称按 Enter 后弹窗应保持打开")
    });
    app.update(vtest, |this, _| {
        assert_eq!(this.input_methods.len(), count_before);
    });

    // 重名按 Enter：弹窗保持打开且输入内容保留
    vtest.simulate_input("SavedCustomIme");
    vtest.simulate_keystrokes("enter");
    draw(vtest);
    vtest.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "重名按 Enter 后弹窗应保持打开");
        let input_value = window
            .focused_input(cx)
            .and_then(|any| any.as_input().cloned())
            .map(|entity| entity.read(cx).value().to_string());
        assert_eq!(input_value.as_deref(), Some("SavedCustomIme"), "校验失败应保留输入内容");
    });

    // Esc 取消关闭弹窗
    vtest.simulate_keystrokes("escape");
    draw(vtest);
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx)));

    // 输入新名称按 Enter：添加成功并关闭弹窗
    vtest.update(|window, cx| app.update(cx, |this, cx| this.open_add_ime_dialog(window, cx)));
    settle_dialog(vtest);
    vtest.simulate_input("回车添加的输入法");
    vtest.simulate_keystrokes("enter");
    draw(vtest);
    vtest.run_until_parked();
    vtest.update(|window, cx| assert!(!window.has_active_dialog(cx), "Enter 成功添加后应关闭弹窗"));
    app.update(vtest, |this, _| {
        assert_eq!(
            this.input_methods
                .iter()
                .filter(|i| i.display_name == "回车添加的输入法" && i.is_custom && i.is_selected)
                .count(),
            1
        );
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn rescan_preserves_selection_and_category_and_syncs_selects(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "rescan-merge");

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            let initial = InputMethodScanResult {
                candidates: vec![
                    ScannedImeCandidate {
                        display_name: "AlphaIme".into(),
                        category: ImeCategory::ChineseSimplified,
                        confidence: 1,
                    },
                    ScannedImeCandidate {
                        display_name: "CollideIme".into(),
                        category: ImeCategory::ChineseSimplified,
                        confidence: 1,
                    },
                ],
                warning_code: None,
                warning_arguments: None,
            };
            this.apply_scan_result(initial, true, window, cx);

            if let Some(alpha) = this
                .input_methods
                .iter_mut()
                .find(|i| i.display_name == "AlphaIme")
            {
                alpha.is_selected = true;
                alpha.category = ImeCategory::Japanese;
            }
            this.add_custom_ime("KeepCustomIme", ImeCategory::ChineseTraditional, window, cx);
            // 模拟与系统项同名（忽略大小写）的既有自定义项
            this.input_methods.push(ImeItem {
                display_name: "collideime".into(),
                category: ImeCategory::ChineseTraditional,
                is_custom: true,
                is_selected: true,
            });
            this.ensure_category_selects(window, cx);

            let rescan = InputMethodScanResult {
                candidates: vec![
                    ScannedImeCandidate {
                        display_name: "AlphaIme".into(),
                        category: ImeCategory::ChineseTraditional,
                        confidence: 1,
                    },
                    ScannedImeCandidate {
                        display_name: "COLLIDEIME".into(),
                        category: ImeCategory::ChineseSimplified,
                        confidence: 1,
                    },
                    ScannedImeCandidate {
                        display_name: "KeepCustomIme".into(),
                        category: ImeCategory::ChineseSimplified,
                        confidence: 1,
                    },
                    ScannedImeCandidate {
                        display_name: "BrandNewIme".into(),
                        category: ImeCategory::Japanese,
                        confidence: 1,
                    },
                ],
                warning_code: None,
                warning_arguments: None,
            };
            this.apply_scan_result(rescan, false, window, cx);

            let alpha = this
                .input_methods
                .iter()
                .find(|i| i.display_name == "AlphaIme")
                .unwrap();
            assert!(!alpha.is_custom && alpha.is_selected);
            assert_eq!(alpha.category, ImeCategory::Japanese);

            let collide_rows: Vec<&ImeItem> = this
                .input_methods
                .iter()
                .filter(|i| i.display_name.to_lowercase() == "collideime")
                .collect();
            assert_eq!(collide_rows.len(), 1, "自定义与系统同名时只能保留一条");
            assert!(collide_rows[0].is_custom);
            assert_eq!(collide_rows[0].category, ImeCategory::ChineseTraditional);
            assert!(collide_rows[0].is_selected);

            let custom_rows: Vec<&ImeItem> = this
                .input_methods
                .iter()
                .filter(|i| i.display_name == "KeepCustomIme")
                .collect();
            assert_eq!(custom_rows.len(), 1);
            assert!(custom_rows[0].is_custom);
            assert_eq!(custom_rows[0].category, ImeCategory::ChineseTraditional);

            let new_item = this
                .input_methods
                .iter()
                .find(|i| i.display_name == "BrandNewIme")
                .unwrap();
            assert!(!new_item.is_custom && !new_item.is_selected);
            assert_eq!(new_item.category, ImeCategory::Japanese);

            // 所有行的 SelectState 选中索引与值均与模型分类一致
            let labels = WowsApp::category_items();
            for item in &this.input_methods {
                let expected_idx = WowsApp::category_index(item.category);
                let select = this
                    .category_selects
                    .get(&item.display_name)
                    .expect("每个输入法都应有分类下拉状态")
                    .read(cx);
                let selected = select.selected_index(cx).expect("下拉框应有选中索引");
                assert_eq!(selected.row, expected_idx, "{}", item.display_name);
                assert_eq!(
                    select.selected_value(),
                    Some(&labels[expected_idx]),
                    "{}",
                    item.display_name
                );
            }

            // 删除自定义项不得误删同名系统项；系统项删除返回 false
            assert!(!this.confirm_delete_ime("AlphaIme", window, cx));
            assert!(this.input_methods.iter().any(|i| i.display_name == "AlphaIme"));
            assert!(this.confirm_delete_ime("collideime", window, cx));
            assert!(!this
                .input_methods
                .iter()
                .any(|i| i.display_name == "collideime"));

            // warning 非空时无论 count 是否为 0 都应弹 Warning toast 而不 panic
            let notes_before = window.notifications(cx).len();
            this.scan_outcome = Some((3, "部分输入法读取失败".into()));
            this.report_scan_outcome_now(window, cx);
            this.scan_outcome = Some((0, "输入法服务不可用".into()));
            this.report_scan_outcome_now(window, cx);
            assert!(window.notifications(cx).len() >= notes_before + 2);
        });
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn go_next_waits_for_inflight_scan_and_startup_shows_saved_custom_ims(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    cx.update(gpui_kit::init);
    let (state, temp_dir) = test_state("scan-gate");

    let holder: std::rc::Rc<std::cell::RefCell<Option<Entity<WowsApp>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let holder_inner = holder.clone();
    let (_, vtest) = cx.add_window_view(move |window, cx| {
        let app = cx.new(|cx| WowsApp::new(state, window, cx));
        *holder_inner.borrow_mut() = Some(app.clone());
        gpui_kit::base::Root::new(app, window, cx)
    });
    let app = holder.borrow().clone().unwrap();

    // 已保存的自定义输入法与下拉框在构造时即已合并（不依赖扫描结果回写）
    app.update(vtest, |this, cx| {
        let saved = this
            .input_methods
            .iter()
            .find(|i| i.display_name == "SavedCustomIme")
            .expect("启动时应合并已保存自定义输入法");
        assert!(saved.is_custom);
        assert_eq!(saved.category, ImeCategory::Japanese);
        assert!(this.category_selects.contains_key("SavedCustomIme"));
        assert_eq!(this.step, 1);
        // 模拟一次进行中的扫描，验证等待推进逻辑
        this.scan_in_flight = true;
        this.scan_outcome = None;
        let _ = cx;
    });

    vtest.update(|window, cx| app.update(cx, |this, cx| this.go_next(window, cx)));
    app.update(vtest, |this, _| {
        assert_eq!(this.step, 1, "扫描未完成时点下一步不应立即进入第 2 步");
        assert!(this.advance_after_scan);
    });

    // 扫描结果应用后自动推进到第 2 步
    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.apply_scan_result(
                InputMethodScanResult {
                    candidates: vec![ScannedImeCandidate {
                        display_name: "扫描完成输入法".into(),
                        category: ImeCategory::ChineseSimplified,
                        confidence: 1,
                    }],
                    warning_code: None,
                    warning_arguments: None,
                },
                true,
                window,
                cx,
            );
        });
    });
    app.update(vtest, |this, _| {
        assert!(!this.scan_in_flight);
        assert_eq!(this.step, 2, "扫描完成后应自动推进到第 2 步");
        assert!(!this.advance_after_scan);
    });

    // 第 2 步仍校验至少勾选一个输入法
    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            for item in &mut this.input_methods {
                item.is_selected = false;
            }
            this.go_next(window, cx);
            assert_eq!(this.step, 2);
        });
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn game_path_db_failures_keep_memory_unchanged_and_roll_back_tx(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "dbfail-path");

    // 删除 settings 表：选中写库、新增路径事务、删除路径事务均应失败并回滚
    app.update(vtest, |this, _| {
        this.state
            .db
            .lock()
            .unwrap()
            .execute_batch("DROP TABLE settings")
            .unwrap();
    });

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(!this.persist_selected_game_path(STEAM_DEFAULT_PATH, window, cx));
            this.select_game_path(STEAM_DEFAULT_PATH, window, cx);
            assert_eq!(this.selected_game_path, r"D:\CustomWoWS");

            assert!(!this.add_custom_game_path_at(r"E:\ShouldRollback", window, cx));
            assert!(!this.game_paths.iter().any(|p| p.path == r"E:\ShouldRollback"));
            assert_eq!(this.selected_game_path, r"D:\CustomWoWS");

            assert!(!this.confirm_delete_game_path(r"D:\CustomWoWS", window, cx));
            assert!(this.game_paths.iter().any(|p| p.path == r"D:\CustomWoWS"));
            assert_eq!(this.selected_game_path, r"D:\CustomWoWS");
        });
    });

    // 内存不变之外，custom_game_paths 表未整体损坏，可验证事务回滚未残留部分写入
    app.update(vtest, |this, _| {
        let conn = this.state.db.lock().unwrap();
        let rows = storage::load_custom_game_paths(&conn);
        assert!(rows.iter().any(|p| p.path == r"D:\CustomWoWS"));
        assert!(!rows.iter().any(|p| p.path == r"E:\ShouldRollback"));
        drop(conn);

        // 再删 custom_game_paths 表：直接写该表的失败同样不改内存
        this.state
            .db
            .lock()
            .unwrap()
            .execute_batch("DROP TABLE custom_game_paths")
            .unwrap();
    });
    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(!this.add_custom_game_path_at(r"E:\AnotherNew", window, cx));
            assert!(!this.confirm_delete_game_path(r"D:\CustomWoWS", window, cx));
            assert!(this.game_paths.iter().any(|p| p.path == r"D:\CustomWoWS"));
            assert_eq!(this.selected_game_path, r"D:\CustomWoWS");
        });
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn ime_db_failures_keep_memory_unchanged_and_recover_cleanly(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "dbfail-ime");

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(this.add_custom_ime("第二自定义IME", ImeCategory::ChineseTraditional, window, cx));
        });
    });

    // 用触发器制造 upsert/delete 失败，但保留原有 DB 行，便于核对失败时 DB 也未被部分修改
    app.update(vtest, |this, _| {
        this.state
            .db
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_cim_ins BEFORE INSERT ON custom_input_methods
                 BEGIN SELECT RAISE(ABORT, 'forced ime write failure'); END;
                 CREATE TRIGGER fail_cim_upd BEFORE UPDATE ON custom_input_methods
                 BEGIN SELECT RAISE(ABORT, 'forced ime write failure'); END;
                 CREATE TRIGGER fail_cim_del BEFORE DELETE ON custom_input_methods
                 BEGIN SELECT RAISE(ABORT, 'forced ime write failure'); END;",
            )
            .unwrap();
    });

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(!this.add_custom_ime("写库失败新增IME", ImeCategory::Japanese, window, cx));
            assert!(!this.input_methods.iter().any(|i| i.display_name == "写库失败新增IME"));

            // 先把下拉框拨到其它索引，模拟用户点选后写库失败，应回滚 SelectState 显示
            let select = this.category_selects.get("SavedCustomIme").unwrap().clone();
            select.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::new(0)), window, cx);
            });
            assert!(!this.change_category("SavedCustomIme", ImeCategory::ChineseSimplified, window, cx));
            let saved = this
                .input_methods
                .iter()
                .find(|i| i.display_name == "SavedCustomIme")
                .unwrap();
            assert_eq!(saved.category, ImeCategory::Japanese);
            let select = select.read(cx);
            assert_eq!(select.selected_index(cx).map(|p| p.row), Some(2));
            assert_eq!(
                select.selected_value(),
                Some(&WowsApp::category_items()[2])
            );

            assert!(!this.confirm_delete_ime("SavedCustomIme", window, cx));
            assert!(this.input_methods.iter().any(|i| i.display_name == "SavedCustomIme"));

            // 系统输入法分类仅会话内修改：即使自定义表写库失败也不受影响
            if let Some(sys_name) = this
                .input_methods
                .iter()
                .find(|i| !i.is_custom)
                .map(|i| i.display_name.clone())
            {
                assert!(this.change_category(&sys_name, ImeCategory::Japanese, window, cx));
                assert_eq!(
                    this.input_methods.iter().find(|i| i.display_name == sys_name).unwrap().category,
                    ImeCategory::Japanese
                );
            }
        });
    });

    // 失败期间 DB 原有行未被误删或误改；去掉触发器后写库恢复，内存与 DB 同步一致
    app.update(vtest, |this, _| {
        let conn = this.state.db.lock().unwrap();
        let saved: Vec<PersistedInputMethod> = storage::load_custom_input_methods(&conn);
        let saved_ime = saved
            .iter()
            .find(|i| i.display_name == "SavedCustomIme")
            .expect("失败的删除不应删掉 DB 中的 SavedCustomIme");
        assert_eq!(saved_ime.category, "Japanese");
        assert!(!saved.iter().any(|i| i.display_name == "写库失败新增IME"));

        conn.execute_batch("DROP TRIGGER fail_cim_ins; DROP TRIGGER fail_cim_upd; DROP TRIGGER fail_cim_del;")
            .unwrap();
    });

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(this.change_category("SavedCustomIme", ImeCategory::ChineseSimplified, window, cx));
            assert!(this.confirm_delete_ime("第二自定义IME", window, cx));
            assert!(this.add_custom_ime("恢复后新增IME", ImeCategory::Japanese, window, cx));

            let conn = this.state.db.lock().unwrap();
            let saved = storage::load_custom_input_methods(&conn);
            assert!(saved.iter().any(|i| i.display_name == "SavedCustomIme" && i.category == "ChineseSimplified"));
            assert!(!saved.iter().any(|i| i.display_name == "第二自定义IME"));
            assert!(saved.iter().any(|i| i.display_name == "恢复后新增IME" && i.category == "Japanese"));
        });
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn incremental_writes_preserve_external_rows_and_sync_selection(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "incr-external");

    // 模拟另一个进程/外部连接直接向同一库写入内存列表之外的行
    let other = storage::open(&temp_dir.join("settings.db")).unwrap();
    storage::upsert_custom_game_path(
        &other,
        &PersistedGamePath {
            display_name: "ExternalPath".into(),
            path: r"D:\ExternalOnlyPath".into(),
        },
    )
    .unwrap();
    storage::upsert_custom_input_method(
        &other,
        &PersistedInputMethod {
            display_name: "ExternalOnlyIme".into(),
            category: "Japanese".into(),
        },
    )
    .unwrap();

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(this.add_custom_game_path_at(r"D:\AppAddedPath", window, cx));
            assert_eq!(this.selected_game_path, r"D:\AppAddedPath");
            this.select_game_path(STEAM_DEFAULT_PATH, window, cx);
            assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);
            // 已有路径分支切回选中项，且 DB 不产生重复行
            assert!(this.add_custom_game_path_at(r"D:\CustomWoWS", window, cx));
            assert_eq!(this.selected_game_path, r"D:\CustomWoWS");

            // 删除当前选中的自定义路径：DB 的 Game.SelectedPath 在同一事务内改为回退路径
            assert!(this.confirm_delete_game_path(r"D:\CustomWoWS", window, cx));
            assert_eq!(this.selected_game_path, STEAM_DEFAULT_PATH);

            assert!(this.change_category("SavedCustomIme", ImeCategory::ChineseTraditional, window, cx));
            assert!(this.add_custom_ime("AppTransientIme", ImeCategory::Japanese, window, cx));
            assert!(this.confirm_delete_ime("AppTransientIme", window, cx));
        });
    });

    let paths = storage::load_custom_game_paths(&other);
    assert!(paths.iter().any(|p| p.path == r"D:\ExternalOnlyPath"), "外部进程新增的其它路径不应被删除");
    assert!(paths.iter().any(|p| p.path == r"D:\AppAddedPath"));
    assert_eq!(paths.iter().filter(|p| p.path == r"D:\CustomWoWS").count(), 0);
    assert_eq!(
        storage::get_setting(&other, storage::SETTING_SELECTED_GAME_PATH, ""),
        STEAM_DEFAULT_PATH
    );

    let methods = storage::load_custom_input_methods(&other);
    assert!(methods.iter().any(|m| m.display_name == "ExternalOnlyIme"), "外部进程新增的输入法不应被删除");
    assert!(methods.iter().any(|m| m.display_name == "SavedCustomIme" && m.category == "ChineseTraditional"));
    assert!(!methods.iter().any(|m| m.display_name == "AppTransientIme"));

    drop(other);
    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn language_db_failure_still_switches_session_language_and_toasts(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "lang-dbfail");

    app.update(vtest, |this, _| {
        this.state
            .db
            .lock()
            .unwrap()
            .execute_batch("DROP TABLE settings")
            .unwrap();
    });
    vtest.update(|window, cx| {
        let notes_before = window.notifications(cx).len();
        app.update(cx, |this, cx| {
            this.change_language("ja", window, cx);
            assert_eq!(this.language_pref, "ja");
            assert_eq!(i18n::t("Nav/Home"), "ホーム");
        });
        assert!(window.notifications(cx).len() > notes_before, "写库失败应弹 Error toast");
    });

    i18n::apply_preference("zh-Hans");
    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn describe_app_error_localizes_known_codes_without_raw_code() {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    for mode in ["zh-Hans", "zh-Hant", "ja"] {
        i18n::apply_preference(mode);

        let no_ime = describe_app_error(&AppError::new("ErrorNoInputMethodSelected"));
        assert_eq!(no_ime, i18n::t("Status/SelectAtLeastOneIme"), "{mode}");
        assert!(!no_ime.contains("Error"), "{mode}: {no_ime}");

        let no_bin = describe_app_error(&AppError::with_detail(
            "ErrorBinVersionDirectoryNotFound",
            "ignored detail",
        ));
        assert_eq!(no_bin, i18n::t("Status/BinVersionDirectoryNotFound"), "{mode}");
        assert!(!no_bin.contains("Error"), "{mode}: {no_bin}");

        let write_no_detail = describe_app_error(&AppError::new("ErrorWriteConfigFailed"));
        assert!(!write_no_detail.trim().is_empty());
        assert!(!write_no_detail.contains("Error"), "{mode}: {write_no_detail}");
        assert!(!write_no_detail.contains("{0}"), "{mode}: {write_no_detail}");

        let detail = "C:\\Games\\bin\\1\\res_mods\\ime_config.xml: access denied";
        let write_detail = describe_app_error(&AppError::with_detail(
            "ErrorWriteConfigFailed",
            detail,
        ));
        assert_eq!(write_detail, detail, "有 detail 时应保留具体路径与系统错误");
    }

    i18n::apply_preference("zh-Hans");
}

#[gpui::test]
fn prepare_and_confirm_write_run_in_background_without_duplicate_runs(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "bg-write");

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(this.add_custom_ime("后台写入测试IME", ImeCategory::ChineseSimplified, window, cx));
        });
    });

    let game_root = temp_dir.join("BgGame");
    fs::create_dir_all(game_root.join("bin").join("23456")).unwrap();
    fs::write(game_root.join("WorldOfWarships.exe"), b"stub").unwrap();
    let game_root_str = game_root.to_string_lossy().to_string();

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            this.select_game_path(&game_root_str, window, cx);
            this.prepare_write(window, cx);
            assert!(this.prepare_in_flight, "prepare_write 应立即置进行中标志");
            // 进行中的重复 prepare 调用直接返回，不重复跑检查
            this.prepare_write(window, cx);
            assert!(this.prepare_in_flight);
        });
        assert!(
            !window.has_active_dialog(cx),
            "后台检查未回主线程前不应同步弹出确认框"
        );
    });

    assert!(wait_for(vtest, |vtest| {
        app.read_with(vtest, |this, _| !this.prepare_in_flight)
            && vtest.update(|window, cx| window.has_active_dialog(cx))
    }));

    vtest.update(|window, cx| {
        window.close_dialog(cx);
        app.update(cx, |this, cx| {
            assert!(this.confirm_write(window, cx), "首次 confirm_write 应启动任务并返回 true");
            assert!(this.write_in_flight);
            assert!(!this.confirm_write(window, cx), "写入进行中重复调用应返回 false");
            // write_in_flight 期间 prepare_write 也不应启动
            this.prepare_write(window, cx);
            assert!(!this.prepare_in_flight);
        });
    });

    assert!(wait_for(vtest, |vtest| {
        app.read_with(vtest, |this, _| !this.write_in_flight)
            && vtest.update(|window, cx| !window.has_active_dialog(cx))
    }));

    let xml_path = game_root
        .join("bin")
        .join("23456")
        .join("res_mods")
        .join("ime_config.xml");
    let xml = fs::read_to_string(&xml_path).expect("后台写入完成后应生成配置文件");
    assert!(xml.contains("后台写入测试IME"), "{xml}");
    app.update(vtest, |this, _| {
        assert_eq!(service::get_selected_game_path(&this.state), game_root_str);
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

fn click_sidebar_item(vtest: &mut VisualTestContext, label: &str) {
    let bounds = sidebar_item_bounds(vtest, label);
    vtest.simulate_click(bounds.center(), Modifiers::default());
    vtest.run_until_parked();
    draw(vtest);
}

fn sidebar_item_bounds(
    vtest: &mut VisualTestContext,
    label: &str,
) -> gpui::Bounds<gpui::Pixels> {
    vtest.update(|window, _| {
        gpui_kit::base::test_support::find_all(window, &[], &"sidebar-item".into())
            .into_iter()
            .find(|item| item.label() == Some(label))
            .unwrap_or_else(|| panic!("找不到 GPU Kit 侧边栏项: {label}"))
            .bounds()
    })
}

fn sidebar_item_selected(vtest: &mut VisualTestContext, label: &str) -> Option<bool> {
    vtest.update(|window, _| {
        gpui_kit::base::test_support::find_all(window, &[], &"sidebar-item".into())
            .into_iter()
            .find(|item| item.label() == Some(label))
            .and_then(|item| item.selected())
    })
}

#[gpui::test]
fn gpu_kit_sidebar_pointer_switches_pages_and_skips_redundant_notify(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "gpu-kit-nav-ptr");
    draw(vtest);

    let settings_label = i18n::t("Nav/Settings");
    let home_label = i18n::t("Nav/Home");
    assert_eq!(sidebar_item_selected(vtest, &home_label), Some(true));
    assert_eq!(sidebar_item_selected(vtest, &settings_label), Some(false));

    click_sidebar_item(vtest, &settings_label);
    app.update(vtest, |this, _| assert_eq!(this.page, Page::Settings));
    assert_eq!(sidebar_item_selected(vtest, &settings_label), Some(true));
    assert_eq!(sidebar_item_selected(vtest, &home_label), Some(false));

    let notify_count = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let _sub = vtest.update(|_, cx| {
        cx.observe(&app, {
            let count = notify_count.clone();
            move |_, _| count.set(count.get() + 1)
        })
    });
    vtest.run_until_parked();

    // 重复点击当前已选中项不应触发 WowsApp 实体重绘
    click_sidebar_item(vtest, &settings_label);
    assert_eq!(notify_count.get(), 0, "点击已选中项不应触发额外实体通知");

    let before_home = notify_count.get();
    click_sidebar_item(vtest, &home_label);
    assert_eq!(notify_count.get() - before_home, 1, "切换回主页应只产生一次实体通知");
    app.update(vtest, |this, _| assert_eq!(this.page, Page::Home));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn gpu_kit_sidebar_keyboard_arrows_home_end_and_activation(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "gpu-kit-nav-kbd");

    // 点击 Home 行将菜单焦点与当前行记录交给 GPU Kit SidebarMenu 管理
    click_sidebar_item(vtest, &i18n::t("Nav/Home"));
    app.update(vtest, |this, _| assert_eq!(this.page, Page::Home));

    press_key(vtest, "down");
    draw(vtest);
    press_key(vtest, "enter");
    draw(vtest);
    app.update(vtest, |this, _| {
        assert_eq!(this.page, Page::Settings, "Down 移动到设置后按 Enter 应切到设置页")
    });

    press_key(vtest, "home");
    draw(vtest);
    press_key(vtest, "space");
    draw(vtest);
    app.update(vtest, |this, _| {
        assert_eq!(this.page, Page::Home, "Home 回到第一项后按 Space 应切回主页")
    });

    press_key(vtest, "end");
    draw(vtest);
    press_key(vtest, "enter");
    draw(vtest);
    app.update(vtest, |this, _| {
        assert_eq!(this.page, Page::Settings, "End 跳到末项后按 Enter 应进入设置页")
    });

    press_key(vtest, "up");
    draw(vtest);
    press_key(vtest, "enter");
    draw(vtest);
    app.update(vtest, |this, _| {
        assert_eq!(this.page, Page::Home, "Up 上移一项后按 Enter 应回到主页")
    });

    let _ = fs::remove_dir_all(&temp_dir);
}

#[gpui::test]
fn gpu_kit_stepper_renders_items_and_click_navigates_with_validation(cx: &mut TestAppContext) {
    let _lang_guard = i18n::TEST_LANG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    i18n::apply_preference("zh-Hans");
    let (app, vtest, temp_dir) = setup(cx, "gpu-kit-stepper");
    draw(vtest);

    let count_step_items = |vtest: &mut VisualTestContext| {
        vtest.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .filter(|s| s.role() == Some(gpui_kit::Role::ListItem))
                .count()
        })
    };
    assert_eq!(count_step_items(vtest), 3, "Stepper 应渲染 3 个步骤节点");

    vtest.update(|window, cx| {
        app.update(cx, |this, cx| {
            assert!(this.add_custom_ime("Stepper测试输入法", ImeCategory::ChineseSimplified, window, cx));
            this.go_to_step(3, window, cx);
            assert_eq!(this.step, 3, "有选中输入法时应能连续推进到第 3 步");
            this.go_to_step(2, window, cx);
            assert_eq!(this.step, 2);
            for item in &mut this.input_methods {
                item.is_selected = false;
            }
            this.go_to_step(3, window, cx);
            assert_eq!(this.step, 2, "未勾选输入法时跳到第 3 步必须被 go_next 校验拦下");
        });
    });
    draw(vtest);
    assert_eq!(count_step_items(vtest), 3);

    // 真实点击第 1 个 Stepper 节点：回到第 1 步
    let trigger_bounds = vtest.update(|window, _| {
        gpui_kit::base::test_support::find(window, &[], &("trigger", 0usize).into())
            .expect("第 1 个 Stepper trigger 应存在")
            .bounds()
    });
    vtest.simulate_click(trigger_bounds.center(), Modifiers::default());
    vtest.run_until_parked();
    draw(vtest);
    app.update(vtest, |this, _| {
        assert_eq!(this.step, 1, "点击第 1 个 Stepper 节点应回到第 1 步");
    });

    let _ = fs::remove_dir_all(&temp_dir);
}
