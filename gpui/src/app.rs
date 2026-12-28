//! 主窗口视图：左侧导航 + 三步向导（游戏路径 → 输入法选择 → 确认写入）+ 设置页。
//!
//! 状态全部保存在 `WowsApp` 实体上；切换页面只切换渲染分支，不重建实体，
//! 因此向导当前步骤与已勾选输入法不会因为切到设置页而丢失（与 Tauri 版一致）。

use std::cell::Cell;
use std::collections::HashMap;

use gpui_kit::component::{
    ActiveTheme, Disableable, IndexPath, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
    notification::{Notification, NotificationDelivery},
    radio::Radio,
    select::{Select, SelectEvent, SelectState},
    tag::Tag,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    error::AppError, gameconfig, i18n, language, models::{
        ImeCategory, InputMethodDefinition, InputMethodScanResult, PersistedGamePath,
        PersistedInputMethod,
    },
    scanner, service,
    state::AppState,
    storage,
};

const TOTAL_STEPS: usize = 3;
const PROJECT_WEBSITE: &str = "https://wows.blazesnow.com/";
const PROJECT_REPOSITORY: &str = "https://github.com/BlazeSnow/wows-ime.Rust";

const STEAM_DEFAULT_PATH: &str =
    r"C:\Program Files (x86)\Steam\steamapps\common\World of Warships";
const WGC_DEFAULT_PATH: &str = r"C:\Games\World_of_Warships";
const EPIC_DEFAULT_PATH: &str = r"C:\Program Files\Epic Games\WorldofWarships";
const LESTA_DEFAULT_PATH: &str = r"C:\Games\Korabli";
const CN360_DEFAULT_PATH: &str = r"C:\Games\World_of_Warships_CN360";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Settings,
}

#[derive(Clone)]
struct GamePathOption {
    display_name: String,
    path: String,
    is_custom: bool,
}

#[derive(Clone)]
struct ImeItem {
    display_name: String,
    category: ImeCategory,
    is_custom: bool,
    is_selected: bool,
}

#[derive(Clone, Copy)]
enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

fn push_toast(window: &mut Window, cx: &mut App, level: ToastLevel, message: String) {
    // 固定右下角弹出（默认在上方会挡住步骤条按钮，影响操作）
    let note = match level {
        ToastLevel::Info => Notification::info(message),
        ToastLevel::Success => Notification::success(message),
        ToastLevel::Warning => Notification::warning(message),
        ToastLevel::Error => Notification::error(message),
    }
    .placement(Anchor::BottomRight)
    .delivery(NotificationDelivery::InApp);
    window.push_notification(note, cx);
}

fn describe_app_error(error: &AppError) -> String {
    error
        .detail
        .clone()
        .unwrap_or_else(|| error.code.clone())
}

pub struct WowsApp {
    state: AppState,
    page: Page,
    step: usize,
    game_paths: Vec<GamePathOption>,
    selected_game_path: String,
    input_methods: Vec<ImeItem>,
    category_selects: HashMap<String, Entity<SelectState<Vec<String>>>>,
    language_select: Entity<SelectState<Vec<String>>>,
    language_pref: String,
    scan_in_flight: bool,
    scan_outcome: Option<(usize, String)>,
    scan_notified: bool,
    _subscriptions: Vec<Subscription>,
}

