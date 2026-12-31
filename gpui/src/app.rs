//! 主窗口视图：左侧导航 + 三步向导（游戏路径 → 输入法选择 → 确认写入）+ 设置页。
//!
//! 子模块分工：
//! - `game_path` / `input_method` / `steps`：三步各自的业务逻辑与视图
//! - `dialogs`：添加与删除确认弹窗
//! - `settings`：设置页与语言切换
//! - `tests`：无头 UI 测试

mod dialogs;
mod game_path;
mod input_method;
mod settings;
mod steps;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::HashMap;

use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
    notification::{Notification, NotificationDelivery},
    radio::Radio,
    select::{Select, SelectEvent, SelectState},
    tag::Tag,
    ActiveTheme, Disableable, Icon, IndexPath, Sizable, Theme, ThemeStyled, TitleBar, WindowExt,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    error::AppError,
    gameconfig, i18n, language,
    models::{
        ImeCategory, InputMethodDefinition, InputMethodScanResult, PersistedGamePath,
        PersistedInputMethod,
    },
    scanner, service,
    state::AppState,
    storage,
};

pub(super) const TOTAL_STEPS: usize = 3;
const PROJECT_WEBSITE: &str = "https://wows.blazesnow.com/";
const PROJECT_REPOSITORY: &str = "https://github.com/BlazeSnow/wows-ime.Rust";

const STEAM_DEFAULT_PATH: &str = r"C:\Program Files (x86)\Steam\steamapps\common\World of Warships";
const WGC_DEFAULT_PATH: &str = r"C:\Games\World_of_Warships";
const EPIC_DEFAULT_PATH: &str = r"C:\Program Files\Epic Games\WorldofWarships";
const LESTA_DEFAULT_PATH: &str = r"C:\Games\Korabli";
const CN360_DEFAULT_PATH: &str = r"C:\Games\World_of_Warships_CN360";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    match error.code.as_str() {
        "ErrorNoInputMethodSelected" => i18n::t("Status/SelectAtLeastOneIme"),
        "ErrorBinVersionDirectoryNotFound" => i18n::t("Status/BinVersionDirectoryNotFound"),
        "ErrorWriteConfigFailed" => match error.detail.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            Some(detail) => detail.to_string(),
            None => i18n::t("Status/WriteTargetNotWritable"),
        },
        _ => error.detail.clone().unwrap_or_else(|| error.code.clone()),
    }
}

/// 给按钮包一层带 `debug_selector` 的容器：非测试构建下是空操作，测试里可通过
/// `VisualTestContext::debug_bounds` 拿到屏幕坐标做真实鼠标点击模拟。
fn with_debug_tag(selector: String, element: impl IntoElement) -> Div {
    div().debug_selector(move || selector).child(element)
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
    advance_after_scan: bool,
    prepare_in_flight: bool,
    write_in_flight: bool,
    scan_outcome: Option<(usize, String)>,
    scan_notified: bool,
    nav_home_focus: FocusHandle,
    nav_settings_focus: FocusHandle,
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

        // 实时跟随系统深浅色：Windows 下 GPUI 平台层监听系统广播 WM_SETTINGCHANGE
        //（ImmersiveColorSet）并回调到窗口外观观察者，这里收到通知后同步 Theme。
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        });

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
            advance_after_scan: false,
            prepare_in_flight: false,
            write_in_flight: false,
            scan_outcome: None,
            scan_notified: false,
            nav_home_focus: cx.focus_handle(),
            nav_settings_focus: cx.focus_handle(),
            _subscriptions: vec![lang_sub, appearance_sub],
        };

        app.merge_saved_custom_ims();
        app.ensure_category_selects(window, cx);
        app.start_scan(true, window, cx);
        app
    }

    pub(super) fn language_items() -> Vec<String> {
        vec![
            i18n::t("Settings/Automatic"),
            "简体中文".to_string(),
            "繁體中文".to_string(),
            "日本語".to_string(),
        ]
    }

    pub(super) fn preference_index(pref: &str) -> usize {
        match language::normalize_mode(pref) {
            language::CHINESE_SIMPLIFIED => 1,
            language::CHINESE_TRADITIONAL => 2,
            language::JAPANESE => 3,
            _ => 0,
        }
    }

    pub(super) fn category_items() -> Vec<String> {
        vec![
            i18n::t("Category/ChineseSimplified"),
            i18n::t("Category/ChineseTraditional"),
            i18n::t("Category/Japanese"),
        ]
    }

    pub(super) fn category_index(category: ImeCategory) -> usize {
        match category {
            ImeCategory::ChineseSimplified => 0,
            ImeCategory::ChineseTraditional => 1,
            ImeCategory::Japanese => 2,
        }
    }

    pub(super) fn category_from_label(label: &str) -> Option<ImeCategory> {
        let labels = Self::category_items();
        match labels.iter().position(|item| item == label) {
            Some(0) => Some(ImeCategory::ChineseSimplified),
            Some(1) => Some(ImeCategory::ChineseTraditional),
            Some(2) => Some(ImeCategory::Japanese),
            _ => None,
        }
    }

    pub(super) fn category_label(category: ImeCategory) -> String {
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

    pub(super) fn refresh_preset_labels(&mut self) {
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

    pub(crate) fn card(
        title: String,
        hint: Option<String>,
        icon: Option<gpui_kit::assets::IconName>,
        content: Div,
        cx: &App,
    ) -> Div {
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
            .child({
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_base()
                    .font_weight(FontWeight::MEDIUM);
                if let Some(icon) = icon {
                    row = row.child(
                        gpui_kit::component::Icon::new(icon)
                            .size_4()
                            .text_color(theme.muted_foreground),
                    );
                }
                row.child(title)
            });
        if let Some(hint) = hint {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(hint),
            );
        }
        card.child(content)
    }
}

