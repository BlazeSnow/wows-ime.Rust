# GPUI 界面与交互规范

## 1. 整体视图树（`src/app.rs`）

```text
div (flex_col, size_full, bg=theme.background)
├── TitleBar (h=40px，左侧 AppIcon + App/Title，右侧系统最小化/最大化/关闭按钮命中区)
└── div (flex, flex_1, min_h_0)
    ├── Sidebar ("app-sidebar"，gpui-kit 原生侧边栏，w=180px，不可折叠)
    └── div ("home-scroll" 或 "settings-scroll"，flex_1, min_w_0, overflow_y_scroll, p_5)
        └── match self.page：render_home(cx) 或 render_settings(cx)
```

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

## 4. 点击冒泡与交互目标

GPUI 的 `div.on_click` 在 MouseUp 冒泡阶段触发，且**普通 `Button` 的 `on_click` 不会自动 `stop_propagation`**，必须显式处理嵌套点击：

- 第 1 步路径行：
  - 整行 `div` 负责 hover、`cursor_pointer` 和选中；
  - 单选圈外层包 `radio_cell`（带 `.id(...)` 的 Stateful 容器）并 `.on_click(|_, _, cx| cx.stop_propagation())`，单选圈自身 `on_change` 负责切换选中；
  - 自定义路径删除按钮：在 `on_click` 闭包**首行**调用 `cx.stop_propagation()`（否则点删除会冒泡选中该行，确认删除后又错误回退到预设首项）。测试已通过真实鼠标点击覆盖该回归。
- 第 2 步输入法行：
  - 勾选框外层 `ime-check-wrap-{index}` 拦截冒泡，防止点勾选框与整行 toggle 叠加变成切两次；
  - 分类下拉列 `ime-select-cell-{index}` 拦截冒泡，防止下拉选择改变勾选状态；
  - 操作列 `ime-action-cell-{index}` 拦截冒泡，删除按钮点击不触发行勾选切换。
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

## 6. 布局与文本溢出约束

- 路径行 `text_cell` 加 `overflow_hidden()`：显示名 `flex_shrink_1().min_w_0().max_w(px(220.)).overflow_hidden().text_ellipsis()`，路径 `flex_1().min_w_0().overflow_hidden().text_ellipsis()`，避免 255 字符文件夹名把右侧路径和删除按钮挤出或叠字。
- 步骤进度条（`render_step_bar`）：用 GPU Kit **`Stepper`**（`.small()`、`.text_center(true)`、`.selected_index(self.step - 1)`，三个 `StepperItem` 文本用 `Step/GamePath`、`Step/InputMethod`、`Step/ConfirmWrite` 三语短标题），连接线由 `Stepper` 自带；下方一行左侧是 `Step/Progress` 小字、右侧是 `Button` 组（上一步 / 下一步或写入配置）。`Stepper` 节点可点击，走 `go_to_step`：点更早步骤直接回退；点更后步骤循环调 `go_next`，遇到校验拦截（未选路径、未勾输入法、扫描未完待推进等）即停止，绝不绕过校验直跳第 3 步。
- 第 3 步汇总表：使用 GPU Kit 轻量 **`Table` 家族**（`Table` / `TableHeader` / `TableBody` / `TableRow` / `TableHead` / `TableCell`，无 `TableState` 委托），`.small()` 紧凑尺寸；固定列显式 `.w(px(56.)).min_w(px(56.))`（序号）与 `.w(px(128.)).min_w(px(128.))`（分类，覆盖组件默认 `MIN_CELL_WIDTH=100`），名称列 `min_w_0()` 内部套 `overflow_hidden().text_ellipsis()` 省略长文本；`selected_game_path` 同样加省略截断。路径下方分隔线用 `Separator::horizontal().w_full().h(px(1.))`（`Separator` 内部线是 absolute 定位，外层需显式 `h(px(1.))`）。
- 保留为布局容器（不强换组件的部分）：
  - `WowsApp::card`（7 处卡片）：内部标题+图标+hint 位于框内的卡片壳，参数 `content: impl IntoElement` 以便容纳 `Table`；`GroupBox` 默认把标题放在框外，会改变卡片视觉布局，故保留卡片壳。
  - 第 2 步交互勾选表行壳：需要固定表头、整行点击切换勾选以及三个防冒泡列区；轻量 `TableRow` 不内置行 `on_click` 且固定列有 `MIN_CELL_WIDTH=100`，行内 `Checkbox`/`Select`/`Tag`/`Button` 已全部是 GPU Kit 组件。
  - 第 1 步路径复合行壳：`RadioGroup` 只排 `Radio` 子项放不下行内删除按钮，保留自定义行容器（内层 `Radio`/`Button` 为 GPU Kit）。
- 第 2 步行内名称文本补 `min_w_0()` 配合 `overflow_hidden().text_ellipsis()`。

## 7. 无障碍与键盘可达

- 侧边栏交给 GPU Kit `SidebarMenu`（`Role::Tree` / `Role::TreeItem`，自带方向键和焦点环）；步骤节点 `StepperTrigger` 自带 `role(Button)`、Tab 焦点与 Enter 激活（已接通 `go_to_step`）。`AlertDialog` 的 `.title`/`.description` 会自动写入无障碍名称与描述。
- 自定义交互 `div` 若承担按钮角色，需有 `.tab_index(0)`（会设 `focusable` 与 `tab_stop`）、`.track_focus`、`.role(Role::Button)`、`.on_key_down` 与键盘焦点环（仅键盘焦点时显示，不盖选中态）。
- Radio 补 `.accessibility_label(路径显示名)`；表头全选 Checkbox 补 `.accessibility_label(i18n::t("Ime/SelectAll"))`；行 Checkbox 补 `.accessibility_label(输入法名称)`（否则读屏只念“复选框”）。
- 弹窗确认按钮默认聚焦、`on_ok`/`on_cancel` 已接通，键盘可完整走完所有确认/取消流程。
