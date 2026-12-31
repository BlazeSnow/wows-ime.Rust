//! 第 2 步：TSF 扫描、输入法勾选、分类调整与自定义项。

use super::*;

impl WowsApp {
    pub(super) fn start_scan(&mut self, silent: bool, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn apply_scan_result(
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
        let customs: Vec<ImeItem> = self
            .input_methods
            .iter()
            .filter(|item| item.is_custom)
            .cloned()
            .collect();
        let mut seen_system: Vec<String> = Vec::new();
        let mut scanned: Vec<ImeItem> = Vec::new();
        for candidate in result.candidates {
            let key = candidate.display_name.to_lowercase();
            // 同名自定义项优先保留，跳过同名系统项，禁止出现同名两行
            if customs
                .iter()
                .any(|item| item.display_name.to_lowercase() == key)
                || seen_system.contains(&key)
            {
                continue;
            }
            seen_system.push(key);
            let existing = self.input_methods.iter().find(|item| {
                !item.is_custom
                    && item.display_name.to_lowercase() == candidate.display_name.to_lowercase()
            });
            let (category, is_selected) = existing
                .map(|item| (item.category, item.is_selected))
                .unwrap_or((candidate.category, false));
            scanned.push(ImeItem {
                display_name: candidate.display_name,
                category,
                is_custom: false,
                is_selected,
            });
        }
        scanned.extend(customs);
        self.input_methods = scanned;

        self.merge_saved_custom_ims();
        self.ensure_category_selects(window, cx);
        self.scan_outcome = Some((count, warning));

        if self.advance_after_scan && self.step == 1 {
            self.advance_after_scan = false;
            self.step = 2;
            if !silent {
                self.report_scan_outcome_now(window, cx);
            } else {
                self.report_scan_outcome(window, cx);
            }
        } else if !silent {
            self.report_scan_outcome_now(window, cx);
        } else if self.step >= 2 {
            self.report_scan_outcome(window, cx);
        }
        cx.notify();
    }

    pub(super) fn merge_saved_custom_ims(&mut self) {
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
            if self.input_methods.iter().any(|existing| {
                existing.display_name.to_lowercase() == item.display_name.to_lowercase()
            }) {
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

    pub(super) fn ensure_category_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let alive: Vec<String> = self
            .input_methods
            .iter()
            .map(|item| item.display_name.clone())
            .collect();
        self.category_selects
            .retain(|key, _| alive.iter().any(|name| name == key));

        for item in &self.input_methods {
            let selected = Self::category_index(item.category);
            if let Some(select) = self.category_selects.get(&item.display_name) {
                select.update(cx, |state, cx| {
                    state.set_selected_index(Some(IndexPath::new(selected)), window, cx);
                });
                continue;
            }
            let items = Self::category_items();
            let select =
                cx.new(|cx| SelectState::new(items, Some(IndexPath::new(selected)), window, cx));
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
            self.category_selects
                .insert(item.display_name.clone(), select);
        }
    }

    pub(super) fn change_category(
        &mut self,
        name: &str,
        category: ImeCategory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(existing) = self
            .input_methods
            .iter()
            .find(|item| item.display_name == name)
        else {
            self.ensure_category_selects(window, cx);
            return false;
        };
        if existing.is_custom {
            let persisted = PersistedInputMethod {
                display_name: name.to_string(),
                category: category.as_str().to_string(),
            };
            let result = self
                .state
                .db
                .lock()
                .map_err(|_| storage::lock_poisoned_error())
                .and_then(|conn| storage::upsert_custom_input_method(&conn, &persisted));
            if let Err(error) = result {
                push_toast(
                    window,
                    cx,
                    ToastLevel::Error,
                    i18n::t_args("Status/SaveFailed", &[error.to_string()]),
                );
                self.ensure_category_selects(window, cx);
                return false;
            }
        }
        for item in &mut self.input_methods {
            if item.display_name == name {
                item.category = category;
            }
        }
        cx.notify();
        true
    }

    pub(super) fn add_custom_ime(
        &mut self,
        display_name: &str,
        category: ImeCategory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = display_name.trim();
        if name.is_empty() {
            push_toast(
                window,
                cx,
                ToastLevel::Warning,
                i18n::t("Status/ImeNameEmpty"),
            );
            return false;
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
            return false;
        }

        let persisted = PersistedInputMethod {
            display_name: name.to_string(),
            category: category.as_str().to_string(),
        };
        let result = self
            .state
            .db
            .lock()
            .map_err(|_| storage::lock_poisoned_error())
            .and_then(|conn| storage::upsert_custom_input_method(&conn, &persisted));
        if let Err(error) = result {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error.to_string()]),
            );
            return false;
        }

