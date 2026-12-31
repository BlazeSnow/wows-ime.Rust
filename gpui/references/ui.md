# GPUI 界面与交互规范

## 1. 整体视图树（`src/app.rs`）

```text
div (flex_col, size_full, bg=theme.background)
├── TitleBar (h=40px，左侧 AppIcon + App/Title，右侧系统最小化/最大化/关闭按钮命中区)
└── div (flex, flex_1, min_h_0)
    ├── Sidebar ("app-sidebar"，gpui-kit 原生侧边栏，w=180px，不可折叠)
    │   ├── SidebarMenu：主页 / 设置（SidebarMenuItem）
    │   └── footer：SidebarFooter + Label（版本号）
    └── overflow_y_scrollbar() 包装的原生滚动区 ("home-scroll" 或 "settings-scroll"，外层 flex_1, min_w_0，内层 p_5)
        └── match self.page：render_home(cx) 或 render_settings(cx)
```

- 主内容区与第 2 步列表的滚动使用 `gpui_kit::component::scroll::ScrollableElement::overflow_y_scrollbar()`，获得原生 `Scrollbar` 浮层而不是裸 `overflow_y_scroll`。
- **`Scrollable` 布局注意**：`Scrollable::render` 会把原 `div` 变成内部 `content`（追加 `.flex_none()`、清除 `max_h`），并把原 `div` 的 `flex_*`、`size`、`min_size`、`max_size` 复制到外层 wrapper；padding 留在内部 `content` 上随内容滚动（滚动条贴外侧边缘，不会被 padding 顶出）。需要限高滚动的容器（如第 2 步 `max_h(px(384.))`）必须同时加 `.h_auto()`，否则 wrapper 默认 `size_full()` 的 `100%` 高度会让限高计算异常。`Scrollable` 的 `.id(...)` 是固有方法，设置外层 wrapper 的 ID，各调用点位置不同也天然隔离 `ScrollHandle`。

- 标题栏只用一条自定义 `TitleBar`（`TitleBar::window_options()` 创建窗口时隐藏系统原生标题栏），不要在外面再叠一条原生标题栏。
- 主页与设置页互斥渲染，但 `WowsApp` 实体本身常驻，所以 `step`、`input_methods` 勾选/分类等**数据状态切页不丢**（与 Tauri 隐藏 DOM 的效果等价）。
- 滚动容器 ID 必须按页面区分：`home-scroll` 和 `settings-scroll`（GPUI 按元素 ID 存 `scroll_offset`，共用同一个 ID 会让两个页面共享滚动偏移）。

## 2. 侧边栏：必须用 `gpui-kit` 原生 `Sidebar`

### 标准构建方式

侧边栏直接使用 `gpui_kit::component::sidebar` 下的组件，不再自绘 `nav_item` `div` 或自定义蓝条/焦点背景：

```rust
Sidebar::new("app-sidebar")
    .w(px(180.))
    .collapsible(false)
    .collapsed(false)
    .child(
        SidebarMenu::new()
            .child(SidebarMenuItem::new(i18n::t("Nav/Home")).id("nav-home")
                .icon(Icon::new(gpui_kit::assets::IconName::House))
                .active(self.page == Page::Home)
                .on_click(/* entity.update -> switch_page(Page::Home) */))
            .child(SidebarMenuItem::new(i18n::t("Nav/Settings")).id("nav-settings")
                /* 同上，Settings */),
    )
```

### 为什么这样做（历史教训）

曾用自绘 `div` + `.track_focus` + `.focus(bg=hover_bg)` 自定义配色，出现过：

- `track_focus` 在鼠标按下瞬间把焦点移到该项，`focus_style` 覆盖掉选中背景，导致点击后选中高亮消失；
- 浅色下悬停色与侧栏底色几乎相同、深色下悬停色与选中色完全相同，视觉反馈错乱；
- 选中时字重 400↔500 变化引起文字宽度跳动。

`gpui-kit` 原生 `SidebarMenuItem` 自带正确的 `sidebar_accent` / `sidebar_accent_foreground` 样式、图标颜色、悬停与键盘焦点环，不要再用 `.style()` 或外部 `.focus` 去覆盖它的选中背景。宽度可设（如 `px(180.)`），但保持 `collapsible(false).collapsed(false)`，因为主窗口最小宽 `860` 下布局按固定侧栏宽设计（折叠改宽度不是本期需求）。

