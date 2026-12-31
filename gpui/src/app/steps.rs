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
        if self.prepare_in_flight || self.write_in_flight {
            return;
        }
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

        self.prepare_in_flight = true;
        cx.notify();
        let game_root = self.selected_game_path.clone();
        let weak_this = cx.weak_entity();
        let handle = window.window_handle();

        cx.spawn(async move |_this, cx| {
            let check = cx
                .background_executor()
                .spawn(async move {
                    let has_exe = gameconfig::has_game_executable(&game_root);
                    let targets = if has_exe {
                        gameconfig::resolve_target_config_files(&game_root)
                    } else {
                        Vec::new()
                    };
                    let targets_len = targets.len();
                    let existing = if has_exe {
                        gameconfig::count_existing_files(&targets)
                    } else {
                        0
                    };
                    (has_exe, targets_len, existing)
                })
                .await;

            let _ = handle.update(cx, move |_, window, app_cx| {
                let _ = weak_this.update(app_cx, |this, view_cx| {
                    this.prepare_in_flight = false;
                    let (has_exe, targets_len, existing) = check;
                    if !has_exe {
                        push_toast(
                            window,
                            view_cx,
                            ToastLevel::Error,
                            i18n::t("Status/GameExeNotFound"),
                        );
                    } else if targets_len == 0 {
                        push_toast(
                            window,
                            view_cx,
                            ToastLevel::Error,
                            i18n::t("Status/BinVersionDirectoryNotFound"),
                        );
                    } else {
                        this.open_write_confirm_dialog(window, view_cx, existing, targets_len);
                    }
                    view_cx.notify();
                });
            });
        })
        .detach();
    }

    fn open_write_confirm_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        existing: usize,
        targets_len: usize,
    ) {
        let overwrite = existing > 0;
        let title = if overwrite {
            i18n::t("Dialog/Overwrite/Title")
        } else {
            i18n::t("Dialog/AddConfig/Title")
        };
        let content = if overwrite {
            i18n::t_args("Dialog/Overwrite/Content", &[existing.to_string()])
        } else {
            i18n::t_args("Dialog/AddConfig/Content", &[targets_len.to_string()])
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
                weak.update(cx, |this, cx| this.confirm_write(window, cx))
                    .unwrap_or(false)
            })
        };

        window.open_alert_dialog(cx, move |alert, window, cx| {
            if focus_once.replace(false) {
                ok_focus.focus(window, cx);
            }
            let submit_ok = submit.clone();
            let submit_click = submit.clone();
            let ok_focus_track = ok_focus.clone();
            alert
                .title(title.clone())
                .description(content.clone())
                .button_props(
                    DialogButtonProps::default()
                        .on_ok(move |_, window, cx| submit_ok(window, cx))
                        .on_cancel(|_, _, _| true),
                )
                .footer(
                    DialogFooter::new()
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

    pub(super) fn confirm_write(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.write_in_flight {
            return false;
        }
        if self.selected_ime_count() == 0 {
            push_toast(
                window,
                cx,
                ToastLevel::Warning,
                i18n::t("Status/SelectAtLeastOneIme"),
            );
            return false;
        }
        if self.selected_game_path.is_empty() {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t("Status/GameRootInvalid"),
            );
            return false;
        }

        self.write_in_flight = true;
        cx.notify();
        let game_root = self.selected_game_path.clone();
        let bg_root = game_root.clone();
        let definitions = self.selected_ime_definitions();
        let weak_this = cx.weak_entity();
        let handle = window.window_handle();

        cx.spawn(async move |_this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { service::write_config_files(&bg_root, &definitions) })
                .await;
            let _ = handle.update(cx, move |_, window, app_cx| {
                let _ = weak_this.update(app_cx, |this, view_cx| {
                    this.write_in_flight = false;
                    match result {
                        Ok(written) => {
                            push_toast(
                                window,
                                view_cx,
                                ToastLevel::Success,
                                i18n::t_args("Status/WriteSucceededWithCount", &[written.to_string()]),
                            );
                            this.persist_selected_game_path(&game_root, window, view_cx);
                        }
                        Err(error) => {
                            push_toast(
                                window,
                                view_cx,
                                ToastLevel::Error,
                                i18n::t_args("Status/WriteFailed", &[describe_app_error(&error)]),
                            );
                        }
                    }
                    view_cx.notify();
                });
            });
        })
        .detach();
        true
    }

    pub(super) fn go_to_step(
        &mut self,
        target_step: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = target_step.clamp(1, TOTAL_STEPS);
        if target < self.step {
            self.step = target;
            cx.notify();
            return;
        }
        while self.step < target {
            let before = self.step;
            self.go_next(window, cx);
            if self.step == before {
                break;
            }
        }
    }

    pub(super) fn render_step_bar(&self, cx: &mut Context<Self>) -> Div {
        let stepper = Stepper::new("wizard-stepper")
            .small()
            .text_center(true)
            .selected_index(self.step.saturating_sub(1))
            .items([
                StepperItem::new().child(i18n::t("Step/GamePath")),
                StepperItem::new().child(i18n::t("Step/InputMethod")),
                StepperItem::new().child(i18n::t("Step/ConfirmWrite")),
            ])
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                this.go_to_step(*index + 1, window, cx);
            }));

        let mut buttons = div().flex().items_center().gap_2();
        if self.step > 1 {
            buttons = buttons.child(with_debug_tag(
                "step-previous-btn".to_string(),
                Button::new("step-previous")
                    .outline()
                    .label(i18n::t("Step/Previous"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let previous = this.step.saturating_sub(1).max(1);
                        this.step = previous;
                        cx.notify();
                    })),
            ));
        }

        if self.step < TOTAL_STEPS {
            buttons = buttons.child(with_debug_tag(
                "step-next-btn".to_string(),
                Button::new("step-next")
                    .primary()
                    .label(i18n::t("Step/Next"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_next(window, cx);
                    })),
            ))
        } else {
            buttons = buttons.child(with_debug_tag(
                "write-config-btn".to_string(),
                Button::new("write-config")
                    .primary()
                    .loading(self.write_in_flight || self.prepare_in_flight)
                    .label(i18n::t("WriteConfigButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prepare_write(window, cx);
                    })),
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(stepper)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        Label::new(i18n::t_args(
                            "Step/Progress",
                            &[self.step.to_string(), TOTAL_STEPS.to_string()],
                        ))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                    )
                    .child(buttons),
            )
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

    pub(super) fn render_confirm_step(&self, cx: &mut Context<Self>) -> GroupBox {
        let muted_fg = cx.theme().muted_foreground;
        let selected: Vec<ImeItem> = self
            .input_methods
            .iter()
            .filter(|item| item.is_selected)
            .cloned()
            .collect();

        let mut body_rows = Vec::new();
        for (index, item) in selected.iter().enumerate() {
            body_rows.push(
                TableRow::new()
                    .id(ElementId::Name(
                        format!("confirm-ime-row-{index}").into(),
                    ))
                    .child(
                        TableCell::new()
                            .w(px(56.))
                            .min_w(px(56.))
                            .text_color(muted_fg)
                            .child((index + 1).to_string()),
                    )
                    .child(
                        TableCell::new().min_w_0().child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .font_weight(FontWeight::MEDIUM)
                                .child(item.display_name.clone()),
                        ),
                    )
                    .child(
                        TableCell::new()
                            .w(px(128.))
                            .min_w(px(128.))
                            .child(Self::category_tag(item.category)),
                    ),
            );
        }

        let table = Table::new()
            .id("confirm-ime-table")
            .small()
            .accessibility_label(i18n::t("ConfirmImeSectionHeader.Text"))
            .rounded_lg()
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(
                            TableHead::new()
                                .w(px(56.))
                                .min_w(px(56.))
                                .child(""),
                        )
                        .child(
                            TableHead::new()
                                .min_w_0()
                                .child(i18n::t("ImeTableHeaderName.Text")),
                        )
                        .child(
                            TableHead::new()
                                .w(px(128.))
                                .min_w(px(128.))
                                .child(i18n::t("ImeTableHeaderCategory.Text")),
                        ),
                ),
            )
            .child(TableBody::new().children(body_rows));

        let body = v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(i18n::t("GameRootLabel.Text")),
            )
            .child(
                Label::new(self.selected_game_path.clone())
                    .id("confirm-game-path")
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_sm()
                    .text_color(muted_fg)
                    .selectable(true),
            )
            .child(Separator::horizontal().w_full().h(px(1.)))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(i18n::t("ConfirmImeSectionHeader.Text")),
            )
            .child(table);

        Self::card(i18n::t("WriteConfigCardHeader.Text"), None, None, body, cx)
    }
}
