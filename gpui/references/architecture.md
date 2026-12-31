# GPUI 架构与实现决策

## 1. 目录与模块

```text
gpui/
├── Cargo.toml               # 独立包 wows-ime-gpui，独立 [workspace]
├── build.rs                 # winresource 只嵌 exe 图标（不重复嵌 manifest）
├── make-msix.ps1            # 本地编译 + MSIX bundle 打包脚本
├── tag.ps1                  # GPUI 独立测试 tag（gpui-v*）脚本
├── locales/                 # 从根 src/locales 原样复制的三份 JSON（由测试与脚本双重校验）
└── src/
    ├── main.rs              # 入口：单实例互斥、初始化 DB/语言、标题栏窗口配置、启动失败弹窗、AppAssets
    ├── app.rs               # WowsApp 状态与构造、主框架 Render（TitleBar + Sidebar + 页面区）、通用工具
    ├── app/
    │   ├── game_path.rs      # 第 1 步：预设/自定义路径、打开目录、目录选择器与路径持久化
    │   ├── input_method.rs   # 第 2 步：扫描调度、合并、分类下拉、自定义输入法增删与持久化
    │   ├── steps.rs          # 步骤条、go_next、后台写入前检查、写入确认框与后台写配置
    │   ├── dialogs.rs        # 添加输入法、删除路径、删除输入法弹窗
    │   ├── settings.rs       # 设置页：语言切换、官网/仓库/版本卡片、语言偏好写库失败提示
    │   └── tests.rs          # 全部 #[gpui::test] 无头 UI 测试与部分服务单测
    ├── service.rs           # 应用服务层：数据目录、开库迁移顺序、语言/选中路径读写、写配置校验
    ├── gameconfig.rs        # 目标文件解析、XML 字符串生成、写盘（与 Tauri 业务一致）
    ├── scanner.rs           # TSF/COM 扫描实现（仅 Windows）
    ├── storage.rs           # SQLite 建表/修表、旧版迁移、增量与全量函数
    ├── single_instance.rs   # 命名互斥量 RAII 守卫与已有窗口激活
    ├── i18n.rs              # 三语 JSON 加载、auto 语言探测、占位符格式化、gpui-kit locale 同步
    ├── models.rs / language.rs / error.rs / state.rs
    └── gameconfig/tests.rs、scanner/tests.rs、storage/tests.rs
```

### 业务副本同步原则

`gameconfig`、`scanner`、`models`、`language` 与 `src-tauri/src` 对应文件保持逐行逻辑一致（仅换行符 LF 差异）；`storage.rs` 基础表结构与迁移函数一致，但增加了 GPUI 专用的增量写库函数。改 `src-tauri` 这部分业务时必须同步到 `gpui/src`，GPUI 测试里的业务断言是最低防线。

## 2. 启动顺序（`src/main.rs`）

顺序刻意固定，不要打乱：

1. **获取单实例互斥量** `com.blazesnow.wowsime-sim`（早于开库与建表迁移，避免两个进程同时迁移/写库）：
   - `First(guard)`：把 guard 存入 `main` 局部变量 `_instance_guard`，一直活到 `.run(...)` 返回。
   - `AlreadyRunning`：`i18n::apply_preference("auto")` → 用 `all_translations("AppDisplayName")` 三语标题调用 `activate_existing_window`（只激活其它 PID 的可见窗口，`SW_RESTORE` + `SetForegroundWindow`）→ 找不到可激活窗口时弹 `rfd` 信息框（`Status/InstanceAlreadyRunning`）→ **退出码 0** 退出。
   - 互斥量创建 API 本身失败：记 stderr 降级继续启动（不阻断用户）。
2. `service::open_app_state()` 初始化数据库与迁移：
   - 失败：先 `i18n::apply_preference("auto")`，弹原生错误框（标题 `Dialog/StartupError/Title`，正文 `Status/DbInitFailed` 带错误文本），退出码 `1`。
   - release 是 `windows_subsystem = "windows"` 无控制台，所有启动致命错误必须弹窗，不能只写 stderr。
3. 读取库中语言偏好 `service::get_language_preference` 并 `i18n::apply_preference(&pref)`，取初始原生窗口标题 `AppDisplayName`。
4. `gpui_kit::application().with_assets(AppAssets).run(...)`：
   - `AppAssets`：`app-icon.png` 返回内嵌的 `128x128.png` 字节，其它图标路径委托给 `assets::AllAssets`（必须内嵌完整 Lucide 图标包，默认 `Assets` 子集不全）。
   - `gpui_kit::init(cx)` 后用 `Theme::sync_system_appearance(None, cx)` 同步系统深浅色。
   - 用 `TitleBar::window_options()` 配置窗口（默认居中 `1000×720`，最小 `860×600`），标题设为本地化的 `AppDisplayName`。
   - `open_window` 返回的 Task 用 `cx.spawn` 等待；若返回 `Err`，弹 `Status/WindowOpenFailed` 原生弹窗后 `cx.quit()`（防止无窗口后台残留或静默消失）。