### 键盘与点击语义（组件自带，不要另写一套）

- `Sidebar` + `SidebarMenu` 内部实现 `Role::Tree` 菜单键盘模型：多个菜单共享一个 Tab 停点，焦点进入菜单后用 **Up / Down / Home / End** 移动当前行（更新内部 `MenuFocus`），**Enter / Space** 触发当前行的 `on_click` handler（`row.activate`）。
- `SidebarMenu::track_focus` 是组件 crate 私有方法，应用代码**不要调用**（也没有 `WowsApp` 的 `nav_home_focus` 字段了）；外部测试通过组件查询接口定位行，或点击聚焦菜单后发按键事件。
- 点击页面切换走 `SidebarMenuItem::on_click`（mouseup 触发，组件官方行为）。
- `WowsApp::switch_page` 幂等保护：
  - `if self.page == target_page { return; }`，再改 `self.page` 并 `cx.notify()`；
  - 因此重复点击已选中项不会产生多余 `WowsApp` 重绘（测试用 `cx.observe` 断言通知数为 0）。

## 3. 弹窗规范（`dialogs.rs` 与 `steps.rs`）

当前四类弹窗：添加自定义输入法、删除自定义路径确认、删除自定义输入法确认、覆盖/新增写入确认。

共同模式：

1. **组件选型**：
   - 三个确认框（删除路径、删除输入法、写入确认）用 `window.open_alert_dialog` 打开 GPU Kit 原生 `AlertDialog`，配 `.title(...)` 和 `.description(...)`（自动生成 `DialogTitle`/`DialogDescription` 并写入无障碍标题/描述）。`AlertDialog` **原生禁用遮罩关闭且默认无右上角 X**（不要再调已废弃的 `overlay_closable`），Esc 或“取消”按钮正常取消。
   - 添加输入法用普通 `Dialog`（表单输入需要输入框内回车提交语义）+ `.w(px(420.))`，正文用 GPU Kit **`Form::vertical()` + `Field::new().label(...)`** 排标签与控件（名称字段内放带 `add-ime-input` debug 标签的 `Input`，分类字段内放 `Select`）。
   - 四个弹窗底部统一用 GPU Kit **`DialogFooter::new()`**（自带右对齐与 `gap_2`）而不是裸 `div().flex().justify_end()`；内部确定/取消按钮仍是 `with_debug_tag` 包着的 `Button`，保留测试选择器与 `track_focus`。
2. **统一提交闭包与 `button_props`**：
   - `let submit: Rc<dyn Fn(&mut Window, &mut App) -> bool>`，封装一次实际操作并返回“是否成功/是否应关闭弹窗”。
   - `AlertDialog` 通过 `.button_props(DialogButtonProps::default().on_ok(...).on_cancel(|_, _, _| true))` 安装 `Confirm`/`Cancel` 动作回调（`Dialog` 直接用 `.on_ok(...).on_cancel(...)`）；自定义 `DialogFooter` 的确定按钮 `on_click` 调同一个闭包并按返回值决定是否 `window.close_dialog(cx)`。
   - 这样按 Enter 转换的 `Confirm` 与鼠标点确定走完全相同的逻辑；若只写自定义 footer 不接 `on_ok`，GPUI Kit 默认 `on_ok` 直接返回 `true` 关窗而不执行业务，是大坑。
3. **默认焦点**：自定义 footer 先排“取消”后排“确定”，所以确认框仍用弹窗外创建的 `cx.focus_handle()` 作 `ok_focus`，在 builder 首次执行（`Cell<bool>` 只执行一次）时 `ok_focus.focus(window, cx)` 并 `.track_focus(&ok_focus)` 到确定按钮（注意 `AlertDialog` 在有自定义 footer 时会把内部 `default_button_focus` 置空，不会覆盖这个焦点）。添加输入法弹窗初始焦点放在名称输入框（用户可直接打字）。
4. **失败不关弹窗**：添加输入法的空名/重名/写库失败返回 `false`，输入内容和弹窗保留；删除确认在 DB 写失败时返回 `false`，弹窗保留供重试或取消。
5. **写配置确认框**：`confirm_write` 只负责启动后台写入并返回是否启动成功，返回 `true` 后弹窗正常关闭，结果稍后通过 toast 呈现。

## 4. `ListItem` 行布局与点击冒泡

