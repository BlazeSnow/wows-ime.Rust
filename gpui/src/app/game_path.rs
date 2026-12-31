//! 第 1 步：游戏路径选择、增删与持久化。

use super::*;

impl WowsApp {
    pub(super) fn persist_selected_game_path(&self, path: &str, window: &mut Window, cx: &mut App) -> bool {
        match service::save_selected_game_path(&self.state, path) {
            Ok(()) => true,
            Err(error) => {
                push_toast(
                    window,
                    cx,
                    ToastLevel::Error,
                    i18n::t_args("Status/SaveFailed", &[error.to_string()]),
                );
                false
            }
        }
    }

    pub(super) fn select_game_path(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected_game_path != path {
            if !self.persist_selected_game_path(path, window, cx) {
                cx.notify();
                return false;
            }
            self.selected_game_path = path.to_string();
        }
        cx.notify();
        true
    }

    pub(super) fn add_custom_game_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if <Window as raw_window_handle::HasWindowHandle>::window_handle(window).is_err() {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t("Status/WindowHandleUnavailable"),
            );
            return;
        }
        let Some(picked) = rfd::FileDialog::new().set_parent(window).pick_folder() else {
            return;
        };
        let path = picked.to_string_lossy().trim().to_string();
        if path.is_empty() {
            return;
        }
        self.add_custom_game_path_at(&path, window, cx);
    }

    pub(super) fn add_custom_game_path_at(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        if let Some(existing) = self
            .game_paths
            .iter()
            .find(|option| option.path.to_lowercase() == path.to_lowercase())
        {
            let existing_path = existing.path.clone();
            let selected = self.select_game_path(&existing_path, window, cx);
            if selected {
                push_toast(
                    window,
                    cx,
                    ToastLevel::Info,
                    i18n::t("Status/CustomGamePathExists"),
                );
            }
            return selected;
        }

        let name = std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.to_string());
        let persisted = PersistedGamePath {
            display_name: name.clone(),
            path: path.to_string(),
        };
        let result = self
            .state
            .db
            .lock()
            .map_err(|_| storage::lock_poisoned_error())
            .and_then(|conn| storage::upsert_custom_game_path_and_select(&conn, &persisted));
        if let Err(error) = result {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error.to_string()]),
            );
            return false;
        }

        self.game_paths.push(GamePathOption {
            display_name: name,
            path: path.to_string(),
            is_custom: true,
        });
        self.selected_game_path = path.to_string();
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomGamePathAdded"),
        );
        cx.notify();
        true
    }

    pub(super) fn open_game_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_game_path.is_empty() {
            return;
        }
        let path = self.selected_game_path.clone();
        let bg_path = path.clone();
        let weak_this = cx.weak_entity();
        let handle = window.window_handle();

        cx.spawn(async move |_this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { open::that_detached(bg_path) })
                .await;
            let _ = handle.update(cx, move |_, window, app_cx| {
                let _ = weak_this.update(app_cx, |_, view_cx| {
                    if result.is_err() {
                        push_toast(
                            window,
                            view_cx,
                            ToastLevel::Error,
                            i18n::t_args("Status/OpenDirectoryFailed", &[path]),
                        );
                    }
                    view_cx.notify();
                });
            });
        })
        .detach();
    }

    pub(super) fn confirm_delete_game_path(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_selected = self.selected_game_path == path;
        let fallback = self
            .game_paths
            .iter()
            .find(|option| option.path != path)
            .map(|option| option.path.clone())
            .unwrap_or_default();
        let result = self
            .state
            .db
            .lock()
            .map_err(|_| storage::lock_poisoned_error())
            .and_then(|conn| {
                storage::delete_custom_game_path_and_fix_selection(&conn, path, &fallback)
            });
        if let Err(error) = result {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error.to_string()]),
            );
            return false;
        }

        self.game_paths.retain(|option| option.path != path);
        if was_selected {
            self.selected_game_path = fallback;
        }
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomGamePathDeleted"),
        );
        cx.notify();
        true
    }

    pub(super) fn render_game_path_step(&self, cx: &mut Context<Self>) -> GroupBox {
        let theme = cx.theme();
        let border_color = theme.border;
        let muted_fg = theme.muted_foreground;
        let row_hover_bg = theme.list_hover;
        let mut list = div().flex().flex_col().gap_2();

        for (index, option) in self.game_paths.iter().enumerate() {
            let row_path = option.path.clone();
            let is_selected = self.selected_game_path == option.path;
            let radio_id = ElementId::Name(format!("game-path-{index}").into());
            let radio_path = option.path.clone();

            // 只让外层 Stateful 行承担 hover / cursor / 点击，内部文本不放 id 避免嵌套交互目标抢 hover；
            // Radio 单独包一层拦截冒泡，防止点圆圈与整行点击叠加。
            let radio_cell = div()
                .id(ElementId::Name(
                    format!("game-path-radio-wrap-{index}").into(),
                ))
                .flex_shrink_0()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    Radio::new(radio_id)
                        .checked(is_selected)
                        .accessibility_label(option.display_name.clone())
                        .on_change(cx.listener(move |this, _, window, cx| {
                            this.select_game_path(&radio_path, window, cx);
                        })),
                );

            let text_cell = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_shrink_1()
                        .min_w_0()
                        .max_w(px(220.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .font_weight(FontWeight::MEDIUM)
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
                );

            let mut row = div()
                .id(ElementId::Name(format!("game-path-row-{index}").into()))
                .debug_selector(move || format!("game-path-row-{index}"))
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(border_color)
                .px_3()
                .py_2()
                .cursor_pointer()
                .hover(|style| style.bg(row_hover_bg))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_game_path(&row_path, window, cx);
                }))
                .child(radio_cell)
                .child(text_cell);

            if option.is_custom {
                let option_to_delete = option.clone();
                row = row.child(with_debug_tag(
                    format!("delete-path-btn-{index}"),
                    Button::new(ElementId::Name(format!("delete-path-{index}").into()))
                        .ghost()
                        .xsmall()
                        .label(i18n::t("DeleteCustomGamePathButtonTemplate.Content"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.request_delete_game_path(option_to_delete.clone(), window, cx);
                        })),
                ));
            }
            list = list.child(row);
        }

        let buttons = div()
            .flex()
            .gap_2()
            .child(with_debug_tag(
                "add-custom-path-btn".to_string(),
                Button::new("add-custom-path")
                    .outline()
                    .icon(gpui_kit::assets::IconName::Plus)
                    .label(i18n::t("AddCustomGamePathButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_custom_game_path(window, cx);
                    })),
            ))
            .child(with_debug_tag(
                "open-game-folder-btn".to_string(),
                Button::new("open-game-folder")
                    .outline()
                    .disabled(self.selected_game_path.is_empty())
                    .icon(gpui_kit::assets::IconName::FolderOpen)
                    .label(i18n::t("OpenFolderButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_game_folder(window, cx);
                    })),
            ));

        Self::card(
            i18n::t("GameRootLabel.Text"),
            Some(i18n::t("GamePathSectionHint.Text")),
            Some(gpui_kit::assets::IconName::Folder),
            div().flex().flex_col().gap_3().child(list).child(buttons),
            cx,
        )
    }
}