## 3. `WowsApp` 状态模型

`WowsApp` 是窗口的根视图实体（外层包在 `gpui_kit::base::Root` 里）：

- 页面与导航：`page: Page`（`Home` / `Settings`），由 `switch_page` 幂等修改（同页不 `notify`）。
- 向导状态：`step: usize`（1..3）、`game_paths: Vec<GamePathOption>`、`selected_game_path: String`、`input_methods: Vec<ImeItem>`。
- 扫描与推进：`scan_in_flight: bool`、`advance_after_scan: bool`、`scan_outcome: Option<(usize, String)>`、`scan_notified: bool`。
- 写入并发保护：`prepare_in_flight: bool`、`write_in_flight: bool`。
- 组件实体：`language_select: Entity<SelectState<Vec<String>>>`、`category_selects: HashMap<String, Entity<SelectState<Vec<String>>>>`（以 `display_name` 为键，靠合并阶段保证名称唯一）、`language_pref: String`。
- 订阅保活：语言 `SelectEvent` 订阅与 `window.observe_window_appearance` 外观订阅放进 `_subscriptions: Vec<Subscription>`，离开 `new` 时若丢弃订阅会失效。

`WowsApp::new` 末尾顺序：

1. 构建 `language_select` 及 `SelectEvent::Confirm` 订阅（把本地化语言标签映射回模式值）；
2. `initial_game_paths` 从 DB 载入自定义路径与选中路径；
3. 注册外观变化监听；
4. `merge_saved_custom_ims()` + `ensure_category_selects(...)`：**先把库中自定义输入法同步放进列表**（不依赖扫描返回时间）；
5. `start_scan(true, ...)` 启动后台初始扫描。

## 4. 异步与线程模型

### 统一后台任务模式

凡是可能耗时或阻塞 Win32/COM 的操作，统一使用以下结构（参照 `start_scan`）：

1. 在主线程捕获 `WeakEntity<WowsApp>`（`cx.weak_entity()`）与窗口句柄 `handle = window.window_handle()`（`AnyWindowHandle`），以及需要的输入快照（路径字符串、definitions 等）。
2. 先置进行中标志并 `cx.notify()`。
3. `cx.spawn(async move |_this, cx| { ... }).detach()`：
   - `cx.background_executor().spawn(async move { ... }).await` 在后台线程执行同步阻塞代码；
   - 完成后 `let _ = handle.update(cx, move |_, window, app_cx| { ... })` 回到窗口与主线程上下文；
   - 内部 `let _ = weak_this.update(app_cx, |this, view_cx| { ... })` 更新状态、弹 toast/确认框并 `view_cx.notify()`。
   - 用 `let _ =` 忽略 `Result`：用户关闭窗口或实体释放后任务完成是正常情况，不得 panic。

使用该模式的任务：

- TSF 输入法扫描（内部再包 `std::panic::catch_unwind(scanner::scan)`，panic 转为 `Tsf/GenericException`，依赖 release `panic = "unwind"`）；
- 打开游戏目录（`open::that_detached`，含目录 metadata 检查也在后台）；
- 写入前检查（`has_game_executable` / `resolve_target_config_files` / `count_existing_files`）；
- 写配置（`service::write_config_files`）。

### 为什么不能直接 `#[path]` 或跨线程改 UI

- GPUI 实体和 `Window` 只能在主线程访问；后台任务只能通过上面 `handle.update` 回到主线程再改 `WowsApp`。
- 弹窗闭包（`window.open_dialog` 的 builder 与按钮回调）接收的是 `&mut App` 而不是 `&mut Context<Self>`，更新 `WowsApp` 时用 `WeakEntity::update(cx, |this, cx| ...)`（返回 `Result`，校验失败 `unwrap_or(false)`）或预先 `cx.entity().clone()` 用 `Entity::update`。

## 5. 打开网址与外部路径

- `open` 依赖启用了 `shellexecute-on-windows`：Windows 下 `open::that_detached` 走 `ShellExecuteExW`，不走 PowerShell，也不等子进程退出。未开此 feature 时 `open::that` 默认先尝试 PowerShell 并同步等退出，会造成 UI 卡顿 0.3–2 秒。
- 网址在 `settings.rs` 直接调用 `open::that_detached`（URL 的 metadata 检查立即失败，不阻塞），失败弹对应失败 toast。

## 6. 图标、清单与链接子系统

- `build.rs` 通过 `winresource` 嵌入图标，保持 `manifest = None`（默认）：PerMonitorV2 DPI 感知与清单由 GPUI 平台层自己嵌入，重复嵌 manifest 会触发链接错误 `CVT1100`。
- MSVC 链接器“正在创建库…”stdout 消息由 `#![allow(linker_messages)]` 静音。