第 1 步路径行与第 2 步输入法行统一使用 GPU Kit 原生 `ListItem`（`gpui_kit::component::list::ListItem`）：

- **原生能力**：`.on_click(...)` 点击回调、`.hover`（组件内部管理，**不要**外部链 `.hover(...)`）、`.selected(bool)` 原生 `list_active` 选中底色（保持 `theme.list.active_highlight` 行为，不改 accent 前景对比）、`.rounded_lg()`、`.accessibility_label(...)`。
- **两个布局细节（踩坑点）**：
  1. `ListItem` 会把所有 `.child(...)` 放进内部一个普通 `div().w_full()`（非 flex 容器），所以每行**只传一个** `h_flex().w_full().min_w_0()...` 根节点，内部自行分左右两区，不要平铺多个顶层 `.child()`。
  2. `ListItem` 默认样式写死 `.text_base()` 再 `.refine_style(&self.style)`，所以每行必须链 `.text_sm()` 覆盖回 14px，避免比页面其他文字大一号。
- **点击冒泡**：GPUI 的 `on_click` 在 MouseUp 冒泡阶段触发，且**普通 `Button`/`Checkbox`/`ListItem` 的 `on_click` 不会自动 `stop_propagation`**，嵌套控件必须显式拦截：
  - 第 1 步路径行：`ListItem.on_click` 调 `select_game_path`；`Radio` 外层 `game-path-radio-wrap-{index}` 拦截冒泡（`Radio.on_change` 自己切选中）；删除按钮自身 `on_click` 首行 `cx.stop_propagation()`，且外层包 `div().flex_shrink_0()` 防止被长路径挤压。
  - 第 2 步输入法行：`ListItem.on_click` 切换该行勾选；`ime-check-wrap-{index}` 拦截勾选框冒泡（防切两次）、`ime-select-cell-{index}` 拦截分类 `Select` 冒泡、`ime-action-cell-{index}` 拦截删除按钮冒泡。所有包装层都保留 `debug_selector`，现有 `click_selector` 测试无需改 selector。
- `with_debug_tag(selector, child)` 用外层 `div().debug_selector(...)` 包装按钮而不改变按钮本身的点击逻辑（仅 `debug_assertions` 下记录 `debug_bounds`）。

## 5. 主题、语言刷新与通知

- 主题：启动 `.run` 里 `Theme::sync_system_appearance(None, cx)`；`WowsApp::new` 里 `window.observe_window_appearance` 收到系统深浅色广播后调 `Theme::sync_system_appearance(Some(window), cx)`，订阅存入 `_subscriptions`。
- 语言切换（`settings.rs` `change_language`）需同步刷新：
  1. `service::set_language_preference` 写库（失败弹 SaveFailed toast，仍继续会话切换）；
  2. `language_pref` 归一化、`i18n::apply_preference`（内部调 `gpui-kit` `set_locale`）；
  3. `window.set_window_title(&i18n::t("AppDisplayName"))`；
  4. `language_select` 的 `set_items` + `set_selected_index`（不会回发 `SelectEvent::Confirm` 造成死循环）；
  5. `refresh_preset_labels`（预设路径显示名跟随语言），以及每个分类 `SelectState` 的 `set_items` + 按模型分类重设 `set_selected_index`；
  6. `cx.refresh_windows()` + `cx.notify()`。
- Toast：统一走 `push_toast(window, cx, level, message)`，固定 `Anchor::BottomRight`（默认上方会挡步骤条/按钮），`NotificationDelivery::InApp`，按 `ToastLevel`（Info/Success/Warning/Error）映射 `Notification::info/success/warning/error`。

## 6. 卡片、设置页与各步 GPU Kit 组件选型