impl WowsApp {
    pub fn new(state: AppState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language_pref = service::get_language_preference(&state);
        let lang_index = Self::preference_index(&language_pref);
        let language_select = cx.new(|cx| {
            SelectState::new(
                Self::language_items(),
                Some(IndexPath::new(lang_index)),
                window,
                cx,
            )
        });

        let lang_sub = cx.subscribe_in(
            &language_select,
            window,
            |this, _, event: &SelectEvent<Vec<String>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    let mode = match value.as_str() {
                        "简体中文" => language::CHINESE_SIMPLIFIED,
                        "繁體中文" => language::CHINESE_TRADITIONAL,
                        "日本語" => language::JAPANESE,
                        _ => language::AUTOMATIC,
                    };
                    this.change_language(mode, window, cx);
                }
            },
        );

        let (game_paths, selected_game_path) = Self::initial_game_paths(&state);

        let mut app = Self {
            state,
            page: Page::Home,
            step: 1,
            game_paths,
            selected_game_path,
            input_methods: Vec::new(),
            category_selects: HashMap::new(),
            language_select,
            language_pref,
            scan_in_flight: false,
            scan_outcome: None,
            scan_notified: false,
            _subscriptions: vec![lang_sub],
        };

        app.start_scan(true, window, cx);
        app
    }

    fn language_items() -> Vec<String> {
        vec![
            i18n::t("Settings/Automatic"),
            "简体中文".to_string(),
            "繁體中文".to_string(),
            "日本語".to_string(),
        ]
    }

    fn preference_index(pref: &str) -> usize {
        match language::normalize_mode(pref) {
            language::CHINESE_SIMPLIFIED => 1,
            language::CHINESE_TRADITIONAL => 2,
            language::JAPANESE => 3,
            _ => 0,
        }
    }

    fn category_items() -> Vec<String> {
        vec![
            i18n::t("Category/ChineseSimplified"),
            i18n::t("Category/ChineseTraditional"),
            i18n::t("Category/Japanese"),
        ]
    }

    fn category_index(category: ImeCategory) -> usize {
        match category {
            ImeCategory::ChineseSimplified => 0,
            ImeCategory::ChineseTraditional => 1,
            ImeCategory::Japanese => 2,
        }
    }

    fn category_from_label(label: &str) -> Option<ImeCategory> {
        let labels = Self::category_items();
        match labels.iter().position(|item| item == label) {
            Some(0) => Some(ImeCategory::ChineseSimplified),
            Some(1) => Some(ImeCategory::ChineseTraditional),
            Some(2) => Some(ImeCategory::Japanese),
            _ => None,
        }
    }

    fn category_label(category: ImeCategory) -> String {
        match category {
            ImeCategory::ChineseSimplified => i18n::t("Category/ChineseSimplified"),
            ImeCategory::ChineseTraditional => i18n::t("Category/ChineseTraditional"),
            ImeCategory::Japanese => i18n::t("Category/Japanese"),
        }
    }

    fn preset_game_paths() -> Vec<GamePathOption> {
        [
            ("GamePathOption/Steam", STEAM_DEFAULT_PATH),
            ("GamePathOption/Wgc", WGC_DEFAULT_PATH),
            ("GamePathOption/Epic", EPIC_DEFAULT_PATH),
            ("GamePathOption/Lesta", LESTA_DEFAULT_PATH),
            ("GamePathOption/Cn360", CN360_DEFAULT_PATH),
        ]
        .into_iter()
        .map(|(key, path)| GamePathOption {
            display_name: i18n::t(key),
            path: path.to_string(),
            is_custom: false,
        })
        .collect()
    }

    fn build_game_paths(
        custom: Vec<PersistedGamePath>,
        saved_selection: &str,
    ) -> (Vec<GamePathOption>, String) {
        let mut all = Self::preset_game_paths();
        let custom_paths: Vec<GamePathOption> = custom
            .into_iter()
            .filter(|item| {
                !item.path.trim().is_empty()
                    && !all
                        .iter()
                        .any(|p| p.path.to_lowercase() == item.path.to_lowercase())
            })
            .map(|item| GamePathOption {
                display_name: if item.display_name.is_empty() {
                    item.path.clone()
                } else {
                    item.display_name
                },
                path: item.path,
                is_custom: true,
            })
            .collect();
        all.extend(custom_paths);

        let selected = all
            .iter()
            .find(|option| option.path.to_lowercase() == saved_selection.to_lowercase())
            .or_else(|| all.first())
            .map(|option| option.path.clone())
            .unwrap_or_default();
        (all, selected)
    }

    fn initial_game_paths(state: &AppState) -> (Vec<GamePathOption>, String) {
        let saved_custom = state
            .db
            .lock()
            .map(|conn| storage::load_custom_game_paths(&conn))
            .unwrap_or_default();
        let saved_selection = service::get_selected_game_path(state);
        Self::build_game_paths(saved_custom, &saved_selection)
    }

    fn refresh_preset_labels(&mut self) {
        let presets = Self::preset_game_paths();
        for option in &mut self.game_paths {
            if option.is_custom {
                continue;
            }
            if let Some(preset) = presets
                .iter()
                .find(|p| p.path.eq_ignore_ascii_case(&option.path))
            {
                option.display_name = preset.display_name.clone();
            }
        }
    }

    fn persist_selected_game_path(&self, path: &str, window: &mut Window, cx: &mut App) {
        if let Err(error) = service::save_selected_game_path(&self.state, path) {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error.to_string()]),
            );
        }
    }

    fn persist_custom_game_paths(&self, window: &mut Window, cx: &mut App) -> bool {
        let custom: Vec<PersistedGamePath> = self
            .game_paths
            .iter()
            .filter(|option| option.is_custom)
            .map(|option| PersistedGamePath {
                display_name: option.display_name.clone(),
                path: option.path.clone(),
            })
            .collect();
        let result = self
            .state
            .db
            .lock()
            .map_err(|_| "lock".to_string())
            .and_then(|conn| {
                storage::save_custom_game_paths(&conn, &custom).map_err(|error| error.to_string())
            });
        match result {
            Ok(()) => true,
            Err(error) => {
                push_toast(
                    window,
                    cx,
                    ToastLevel::Error,
                    i18n::t_args("Status/SaveFailed", &[error]),
                );
                false
            }
        }
    }

    fn select_game_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_game_path = path.to_string();
        self.persist_selected_game_path(path, window, cx);
        cx.notify();
    }

    fn add_custom_game_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picked) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let path = picked.to_string_lossy().trim().to_string();
        if path.is_empty() {
            return;
        }

        if let Some(existing) = self
            .game_paths
            .iter()
            .find(|option| option.path.to_lowercase() == path.to_lowercase())
        {
            let existing_path = existing.path.clone();
            self.select_game_path(&existing_path, window, cx);
            push_toast(
                window,
                cx,
                ToastLevel::Info,
                i18n::t("Status/CustomGamePathExists"),
            );
            return;
        }

        let name = std::path::Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.clone());
        self.game_paths.push(GamePathOption {
            display_name: name,
            path: path.clone(),
            is_custom: true,
        });
        self.select_game_path(&path, window, cx);
        if self.persist_custom_game_paths(window, cx) {
            push_toast(
                window,
                cx,
                ToastLevel::Success,
                i18n::t("Status/CustomGamePathAdded"),
            );
        }
        cx.notify();
    }

    fn open_game_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_game_path.is_empty() {
            return;
        }
        if open::that(&self.selected_game_path).is_err() {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/OpenDirectoryFailed", &[self.selected_game_path.clone()]),
            );
        }
    }

    fn request_delete_game_path(
        &mut self,
        option: GamePathOption,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let path_to_delete = option.path.clone();
        let title = i18n::t("Dialog/DeleteCustomGamePath/Title");
        let content = i18n::t_args(
            "Dialog/DeleteCustomGamePath/Content",
            &[option.display_name.clone(), option.path.clone()],
        );
        let cancel_text = i18n::t("Dialog/Common/Cancel");
        let ok_text = i18n::t("Dialog/DeleteCustomGamePath/PrimaryButton");

        window.open_dialog(cx, move |dialog, _, _| {
            let weak_ok = weak.clone();
            let path_ok = path_to_delete.clone();
            dialog
                .title(title.clone())
                .child(div().text_sm().child(content.clone()))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cancel-delete-path")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("confirm-delete-path")
                                .danger()
                                .label(ok_text.clone())
                                .on_click(move |_, window, cx| {
                                    let _ = weak_ok.update(cx, |this, cx| {
                                        this.confirm_delete_game_path(&path_ok, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    fn confirm_delete_game_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let was_selected = self.selected_game_path == path;
        self.game_paths.retain(|option| option.path != path);
        self.persist_custom_game_paths(window, cx);
        if was_selected {
            let fallback = self
                .game_paths
                .first()
                .map(|option| option.path.clone())
                .unwrap_or_default();
            self.selected_game_path = fallback.clone();
            self.persist_selected_game_path(&fallback, window, cx);
        }
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomGamePathDeleted"),
        );
        cx.notify();
    }

    fn start_scan(&mut self, silent: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan_in_flight {
            return;
        }
        self.scan_in_flight = true;
        // 不能拿 window.window_handle() 对根视图 downcast：open_window 会把视图包在 Root 里，
        // 根视图实体类型是 Root 而不是 WowsApp，downcast 永远失败导致扫描结果静默丢失。
        // 直接用本实体的 WeakEntity 更新自身；需要 &mut Window 时借外层窗口句柄回调里的 window。
        let weak_this = cx.weak_entity();
        let handle = window.window_handle();

        cx.spawn(async move |_this, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    std::panic::catch_unwind(scanner::scan)
                        .unwrap_or_else(|_| scanner::generic_failure())
                })
                .await;
            let _ = handle.update(cx, move |_, window, app_cx| {
                let _ = weak_this.update(app_cx, |this, view_cx| {
                    this.apply_scan_result(result, silent, window, view_cx);
                    view_cx.notify();
                });
            });
        })
        .detach();
    }

    fn apply_scan_result(
        &mut self,
        result: InputMethodScanResult,
        silent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scan_in_flight = false;
        let warning = result
            .warning_code
            .map(|code| i18n::format_warning(&code, &result.warning_arguments.unwrap_or_default()))
            .unwrap_or_default();

        let count = result.candidates.len();
        let mut scanned: Vec<ImeItem> = result
            .candidates
            .into_iter()
            .map(|candidate| ImeItem {
                display_name: candidate.display_name,
                category: candidate.category,
                is_custom: false,
                is_selected: false,
            })
            .collect();
        let customs: Vec<ImeItem> = self
            .input_methods
            .iter()
            .filter(|item| item.is_custom)
            .cloned()
            .collect();
        scanned.extend(customs);
        self.input_methods = scanned;

        self.merge_saved_custom_ims();
        self.ensure_category_selects(window, cx);
        self.scan_outcome = Some((count, warning));

        if !silent {
            self.report_scan_outcome_now(window, cx);
        } else if self.step >= 2 {
            self.report_scan_outcome(window, cx);
        }
    }

    fn merge_saved_custom_ims(&mut self) {
        let saved: Vec<PersistedInputMethod> = self
            .state
            .db
            .lock()
            .map(|conn| storage::load_custom_input_methods(&conn))
            .unwrap_or_default();
        for item in saved {
            if item.display_name.trim().is_empty() {
                continue;
            }
            if self
                .input_methods
                .iter()
                .any(|existing| existing.display_name.to_lowercase() == item.display_name.to_lowercase())
            {
                continue;
            }
            self.input_methods.push(ImeItem {
                display_name: item.display_name,
                category: ImeCategory::from_stored(&item.category),
                is_custom: true,
                is_selected: false,
            });
        }
    }

    fn ensure_category_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let alive: Vec<String> = self
            .input_methods
            .iter()
            .map(|item| item.display_name.clone())
            .collect();
        self.category_selects
            .retain(|key, _| alive.iter().any(|name| name == key));

        for item in &self.input_methods {
            if self.category_selects.contains_key(&item.display_name) {
                continue;
            }
            let items = Self::category_items();
            let selected = Self::category_index(item.category);
            let select = cx.new(|cx| {
                SelectState::new(items, Some(IndexPath::new(selected)), window, cx)
            });
            let name = item.display_name.clone();
            let sub = cx.subscribe_in(
                &select,
                window,
                move |this, _, event: &SelectEvent<Vec<String>>, window, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        if let Some(category) = Self::category_from_label(value) {
                            this.change_category(&name, category, window, cx);
                        }
                    }
                },
            );
            self._subscriptions.push(sub);
            self.category_selects.insert(item.display_name.clone(), select);
        }
    }

    fn change_category(
        &mut self,
        name: &str,
        category: ImeCategory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for item in &mut self.input_methods {
            if item.display_name == name {
                item.category = category;
            }
        }
        self.persist_custom_input_methods(window, cx);
        cx.notify();
    }

    fn persist_custom_input_methods(&self, window: &mut Window, cx: &mut App) {
        let custom: Vec<PersistedInputMethod> = self
            .input_methods
            .iter()
            .filter(|item| item.is_custom)
            .map(|item| PersistedInputMethod {
                display_name: item.display_name.clone(),
                category: item.category.as_str().to_string(),
            })
            .collect();
        let result = self
            .state
            .db
            .lock()
            .map_err(|_| "lock".to_string())
            .and_then(|conn| {
                storage::save_custom_input_methods(&conn, &custom)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = result {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error]),
            );
        }
    }

    fn open_add_ime_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t("Dialog/AddCustomIme/Placeholder"))
        });
        let categories = Self::category_items();
        let category_select =
            cx.new(|cx| SelectState::new(categories, Some(IndexPath::new(0)), window, cx));

        let weak = cx.entity().downgrade();
        let title = i18n::t("Dialog/AddCustomIme/Title");
        let name_label = i18n::t("Dialog/AddCustomIme/NameLabel");
        let category_label_text = i18n::t("Dialog/AddCustomIme/CategoryLabel");
        let cancel_text = i18n::t("Dialog/Common/Cancel");
        let ok_text = i18n::t("Dialog/AddCustomIme/PrimaryButton");
        let initial_focus = Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                name_input.focus_handle(cx).focus(window, cx);
            }
            let weak_ok = weak.clone();
            let input = name_input.clone();
            let select = category_select.clone();
            dialog
                .title(title.clone())
                .w(px(420.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(div().text_sm().child(name_label.clone()))
                        .child(Input::new(&input))
                        .child(div().text_sm().child(category_label_text.clone()))
                        .child(Select::new(&select).w_full()),
                )
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cancel-add-ime")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("confirm-add-ime")
                                .primary()
                                .label(ok_text.clone())
                                .on_click(move |_, window, cx| {
                                    let name = input.read(cx).value().to_string();
                                    let category = select
                                        .read(cx)
                                        .selected_value()
                                        .and_then(|v| Self::category_from_label(v))
                                        .unwrap_or(ImeCategory::ChineseSimplified);
                                    let _ = weak_ok.update(cx, |this, cx| {
                                        this.add_custom_ime(&name, category, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    fn add_custom_ime(
        &mut self,
        display_name: &str,
        category: ImeCategory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = display_name.trim();
        if name.is_empty() {
            push_toast(
                window,
                cx,
                ToastLevel::Warning,
                i18n::t("Status/ImeNameEmpty"),
            );
            return;
        }
        if self
            .input_methods
            .iter()
            .any(|item| item.display_name.to_lowercase() == name.to_lowercase())
        {
            push_toast(
                window,
                cx,
                ToastLevel::Warning,
                i18n::t("Status/ImeNameExists"),
            );
            return;
        }

        self.input_methods.push(ImeItem {
            display_name: name.to_string(),
            category,
            is_custom: true,
            is_selected: true,
        });
        self.ensure_category_selects(window, cx);
        self.persist_custom_input_methods(window, cx);
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomImeAdded"),
        );
        cx.notify();
    }

    fn request_delete_ime(
        &mut self,
        item: ImeItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let title = i18n::t("Dialog/DeleteCustomIme/Title");
        let content =
            i18n::t_args("Dialog/DeleteCustomIme/Content", &[item.display_name.clone()]);
        let cancel_text = i18n::t("Dialog/Common/Cancel");
        let ok_text = i18n::t("Dialog/DeleteCustomIme/PrimaryButton");
        let name = item.display_name.clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let weak_ok = weak.clone();
            let name_ok = name.clone();
            dialog
                .title(title.clone())
                .child(div().text_sm().child(content.clone()))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cancel-delete-ime")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("confirm-delete-ime")
                                .danger()
                                .label(ok_text.clone())
                                .on_click(move |_, window, cx| {
                                    let _ = weak_ok.update(cx, |this, cx| {
                                        this.confirm_delete_ime(&name_ok, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    fn confirm_delete_ime(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input_methods.retain(|item| item.display_name != name);
        self.category_selects.remove(name);
        self.persist_custom_input_methods(window, cx);
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomImeDeleted"),
        );
        cx.notify();
    }

    fn report_scan_outcome_now(&self, window: &mut Window, cx: &mut App) {
        let Some((count, warning)) = self.scan_outcome.clone() else {
            return;
        };
        if count == 0 && !warning.is_empty() {
            push_toast(
                window,
                cx,
                ToastLevel::Warning,
                i18n::t_args("Status/ScanCompletedNoImeWithWarning", &[warning]),
            );
        } else {
            push_toast(
                window,
                cx,
                ToastLevel::Success,
                i18n::t_args("Status/ScanCompletedWithCount", &[count.to_string()]),
            );
        }
    }

    fn report_scan_outcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan_notified {
            return;
        }
        if self.scan_in_flight || self.scan_outcome.is_none() {
            return;
        }
        self.scan_notified = true;
        self.report_scan_outcome_now(window, cx);
    }

    fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            1 => {
                if self.selected_game_path.is_empty() {
                    push_toast(
                        window,
                        cx,
                        ToastLevel::Warning,
                        i18n::t("Status/GameRootInvalid"),
                    );
                    return;
                }
                self.report_scan_outcome(window, cx);
            }
            2 => {
                if self.selected_ime_count() == 0 {
                    push_toast(
                        window,
                        cx,
                        ToastLevel::Warning,
                        i18n::t("Status/SelectAtLeastOneIme"),
                    );
                    return;
                }
            }
            _ => {}
        }
        if self.step < TOTAL_STEPS {
            self.step += 1;
            cx.notify();
        }
    }

    fn selected_ime_count(&self) -> usize {
        self.input_methods.iter().filter(|item| item.is_selected).count()
    }

    fn selected_ime_definitions(&self) -> Vec<InputMethodDefinition> {
        self.input_methods
            .iter()
            .filter(|item| item.is_selected)
            .map(|item| InputMethodDefinition {
                display_name: item.display_name.clone(),
                category: item.category,
            })
            .collect()
    }

    fn prepare_write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_ime_count() == 0 {
            push_toast(
                window,
                cx,
                ToastLevel::Warning,
                i18n::t("Status/SelectAtLeastOneIme"),
            );
            return;
        }
        if self.selected_game_path.is_empty() {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t("Status/GameRootInvalid"),
            );
            return;
        }
        if !gameconfig::has_game_executable(&self.selected_game_path) {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t("Status/GameExeNotFound"),
            );
            return;
        }
        let targets = gameconfig::resolve_target_config_files(&self.selected_game_path);
        if targets.is_empty() {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t("Status/BinVersionDirectoryNotFound"),
            );
            return;
        }
        let existing = gameconfig::count_existing_files(&targets);
        let overwrite = existing > 0;
        let title = if overwrite {
            i18n::t("Dialog/Overwrite/Title")
        } else {
            i18n::t("Dialog/AddConfig/Title")
        };
        let content = if overwrite {
            i18n::t_args("Dialog/Overwrite/Content", &[existing.to_string()])
        } else {
            i18n::t_args("Dialog/AddConfig/Content", &[targets.len().to_string()])
        };
        let cancel_text = i18n::t("Dialog/Common/Cancel");
        let ok_text = if overwrite {
            i18n::t("Dialog/Overwrite/PrimaryButton")
        } else {
            i18n::t("Dialog/AddConfig/PrimaryButton")
        };
        let weak = cx.entity().downgrade();

        window.open_dialog(cx, move |dialog, _, _| {
            let weak_ok = weak.clone();
            dialog
                .title(title.clone())
                .child(div().text_sm().child(content.clone()))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cancel-write")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("confirm-write")
                                .primary()
                                .label(ok_text.clone())
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = weak_ok.update(cx, |this, cx| {
                                        this.confirm_write(window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    fn confirm_write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let definitions = self.selected_ime_definitions();
        match service::write_config_files(&self.selected_game_path, &definitions) {
            Ok(written) => {
                push_toast(
                    window,
                    cx,
                    ToastLevel::Success,
                    i18n::t_args("Status/WriteSucceededWithCount", &[written.to_string()]),
                );
                let path = self.selected_game_path.clone();
                self.persist_selected_game_path(&path, window, cx);
                self.persist_custom_input_methods(window, cx);
            }
            Err(error) => {
                push_toast(
                    window,
                    cx,
                    ToastLevel::Error,
                    i18n::t_args("Status/WriteFailed", &[describe_app_error(&error)]),
                );
            }
        }
        cx.notify();
    }

    fn change_language(
        &mut self,
        mode: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = service::set_language_preference(&self.state, mode);
        self.language_pref = language::normalize_mode(mode).to_string();
        i18n::apply_preference(&self.language_pref);
        window.set_window_title(&i18n::t("AppDisplayName"));

        let lang_index = Self::preference_index(&self.language_pref);
        self.language_select.update(cx, |state, cx| {
            state.set_items(Self::language_items(), window, cx);
            state.set_selected_index(Some(IndexPath::new(lang_index)), window, cx);
        });

        self.refresh_preset_labels();
        let categories = Self::category_items();
        for item in &self.input_methods {
            if let Some(select) = self.category_selects.get(&item.display_name) {
                let idx = Self::category_index(item.category);
                select.update(cx, |state, cx| {
                    state.set_items(categories.clone(), window, cx);
                    state.set_selected_index(Some(IndexPath::new(idx)), window, cx);
                });
            }
        }

        cx.refresh_windows();
        cx.notify();
    }

    fn open_external(&self, url: &str, failure_key: &str, window: &mut Window, cx: &mut App) {
        if open::that(url).is_err() {
            push_toast(window, cx, ToastLevel::Error, i18n::t(failure_key));
        }
    }

    fn card(title: String, hint: Option<String>, content: Div, cx: &App) -> Div {
        let theme = cx.theme();
        let mut card = div()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .p_4()
            .gap_3()
            .child(div().text_base().font_weight(FontWeight::MEDIUM).child(title));
        if let Some(hint) = hint {
            card = card.child(div().text_sm().text_color(theme.muted_foreground).child(hint));
        }
        card.child(content)
    }
}

impl Render for WowsApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let background = theme.background;
        let foreground = theme.foreground;
        let border = theme.border;
        let sidebar_bg = theme.sidebar;
        let muted_foreground = theme.muted_foreground;
        let accent_bg = theme.secondary;
        let secondary_fg = theme.secondary_foreground;
        let hover_bg = theme.accent;

        let content = match self.page {
            Page::Home => self.render_home(cx),
            Page::Settings => self.render_settings(cx),
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(background)
            .text_color(foreground)
            .text_sm()
            .child(
                div()
                    .border_b_1()
                    .border_color(border)
                    .px_5()
                    .py_3()
                    .child(div().text_base().font_weight(FontWeight::MEDIUM).child(i18n::t("App/Title"))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(px(160.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .border_r_1()
                            .border_color(border)
                            .bg(sidebar_bg)
                            .p_3()
                            .child(self.nav_item("nav-home", i18n::t("Nav/Home"), self.page == Page::Home, accent_bg, secondary_fg, hover_bg, muted_foreground, cx))
                            .child(self.nav_item("nav-settings", i18n::t("Nav/Settings"), self.page == Page::Settings, accent_bg, secondary_fg, hover_bg, muted_foreground, cx)),
                    )
                    .child(
                        div()
                            .id("main-scroll")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .p_5()
                            .child(content),
                    ),
            )
    }
}

impl WowsApp {
    fn nav_item(
        &self,
        id: &'static str,
        label: String,
        active: bool,
        active_bg: Hsla,
        active_fg: Hsla,
        hover_bg: Hsla,
        text_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target_page = if id == "nav-home" { Page::Home } else { Page::Settings };
        div()
            .id(id)
            .flex()
            .items_center()
            .rounded_lg()
            .px_3()
            .py_2()
            .cursor_pointer()
            .when(active, |d| {
                d.bg(active_bg).text_color(active_fg).font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |d| {
                d.text_color(text_fg).hover(|s| s.bg(hover_bg))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = target_page;
                cx.notify();
            }))
            .child(label)
    }

    fn render_step_bar(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = div().flex().items_center().gap_3().child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(i18n::t_args(
                    "Step/Progress",
                    &[self.step.to_string(), TOTAL_STEPS.to_string()],
                )),
        );

        bar = bar.child(div().flex_1().h(px(1.)).bg(cx.theme().border));

        if self.step > 1 {
            bar = bar.child(
                Button::new("step-previous")
                    .outline()
                    .label(i18n::t("Step/Previous"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.step > 1 {
                            this.step -= 1;
                            cx.notify();
                        }
                        let _ = window;
                    })),
            );
        }

        if self.step < TOTAL_STEPS {
            bar.child(
                Button::new("step-next")
                    .primary()
                    .label(i18n::t("Step/Next"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_next(window, cx);
                    })),
            )
        } else {
            bar.child(
                Button::new("write-config")
                    .primary()
                    .label(i18n::t("WriteConfigButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prepare_write(window, cx);
                    })),
            )
        }
    }

    fn render_home(&mut self, cx: &mut Context<Self>) -> Div {
        let step_body = match self.step {
            1 => self.render_game_path_step(cx),
            2 => self.render_ime_step(cx),
            _ => self.render_confirm_step(cx),
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.render_step_bar(cx))
            .child(step_body)
    }

    fn render_game_path_step(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let border_color = theme.border;
        let muted_fg = theme.muted_foreground;
        let mut list = div().flex().flex_col().gap_2();

        for (index, option) in self.game_paths.iter().enumerate() {
            let path_value = option.path.clone();
            let is_selected = self.selected_game_path == option.path;
            let radio_id = ElementId::Name(format!("game-path-{index}").into());
            let label_path = path_value.clone();
            let text_cell = div()
                .id(ElementId::Name(format!("game-path-label-{index}").into()))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .flex_shrink_0()
                        .child(option.display_name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(muted_fg)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(option.path.clone()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_game_path(&label_path, window, cx);
                }));

            let mut row = div()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(border_color)
                .px_3()
                .py_2()
                .child(
                    Radio::new(radio_id)
                        .checked(is_selected)
                        .on_change({
                            let path_value = path_value.clone();
                            cx.listener(move |this, _, window, cx| {
                                this.select_game_path(&path_value, window, cx);
                            })
                        }),
                )
                .child(text_cell);

            if option.is_custom {
                let option_to_delete = option.clone();
                row = row.child(
                    Button::new(ElementId::Name(format!("delete-path-{index}").into()))
                        .ghost()
                        .xsmall()
                        .label(i18n::t("DeleteCustomGamePathButtonTemplate.Content"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.request_delete_game_path(option_to_delete.clone(), window, cx);
                        })),
                );
            }
            list = list.child(row);
        }

        let buttons = div()
            .flex()
            .gap_2()
            .child(
                Button::new("add-custom-path")
                    .outline()
                    .label(i18n::t("AddCustomGamePathButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_custom_game_path(window, cx);
                    })),
            )
            .child(
                Button::new("open-game-folder")
                    .outline()
                    .disabled(self.selected_game_path.is_empty())
                    .label(i18n::t("OpenFolderButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_game_folder(window, cx);
                    })),
            );

        Self::card(
            i18n::t("GameRootLabel.Text"),
            Some(i18n::t("GamePathSectionHint.Text")),
            div().flex().flex_col().gap_3().child(list).child(buttons),
            cx,
        )
    }

    fn render_ime_step(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let border_color = theme.border;
        let muted_fg = theme.muted_foreground;
        let selected_count = self.selected_ime_count();
        let total = self.input_methods.len();
        let all_selected = total > 0 && selected_count == total;

        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(muted_fg)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Checkbox::new("ime-select-all")
                            .checked(all_selected)
                            .indeterminate(selected_count > 0 && !all_selected)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let value = *checked;
                                for item in &mut this.input_methods {
                                    item.is_selected = value;
                                }
                                cx.notify();
                            })),
                    )
                    .child(i18n::t("ImeTableHeaderName.Text")),
            )
            .child(div().w(px(160.)).child(i18n::t("ImeTableHeaderCategory.Text")))
            .child(div().w(px(80.)).child(i18n::t("ImeTableHeaderAction.Text")));

        let mut rows = div().id("ime-list-scroll").flex().flex_col().gap_1().max_h(px(360.)).overflow_y_scroll();
        for (index, item) in self.input_methods.iter().enumerate() {
            let name_for_toggle = item.display_name.clone();
            let mut name_cell = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Checkbox::new(ElementId::Name(format!("ime-check-{index}").into()))
                        .checked(item.is_selected)
                        .on_change(cx.listener(move |this, checked, _, cx| {
                            for item in &mut this.input_methods {
                                if item.display_name == name_for_toggle {
                                    item.is_selected = *checked;
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(div().overflow_hidden().text_ellipsis().child(item.display_name.clone()));

            if !item.is_custom {
                name_cell = name_cell.child(Tag::secondary().xsmall().child(i18n::t("Ime/SystemSource")));
            }

            let select_element: AnyElement = self
                .category_selects
                .get(&item.display_name)
                .map(|select| Select::new(select).small().w_full().into_any_element())
                .unwrap_or_else(|| div().into_any_element());

            let mut action_cell = div().w(px(80.)).flex().justify_end();
            if item.is_custom {
                let option_for_dialog = item.clone();
                action_cell = action_cell.child(
                    Button::new(ElementId::Name(format!("delete-ime-{index}").into()))
                        .ghost()
                        .xsmall()
                        .label(i18n::t("DeleteCustomImeButtonTemplate.Content"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.request_delete_ime(option_for_dialog.clone(), window, cx);
                        })),
                );
            }

            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(border_color)
                    .px_3()
                    .py_1p5()
                    .child(name_cell)
                    .child(div().w(px(160.)).child(select_element))
                    .child(action_cell),
            );
        }

        let buttons = div()
            .flex()
            .gap_2()
            .child(
                Button::new("add-custom-ime")
                    .outline()
                    .label(i18n::t("AddCustomImeButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_add_ime_dialog(window, cx);
                    })),
            )
            .child(
                Button::new("rescan-ime")
                    .outline()
                    .disabled(self.scan_in_flight)
                    .label(i18n::t("RefreshImeButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.scan_notified = true;
                        this.start_scan(false, window, cx);
                    })),
            );

        Self::card(
            i18n::t("ImeSectionTitle.Text"),
            None,
            div().flex().flex_col().gap_3().child(header).child(rows).child(buttons),
            cx,
        )
    }

    fn render_confirm_step(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let border_color = theme.border;
        let selected: Vec<ImeItem> = self
            .input_methods
            .iter()
            .filter(|item| item.is_selected)
            .cloned()
            .collect();

        let mut table = div().flex().flex_col().border_1().border_color(border_color).rounded_lg();
        table = table.child(
            div()
                .flex()
                .items_center()
                .bg(theme.table_head)
                .border_b_1()
                .border_color(border_color)
                .px_3()
                .py_2()
                .text_color(muted_fg)
                .text_xs()
                .child(div().w(px(48.)).child(""))
                .child(div().flex_1().child(i18n::t("ImeTableHeaderName.Text")))
                .child(div().w(px(128.)).child(i18n::t("ImeTableHeaderCategory.Text"))),
        );
        for (index, item) in selected.iter().enumerate() {
            table = table.child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border_color)
                    .child(div().w(px(48.)).text_color(muted_fg).child((index + 1).to_string()))
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(item.display_name.clone()))
                    .child(div().w(px(128.)).child(Self::category_label(item.category))),
            );
        }

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().font_weight(FontWeight::MEDIUM).child(i18n::t("GameRootLabel.Text")))
            .child(
                div()
                    .text_color(muted_fg)
                    .child(self.selected_game_path.clone()),
            )
            .child(div().h(px(1.)).bg(border_color))
            .child(div().font_weight(FontWeight::MEDIUM).child(i18n::t("ConfirmImeSectionHeader.Text")))
            .child(table);

        Self::card(i18n::t("WriteConfigCardHeader.Text"), None, body, cx)
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;

        let language_card = Self::card(
            i18n::t("Settings/LanguageLabel"),
            Some(i18n::t("Settings/LanguageHint")),
            div()
                .w(px(224.))
                .child(Select::new(&self.language_select).w_full()),
            cx,
        );

        let website_card = Self::card(
            i18n::t("ProjectWebsiteCardHeader.Text"),
            Some(PROJECT_WEBSITE.to_string()),
            div().flex().child(
                Button::new("open-website")
                    .outline()
                    .label(i18n::t("OpenProjectWebsiteButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_external(PROJECT_WEBSITE, "Status/OpenProjectWebsiteFailed", window, cx);
                    })),
            ),
            cx,
        );

        let repo_card = Self::card(
            i18n::t("ProjectRepositoryCardHeader.Text"),
            Some(PROJECT_REPOSITORY.to_string()),
            div().flex().child(
                Button::new("open-repository")
                    .outline()
                    .label(i18n::t("OpenProjectRepositoryButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_external(PROJECT_REPOSITORY, "Status/OpenProjectRepositoryFailed", window, cx);
                    })),
            ),
            cx,
        );

        let version_card = Self::card(
            i18n::t("AppVersionCardHeader.Text"),
            None,
            div().text_sm().text_color(muted_fg).child(env!("CARGO_PKG_VERSION")),
            cx,
        );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(language_card)
            .child(website_card)
            .child(repo_card)
            .child(version_card)
    }
}

#[cfg(test)]
mod tests {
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
}