impl Render for WowsApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let background = theme.background;
        let foreground = theme.foreground;
        let border = theme.border;
        let sidebar_bg = theme.sidebar;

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
                // 唯一标题栏：左侧展示功能描述标题，右侧由 TitleBar 绘制系统风格的最小化/最大化/关闭按钮
                TitleBar::new().h(px(40.)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(img(crate::APP_ICON_ASSET).w(px(20.)).h(px(20.)))
                        .child(i18n::t("App/Title")),
                ),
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
                            .child(self.nav_item(
                                "nav-home",
                                gpui_kit::assets::IconName::House,
                                i18n::t("Nav/Home"),
                                self.page == Page::Home,
                                window,
                                cx,
                            ))
                            .child(self.nav_item(
                                "nav-settings",
                                gpui_kit::assets::IconName::Settings,
                                i18n::t("Nav/Settings"),
                                self.page == Page::Settings,
                                window,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id(match self.page {
                                Page::Home => "home-scroll",
                                Page::Settings => "settings-scroll",
                            })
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
    fn switch_page(&mut self, target_page: Page, cx: &mut Context<Self>) {
        if self.page == target_page {
            return;
        }
        self.page = target_page;
        cx.notify();
    }

    pub(super) fn nav_item(
        &self,
        id: &'static str,
        icon: gpui_kit::assets::IconName,
        label: String,
        active: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let active_bg = theme.list_active;
        let active_fg = theme.list_highlight_foreground;
        let hover_bg = theme.sidebar_accent;
        let hover_fg = theme.sidebar_accent_foreground;
        let text_fg = theme.sidebar_foreground.opacity(0.78);
        let indicator_color = if active {
            active_fg
        } else {
            theme.list_active.opacity(0.)
        };

        let target_page = if id == "nav-home" {
            Page::Home
        } else {
            Page::Settings
        };
        let focus_handle = if id == "nav-home" {
            self.nav_home_focus.clone()
        } else {
            self.nav_settings_focus.clone()
        };

        // 选中/未选中统一 MEDIUM 字重、固定行高与绝对定位左侧指示条，避免切换瞬间文字跳动；
        // 不用 focus 背景覆盖选中色（鼠标按下 track_focus 抢焦点会把高亮冲掉），只给键盘焦点画焦点环。
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .tab_index(0)
            .track_focus(&focus_handle)
            .role(gpui_kit::Role::Button)
            .aria_label(label.clone())
            .when(
                focus_handle.is_focused(window) && window.last_input_was_keyboard(),
                |d| d.focus_ring_style(window, cx),
            )
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(px(38.))
            .rounded_lg()
            .gap_2()
            .px_3()
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .when(active, |d| d.bg(active_bg).text_color(active_fg))
            .when(!active, |d| {
                d.text_color(text_fg)
                    .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            })
            .active(move |s| s.bg(active_bg))
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.switch_page(target_page, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.switch_page(target_page, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &gpui_kit::KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                if key == "enter" || key == "space" {
                    this.switch_page(target_page, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(11.))
                    .w(px(3.))
                    .h(px(16.))
                    .rounded_full()
                    .bg(indicator_color),
            )
            .child(Icon::new(icon).size_4())
            .child(label)
    }
}