- **卡片（`WowsApp::card`，7 处）**：返回 `GroupBox`（`GroupBox::new().outline()`，`GroupBoxVariants` trait 需在作用域内），外框、边框、`theme.radius`、`p_4` 全由组件提供。因为 `GroupBox.title()` 渲染在边框**外**且为 muted 小字，为保留“图标+标题+hint 在卡片框内”的视觉，卡片把标题行（`h_flex` + `Icon` + 标题）与 `Label` hint 一起放进内部 `v_flex().gap_3()` 作为单个 child。各 `render_game_path_step` / `render_ime_step` / `render_confirm_step` 返回类型同步改为 `GroupBox`。
- **步骤进度条（`render_step_bar`）**：`Stepper`（`.small()`、`.text_center(true)`、`.selected_index(self.step - 1)`，三个 `StepperItem` 用 `Step/GamePath`、`Step/InputMethod`、`Step/ConfirmWrite`），节点点击走 `go_to_step`（回退直接跳，前进循环走 `go_next` 校验，不绕过拦截）。下方左侧是 `Label`（`Step/Progress`），右侧是 `Button` 组：第 3 步的写入配置按钮用 `.loading(self.write_in_flight || self.prepare_in_flight)`（GPU Kit loading 态自带 Spinner 且点击惰性，不再叠加 `.disabled()`）。
- **第 1 步路径列表**：`v_flex().gap_2()` 内放 `ListItem` 行，内部依次是 `Radio`（`accessibility_label` 为路径显示名）、显示名（`max_w(220)` 省略）、路径（`flex_1` 省略）与可选删除按钮。`RadioGroup` 只排 `Radio` 子项放不下复合行，故不使用。卡片底部按钮行是 `h_flex` 包 `Button`。
- **第 2 步输入法列表**：
  - 表头与行右区用相同的 `gap_3()` 及固定宽（分类 `px(180)`、`flex_shrink_0`；操作 `px(96)`、`flex_shrink_0`）保证列对齐；
  - 行内左侧 `Checkbox` + 名称（`min_w_0` 省略）+ 系统来源 `Tag::secondary().xsmall()`，右侧分类 `Select::new(...).small()` 与自定义项删除 `Button`；
  - 列表滚动容器是 `.max_h(px(384.)).h_auto().overflow_y_scrollbar().id("ime-list-scroll")`；
  - 列表为空且 `scan_in_flight` 时显示 `Spinner::new()` + `Status/ScanningIme` 居中提示；重新扫描按钮用 `.loading(self.scan_in_flight)` 替代原 `.disabled`。
- **第 3 步确认页**：轻量 `Table` 家族（`Table` / `TableHeader` / `TableBody` / `TableRow` / `TableHead` / `TableCell`）+ `Separator::horizontal().w_full().h(px(1.))`。分类列用 `Self::category_tag`（简体 `Tag::primary`、繁体 `Tag::warning`、日文 `Tag::info`，均 `.xsmall()`）。游戏路径用 `Label`（`.selectable(true)` 支持拖选复制，外加 `overflow_hidden().whitespace_nowrap().text_ellipsis()` 防长路径溢出）。轻量 `TableRow` 不支持行 `on_click`，故交互勾选列表用 `ListItem` 而不是 `TableRow`。
- **设置页**：语言卡片内是 `Select`；官网与仓库卡片的 URL 用 GPU Kit `Link`，下方保留 `Button`。`Link` 只传 `.on_click` 调 `open_external`（统一失败 toast），**不要同时传 `.href()`**——`Link` 的 `on_click` 里会先 `cx.open_url(href)` 再调 `on_click`，两者都传会打开两次。`Link` 本身无 Tab 焦点（仅指针可达），所以下方必须保留原生 `Button` 供键盘访问。版本号用 `Label::new(...).selectable(true)`。

## 7. 无障碍与键盘可达

- 侧边栏交给 GPU Kit `SidebarMenu`（`Role::Tree` / `Role::TreeItem`，自带方向键和焦点环）；步骤节点 `StepperTrigger` 自带 `role(Button)`、Tab 焦点与 Enter 激活（已接通 `go_to_step`）。`AlertDialog` 的 `.title`/`.description` 会自动写入无障碍名称与描述。
- `ListItem` 与原先的裸行 `div` 一样不会自动设置 `tab_index`（鼠标整行点击），键盘用户通过行内 Tab 可达的原生 `Checkbox`（勾选）、`Select`、`Button` 完成操作；行已设置 `.accessibility_label(...)`。`Label` 自带 `Role::Label` 与 `aria_value`；`Button` loading 态自动展示进度图标且禁止重复触发。
- Radio 补 `.accessibility_label(路径显示名)`；表头全选 Checkbox 补 `.accessibility_label(i18n::t("Ime/SelectAll"))`；行 Checkbox 补 `.accessibility_label(输入法名称)`（否则读屏只念“复选框”）。
- 弹窗确认按钮默认聚焦、`on_ok`/`on_cancel` 已接通，键盘可完整走完所有确认/取消流程。
