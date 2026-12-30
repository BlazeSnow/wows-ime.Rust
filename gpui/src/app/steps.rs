//! 向导步骤条、前后步导航与第 3 步确认写入。

use super::*;

impl WowsApp {
    pub(super) fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                if self.scan_in_flight {
                    self.advance_after_scan = true;
                    cx.notify();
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

    pub(super) fn prepare_write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let ok_focus = cx.focus_handle();
        let focus_once = std::cell::Cell::new(true);
        let submit: std::rc::Rc<dyn Fn(&mut Window, &mut App) -> bool> = {
            let weak = weak.clone();
            std::rc::Rc::new(move |window, cx| {
                weak.update(cx, |this, cx| {
                    this.confirm_write(window, cx);
                })
                .is_ok()
            })
        };

        window.open_dialog(cx, move |dialog, window, cx| {
            if focus_once.replace(false) {
                ok_focus.focus(window, cx);
            }
            let submit_ok = submit.clone();
            let submit_click = submit.clone();
            let ok_focus_track = ok_focus.clone();
            dialog
                .title(title.clone())
                .overlay_closable(false)
                .close_button(false)
                .on_ok(move |_, window, cx| submit_ok(window, cx))
                .on_cancel(|_, _, _| true)
                .child(div().text_sm().child(content.clone()))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(with_debug_tag(
                            "cancel-write-btn".to_string(),
                            Button::new("cancel-write")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ))
                        .child(with_debug_tag(
                            "confirm-write-btn".to_string(),
                            Button::new("confirm-write")
                                .primary()
                                .label(ok_text.clone())
                                .track_focus(&ok_focus_track)
                                .on_click(move |_, window, cx| {
                                    if submit_click(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        )),
                )
        });
    }

    pub(super) fn confirm_write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn render_step_bar(&self, cx: &mut Context<Self>) -> Div {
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
            bar = bar.child(with_debug_tag(
                "step-previous-btn".to_string(),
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
            ));
        }

        if self.step < TOTAL_STEPS {
            bar.child(with_debug_tag(
                "step-next-btn".to_string(),
                Button::new("step-next")
                    .primary()
                    .label(i18n::t("Step/Next"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_next(window, cx);
                    })),
            ))
        } else {
            bar.child(with_debug_tag(
                "write-config-btn".to_string(),
                Button::new("write-config")
                    .primary()
                    .label(i18n::t("WriteConfigButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prepare_write(window, cx);
                    })),
            ))
        }
    }

    pub(super) fn render_home(&mut self, cx: &mut Context<Self>) -> Div {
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

    pub(super) fn render_confirm_step(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let border_color = theme.border;
        let selected: Vec<ImeItem> = self
            .input_methods
            .iter()
            .filter(|item| item.is_selected)
            .cloned()
            .collect();

        let mut table = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(border_color)
            .rounded_lg();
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
                .child(
                    div()
                        .w(px(128.))
                        .child(i18n::t("ImeTableHeaderCategory.Text")),
                ),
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
                    .child(
                        div()
                            .w(px(48.))
                            .text_color(muted_fg)
                            .child((index + 1).to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .child(item.display_name.clone()),
                    )
                    .child(div().w(px(128.)).child(Self::category_label(item.category))),
            );
        }

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(i18n::t("GameRootLabel.Text")),
            )
            .child(
                div()
                    .text_color(muted_fg)
                    .child(self.selected_game_path.clone()),
            )
            .child(div().h(px(1.)).bg(border_color))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(i18n::t("ConfirmImeSectionHeader.Text")),
            )
            .child(table);

        Self::card(i18n::t("WriteConfigCardHeader.Text"), None, None, body, cx)
    }
}
