//! 添加与删除确认对话框。

use std::rc::Rc;

use super::*;

impl WowsApp {
    pub(super) fn request_delete_game_path(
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
        let ok_focus = cx.focus_handle();
        let focus_once = Cell::new(true);
        let submit: Rc<dyn Fn(&mut Window, &mut App) -> bool> = {
            let path_ok = path_to_delete.clone();
            Rc::new(move |window, cx| {
                weak.update(cx, |this, cx| {
                    this.confirm_delete_game_path(&path_ok, window, cx)
                })
                .unwrap_or(false)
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
                            "cancel-delete-path-btn".to_string(),
                            Button::new("cancel-delete-path")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ))
                        .child(with_debug_tag(
                            "confirm-delete-path-btn".to_string(),
                            Button::new("confirm-delete-path")
                                .danger()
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

    pub(super) fn open_add_ime_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let submit: Rc<dyn Fn(&mut Window, &mut App) -> bool> = {
            let input = name_input.clone();
            let select = category_select.clone();
            Rc::new(move |window, cx| {
                let name = input.read(cx).value().to_string();
                let category = select
                    .read(cx)
                    .selected_value()
                    .and_then(|v| Self::category_from_label(v))
                    .unwrap_or(ImeCategory::ChineseSimplified);
                weak.update(cx, |this, cx| {
                    this.add_custom_ime(&name, category, window, cx)
                })
                .unwrap_or(false)
            })
        };

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                name_input.focus_handle(cx).focus(window, cx);
            }
            let submit_ok = submit.clone();
            let submit_click = submit.clone();
            dialog
                .title(title.clone())
                .w(px(420.))
                .on_ok(move |_, window, cx| submit_ok(window, cx))
                .on_cancel(|_, _, _| true)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(div().text_sm().child(name_label.clone()))
                        .child(with_debug_tag(
                            "add-ime-input".to_string(),
                            Input::new(&name_input),
                        ))
                        .child(div().text_sm().child(category_label_text.clone()))
                        .child(Select::new(&category_select).w_full()),
                )
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(with_debug_tag(
                            "cancel-add-ime-btn".to_string(),
                            Button::new("cancel-add-ime")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ))
                        .child(with_debug_tag(
                            "confirm-add-ime-btn".to_string(),
                            Button::new("confirm-add-ime")
                                .primary()
                                .label(ok_text.clone())
                                .on_click(move |_, window, cx| {
                                    if submit_click(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        )),
                )
        });
    }

    pub(super) fn request_delete_ime(
        &mut self,
        item: ImeItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let title = i18n::t("Dialog/DeleteCustomIme/Title");
        let content = i18n::t_args(
            "Dialog/DeleteCustomIme/Content",
            &[item.display_name.clone()],
        );
        let cancel_text = i18n::t("Dialog/Common/Cancel");
        let ok_text = i18n::t("Dialog/DeleteCustomIme/PrimaryButton");
        let ok_focus = cx.focus_handle();
        let focus_once = Cell::new(true);
        let submit: Rc<dyn Fn(&mut Window, &mut App) -> bool> = Rc::new(move |window, cx| {
            weak.update(cx, |this, cx| {
                this.confirm_delete_ime(&item.display_name, window, cx)
            })
            .unwrap_or(false)
        });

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
                            "cancel-delete-ime-btn".to_string(),
                            Button::new("cancel-delete-ime")
                                .outline()
                                .label(cancel_text.clone())
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ))
                        .child(with_debug_tag(
                            "confirm-delete-ime-btn".to_string(),
                            Button::new("confirm-delete-ime")
                                .danger()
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
}