        self.input_methods.push(ImeItem {
            display_name: name.to_string(),
            category,
            is_custom: true,
            is_selected: true,
        });
        self.ensure_category_selects(window, cx);
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomImeAdded"),
        );
        cx.notify();
        true
    }

    pub(super) fn confirm_delete_ime(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .input_methods
            .iter()
            .any(|item| item.is_custom && item.display_name == name)
        {
            return false;
        }
        let result = self
            .state
            .db
            .lock()
            .map_err(|_| storage::lock_poisoned_error())
            .and_then(|conn| storage::delete_custom_input_method(&conn, name).map(|_| ()));
        if let Err(error) = result {
            push_toast(
                window,
                cx,
                ToastLevel::Error,
                i18n::t_args("Status/SaveFailed", &[error.to_string()]),
            );
            return false;
        }

        self.input_methods
            .retain(|item| !(item.is_custom && item.display_name == name));
        self.category_selects.remove(name);
        push_toast(
            window,
            cx,
            ToastLevel::Success,
            i18n::t("Status/CustomImeDeleted"),
        );
        cx.notify();
        true
    }

    pub(super) fn report_scan_outcome_now(&self, window: &mut Window, cx: &mut App) {
        let Some((count, warning)) = self.scan_outcome.clone() else {
            return;
        };
        if !warning.is_empty() {
            let message = if count == 0 {
                i18n::t_args("Status/ScanCompletedNoImeWithWarning", &[warning])
            } else {
                let count_text =
                    i18n::t_args("Status/ScanCompletedWithCount", &[count.to_string()]);
                format!("{count_text}\n{warning}")
            };
            push_toast(window, cx, ToastLevel::Warning, message);
        } else {
            push_toast(
                window,
                cx,
                ToastLevel::Success,
                i18n::t_args("Status/ScanCompletedWithCount", &[count.to_string()]),
            );
        }
    }

    pub(super) fn report_scan_outcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan_notified {
            return;
        }
        if self.scan_in_flight || self.scan_outcome.is_none() {
            return;
        }
        self.scan_notified = true;
        self.report_scan_outcome_now(window, cx);
    }

    pub(super) fn selected_ime_count(&self) -> usize {
        self.input_methods
            .iter()
            .filter(|item| item.is_selected)
            .count()
    }

    pub(super) fn selected_ime_definitions(&self) -> Vec<InputMethodDefinition> {
        self.input_methods
            .iter()
            .filter(|item| item.is_selected)
            .map(|item| InputMethodDefinition {
                display_name: item.display_name.clone(),
                category: item.category,
            })
            .collect()
    }

    pub(super) fn render_ime_step(&self, cx: &mut Context<Self>) -> GroupBox {
        let muted_fg = cx.theme().muted_foreground;
        let selected_count = self.selected_ime_count();
        let total = self.input_methods.len();
        let all_selected = total > 0 && selected_count == total;

        let header = h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .px_3()
            .text_sm()
            .text_color(muted_fg)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        Checkbox::new("ime-select-all")
                            .checked(all_selected)
                            .indeterminate(selected_count > 0 && !all_selected)
                            .accessibility_label(i18n::t("Ime/SelectAll"))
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
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(180.))
                            .flex_shrink_0()
                            .child(i18n::t("ImeTableHeaderCategory.Text")),
                    )
                    .child(
                        div()
                            .w(px(96.))
                            .flex_shrink_0()
                            .child(i18n::t("ImeTableHeaderAction.Text")),
                    ),
            );

        let mut rows = v_flex().gap_1();
        if self.input_methods.is_empty() && self.scan_in_flight {
            rows = rows.child(
                h_flex()
                    .w_full()
                    .justify_center()
                    .gap_2()
                    .py_8()
                    .text_color(muted_fg)
                    .child(Spinner::new())
                    .child(i18n::t("Status/ScanningIme")),
            );
        }
        for (index, item) in self.input_methods.iter().enumerate() {
            let name_for_checkbox = item.display_name.clone();
            let name_for_row_toggle = item.display_name.clone();

            let checkbox_cell = div()
                .id(ElementId::Name(format!("ime-check-wrap-{index}").into()))
                .debug_selector(move || format!("ime-check-wrap-{index}"))
                .flex_shrink_0()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    Checkbox::new(ElementId::Name(format!("ime-check-{index}").into()))
                        .checked(item.is_selected)
                        .accessibility_label(item.display_name.clone())
                        .on_change(cx.listener(move |this, checked, _, cx| {
                            for item in &mut this.input_methods {
                                if item.display_name == name_for_checkbox {
                                    item.is_selected = *checked;
                                }
                            }
                            cx.notify();
                        })),
                );

            let mut name_area = h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(checkbox_cell)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(item.display_name.clone()),
                );

            if !item.is_custom {
                name_area =
                    name_area.child(Tag::secondary().xsmall().child(i18n::t("Ime/SystemSource")));
            }

            let select_element: AnyElement = self
                .category_selects
                .get(&item.display_name)
                .map(|select| Select::new(select).small().w_full().into_any_element())
                .unwrap_or_else(|| div().into_any_element());

            let mut action_content = div().w_full().flex().justify_end();
            if item.is_custom {
                let option_for_dialog = item.clone();
                action_content = action_content.child(with_debug_tag(
                    format!("delete-ime-btn-{index}"),
                    Button::new(ElementId::Name(format!("delete-ime-{index}").into()))
                        .ghost()
                        .small()
                        .label(i18n::t("DeleteCustomImeButtonTemplate.Content"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.request_delete_ime(option_for_dialog.clone(), window, cx);
                        })),
                ));
            }

            rows = rows.child(
                ListItem::new(ElementId::Name(format!("ime-row-{index}").into()))
                    .debug_selector(move || format!("ime-row-{index}"))
                    .rounded_lg()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .selected(item.is_selected)
                    .accessibility_label(item.display_name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        for item in &mut this.input_methods {
                            if item.display_name == name_for_row_toggle {
                                item.is_selected = !item.is_selected;
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(name_area)
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .id(ElementId::Name(
                                                format!("ime-select-cell-{index}").into(),
                                            ))
                                            .debug_selector(move || {
                                                format!("ime-select-cell-{index}")
                                            })
                                            .w(px(180.))
                                            .flex_shrink_0()
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .child(select_element),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(
                                                format!("ime-action-cell-{index}").into(),
                                            ))
                                            .w(px(96.))
                                            .flex_shrink_0()
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .child(action_content),
                                    ),
                            ),
                    ),
            );
        }

        let rows = rows
            .max_h(px(384.))
            .h_auto()
            .overflow_y_scrollbar()
            .id("ime-list-scroll");

        let buttons = h_flex()
            .gap_2()
            .child(with_debug_tag(
                "add-custom-ime-btn".to_string(),
                Button::new("add-custom-ime")
                    .outline()
                    .icon(gpui_kit::assets::IconName::Plus)
                    .label(i18n::t("AddCustomImeButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_add_ime_dialog(window, cx);
                    })),
            ))
            .child(with_debug_tag(
                "rescan-ime-btn".to_string(),
                Button::new("rescan-ime")
                    .outline()
                    .loading(self.scan_in_flight)
                    .icon(gpui_kit::assets::IconName::RefreshCw)
                    .label(i18n::t("RefreshImeButton.Content"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.scan_notified = true;
                        this.start_scan(false, window, cx);
                    })),
            ));

        Self::card(
            i18n::t("ImeSectionTitle.Text"),
            None,
            None,
            v_flex()
                .gap_3()
                .child(header)
                .child(rows)
                .child(buttons),
            cx,
        )
    }
}
