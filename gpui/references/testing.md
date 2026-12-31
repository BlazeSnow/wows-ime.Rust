# GPUI 测试基线与无头 UI 测试指南

## 1. 测试命令与基线

在 `gpui/` 目录执行：

| 命令 | 当前基线 | 说明 |
| --- | --- | --- |
| `cargo test` | **98 passed, 0 failed, 0 ignored** | 完整测试集，含 4 个依赖 `debug_bounds` 的真实鼠标点击测试 |
| `cargo test --release` | **94 passed, 0 failed, 4 ignored** | 4 个 `debug_selector` 点击测试自动忽略；其余 94 项（含 GPU Kit Sidebar 与 Stepper 测试）全部真实运行 |

若新增/删除测试，同步更新 `gpui/README.md` 与 `gpui/DEVELOPMENT.md` 中的测试数量说明。CI（`gpui-release.yml`）在打包前跑 `cargo test --release`，所以**核心新功能测试尽量不要依赖 `debug_bounds`**，保证 release CI 能跑到。

`cargo check`（非测试构建）应保持零 warning：有些 import 只在 `#[cfg(test)]` 模块用到，仅跑 `cargo test` 看不出 unused import 告警，提交前跑一次 `cargo check` 确认。

## 2. 最大坑：`#[gpui::test]` 模块里的 `test` 宏自递归

`gpui_kit::*` 或根模块 `use super::*` 会把宏名 `test` 带进作用域；`#[gpui::test]` 宏展开内部生成裸 `#[test]` 属性时，会解析成宏自身，导致**无限宏自递归 / 编译栈溢出**。

- 在 `gpui/src/app/tests.rs` 顶部**禁止** `use super::*` 或 `use gpui_kit::*`（也避免再 `use gpui_kit::*` 后省略显式导入）；
- 只按名字显式导入需要的项（当前示例：`use super::{...}` 具体类型/函数、`use gpui::{point, px, KeyDownEvent, ...}`、`use gpui_kit::{component::WindowExt as _, AppContext as _}`）；
- 文件顶部已有注释提醒，新加测试模块时沿用同一模式。业务子模块自身的普通 `#[test]` 不在 `#[gpui::test]` 模块内，不受影响（但同样建议写清晰）。

## 3. 两种定位真实界面元素的方法

### 方法一：`debug_selector` + `debug_bounds`（仅 debug 有效）

我们自己的按钮/行外层常用 `with_debug_tag("step-next-btn", ...)` 或直接 `.debug_selector(...)`：

- 用 `click_selector(vtest, "selector")` 辅助函数：查 `vtest.debug_bounds(selector)` 拿中心坐标 → `vtest.simulate_click(center, Modifiers::default())` → `vtest.run_until_parked()` → `draw(vtest)`（重绘刷新边界缓存）；
- **限制**：`debug_bounds` 只在 `debug_assertions` 下记录边界。凡是用 `click_selector` 或 `vtest.debug_bounds` 的测试，必须加：

  ```rust
  #[cfg_attr(not(debug_assertions), ignore = "debug_selector 仅在 debug_assertions 下记录边界")]
  ```

  目前恰好 4 个这样的测试（`pointer_clicks_drive_steps_nav_and_rows`、`pointer_clicks_drive_ime_dialog_add_duplicate_delete`、`pointer_clicks_write_config_new_then_overwrite`、`pointer_clicks_delete_path_button_keeps_selection_and_confirm_rules`），这就是 release 下 4 ignored 的来源。release 下若不加 `ignore` 运行会因找不到选择器 panic。

### 方法二：GPUI Kit 组件的 `test-support` 快照查询（debug / release 都有效）

`gpui-kit` / `gpui` 的 dev-dependency 都开了 `test-support` feature，`gpui_kit::base::test_support` 提供按真实语义属性查询元素边界的 API（组件源码里已给内部元素加了 `.test_support()` 和 `.id(...)`）：

```rust
gpui_kit::base::test_support::find_all(window, &[], &"sidebar-item".into())
```

- `SidebarMenuItem` 的行元素 id 是 `"sidebar-item"`，`item.label()` 返回可见文案，`item.bounds()` 返回屏幕逻辑坐标，`item.selected()` 返回 `.active(...)` 设置的 `aria_selected` 状态，`item.role()` 返回 `Role::TreeItem`。
- `tests.rs` 已封装好助手（不依赖 `debug_bounds`，所以 release 下也真实执行）：
  - `click_sidebar_item(vtest, label)`：按标签找到行 `bounds.center()` 后 `simulate_click`；
  - `sidebar_item_bounds` / `sidebar_item_selected`。
- 测 GPU Kit 其它组件（如 `Select`、`Button`、`Checkbox`）时优先看组件内对应的 `.test_support()` 与内部元素 id（例如此处全选按钮外的 caret 用 `"caret"`、弹窗子菜单用 `"sidebar-submenu"`），用 `find` / `find_all` 拿 bounds 再模拟真实鼠标，而不是猜坐标偏移。

## 4. 键盘输入与鼠标事件细节

