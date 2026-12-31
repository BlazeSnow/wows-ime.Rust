//! 设置页：语言即时切换、官网、仓库与版本信息。

use super::*;

impl WowsApp {
    pub(super) fn change_language(
        &mut self,
        mode: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = service::set_language_preference(&self.state, mode) {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error.to_string()]),
            );
        }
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

    pub(super) fn open_external(&self, url: &str, failure_key: &str, window: &mut Window, cx: &mut App) {
        if open::that_detached(url).is_err() {
            push_toast(window, cx, ToastLevel::Error, i18n::t(failure_key));
        }
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;

        let language_card = Self::card(
            i18n::t("Settings/LanguageLabel"),
            Some(i18n::t("Settings/LanguageHint")),
            Some(gpui_kit::assets::IconName::Languages),
            div()
                .w(px(224.))
                .child(Select::new(&self.language_select).w_full()),
            cx,
        );

        let website_card = Self::card(
            i18n::t("ProjectWebsiteCardHeader.Text"),
            None,
            Some(gpui_kit::assets::IconName::Globe),
            v_flex()
                .items_start()
                .gap_2()
                .child(
                    Link::new("website-url-link")
                        .child(PROJECT_WEBSITE)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_external(
                                PROJECT_WEBSITE,
                                "Status/OpenProjectWebsiteFailed",
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("open-website")
                        .outline()
                        .label(i18n::t("OpenProjectWebsiteButton.Content"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_external(
                                PROJECT_WEBSITE,
                                "Status/OpenProjectWebsiteFailed",
                                window,
                                cx,
                            );
                        })),
                ),
            cx,
        );

        let repo_card = Self::card(
            i18n::t("ProjectRepositoryCardHeader.Text"),
            None,
            Some(gpui_kit::assets::IconName::GitBranch),
            v_flex()
                .items_start()
                .gap_2()
                .child(
                    Link::new("repo-url-link")
                        .child(PROJECT_REPOSITORY)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_external(
                                PROJECT_REPOSITORY,
                                "Status/OpenProjectRepositoryFailed",
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("open-repository")
                        .outline()
                        .label(i18n::t("OpenProjectRepositoryButton.Content"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_external(
                                PROJECT_REPOSITORY,
                                "Status/OpenProjectRepositoryFailed",
                                window,
                                cx,
                            );
                        })),
                ),
            cx,
        );

        let version_card = Self::card(
            i18n::t("AppVersionCardHeader.Text"),
            None,
            Some(gpui_kit::assets::IconName::Info),
            Label::new(env!("CARGO_PKG_VERSION"))
                .text_sm()
                .text_color(muted_fg)
                .selectable(true),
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