- `vtest.simulate_keystrokes("enter")` 只派发 `KeyDownEvent`（适合输入框、菜单和 dialog action），而部分聚焦 `Button` 在 **KeyUp** 才触发点击。
- `tests.rs` 的 `press_key(vtest, key)` 用 `Keystroke::parse_with_os(key, cx.platform_info().os)` 构造按键并依次 `simulate_event(KeyDownEvent)` 和 `simulate_event(KeyUpEvent)`，再 `run_until_parked()`，测试 Enter/Esc/方向键/Home/End/Space 统一用它。
- 模拟纯鼠标输入文本：先 `click_selector`（或点击 bounds 中心）聚焦输入框，再 `vtest.simulate_input("文本")`（模拟 IME/字符输入事件，而不是模拟逐字 keydown）。
- 弹窗按钮与 Enter 走同一提交闭包，改弹窗逻辑时要同时测“鼠标点确定”和“输入框/键盘 Enter”两条路径，以及“校验失败弹窗不关闭且输入保留”。

## 5. 异步后台任务的等待方式

扫描、写入前检查、写 XML 都通过 `cx.background_executor()` 在真实后台线程跑，**单次 `run_until_parked()` 不保证后台线程已经完成**。

- 使用 `tests.rs` 的 `wait_for(vtest, predicate)`：最多循环约 600 次（每次 `vtest.run_until_parked()` + 检查条件 + 失败 `sleep(10ms)`，上限约 6 秒），条件满足时补一次 `draw` 刷新 `debug_bounds` 后返回 `true`。
- 等待条件要查业务状态字段，不要只固定 sleep 一次：
  - 等扫描：轮询 `!this.scan_in_flight`（`setup()` 辅助函数已内置启动扫描等待与断言）；
  - 等写入前检查：`!this.prepare_in_flight` **且** `window.has_active_dialog(cx)`（避免检查失败弹了 toast 却把上一轮弹窗状态误判通过）；
  - 等写 XML 完成：`!this.write_in_flight`（再断言生成的文件内容与落库 `Game.SelectedPath`）。
- 验证“防重复执行”：在任务刚启动（标志刚置 `true`、后台尚未返回）的同一轮 `app.update` 中立刻重复调用，断言标志未重入、重复 `confirm_write` 返回 `false`。

## 6. 全局语言锁与临时 DB 隔离

- `i18n` 语言是进程全局状态，所有读界面文案或调 `apply_preference` 的 `#[gpui::test]` 第一行都先取：

  ```rust
  let _lang_guard = i18n::TEST_LANG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
  i18n::apply_preference("zh-Hans");
  ```

  持锁 guard 命名带下划线绑定到局部变量，确保活到测试末尾（别写 `let _ = ...` 立刻 drop）。
- `setup(cx, tag)` 会为每个测试在系统临时目录建独立目录与 `settings.db`，预置自定义路径 `MyCustom`（并选中它）、预设 `Game.SelectedPath` 和自定义输入法 `SavedCustomIme`，返回 `(Entity<WowsApp>, &mut VisualTestContext, temp_dir)`；测试结束 `fs::remove_dir_all(&temp_dir)` 清理。测试名 tag 用不同字符串减少同名残留冲突。
- 纯后端/持久化测试（无 `Window` 需要）用 `#[test]` + 临时目录即可，不要在测试里写真实用户 `%APPDATA%` 目录。
- 模拟写库失败两种可靠手段（测试中互不干扰）：
  - `DROP TABLE settings` 或 `DROP TABLE custom_game_paths`（会连带丢该测试表行，用于 select/delete 失败回滚测试）；
  - 对表建 `BEFORE INSERT/UPDATE/DELETE` 触发器 `SELECT RAISE(ABORT, 'simulated failure')`（保留原行，适合验证失败时原数据不变，测完 `DROP TRIGGER` 还能验证恢复正常写库）。

## 7. 覆盖清单（当前测试已覆盖）

- 业务纯函数：XML 分组/Tag/转义/非法字符/无 BOM/所有数字目录写入；扫描分类推断、语言 ID 过滤、噪音过滤、大小写去重与置信度、`catch_unwind`；错误码格式与 serde。
- 持久化与迁移：表初始化幂等、时间戳缺省重建、自定义项读写、旧 `settings.db` / `config.json` 迁移与改名、迁移只一次、保留新版新增行、增量事务失败回滚、外部连接新增行不被误删、锁/DB 失败内存不变。
- 本地化：三语加载与键数、三语键集与占位符一致、`gpui/locales` 与根文件逐字节一致、占位符替换、`auto` 首选语言列表前缀优先级与 MULTI_SZ 解析、即时切换与回写。
- 单实例：进程内同名互斥量首次获取成功、二次返回 `AlreadyRunning`（不误 Release 互斥锁）、guard Drop 后可重获。
- UI 无头交互（含真实鼠标/键盘事件）：三步向导推进与写入覆盖/新增确认、侧边栏 GPU Kit 组件点击与方向键/Home/End/Enter/Space 导航、切页保留勾选与步骤、整行勾选与单复选框防二次切换、删除路径按钮不冒泡、确认框遮罩点击不关闭/Esc/Enter 行为、添加输入法空名与重名保持弹窗、重扫保留勾选分类并同步 `SelectState`、语言切换三语即时生效、启动待扫描自动推进。
