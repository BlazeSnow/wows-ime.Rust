# GPUI 版开发索引（DEVELOPMENT）

本文件是 **GPUI 原生版**（`gpui/` 目录）的开发入口，详细规范与实现决策见 [references/](references/README.md)。

- 仓库根目录 `AGENTS.md` 仍是全仓库最高约束（UTF-8 编码、终端 GBK/UTF-8 注意、文案零硬编码、游戏 XML 兼容等），禁止无授权修改。
- 根目录 [../DEVELOPMENT.md](../DEVELOPMENT.md) 与 [../references/](../references/) 以 **Tauri 2 + React** 版为主；凡涉及 GPUI 的架构、UI、版本、打包与发布规则，**以本目录文档为准**。
- 约定：完成一项功能后同步更新本目录相关文档；代码变更与文档保持一致。所有文档不出现本机绝对路径（游戏路径写 `<游戏根目录>`）。

## 1. 项目定位与边界

- `gpui/` 是用 `gpui-kit`（基于 Zed GPUI 的原生 Rust UI，不依赖 Tauri / WebView2）重写的桌面版本，仅支持 Windows。
- 它是**独立 Cargo 包 + 独立 `[workspace]`**（包名 `wows-ime-gpui`），不参与 `src-tauri` 构建。
- **业务模块是从 `src-tauri/src` 移植的物理副本**（`gameconfig.rs`、`scanner.rs`、`storage.rs` 的基础部分、`models.rs`、`language.rs`），不是通过 `#[path]` 直接引用。修改 `src-tauri` 的公共业务规则时必须手动双向同步。
  - 例外：GPUI 在 `storage.rs` 额外增加了按项增量写库与事务辅助函数，UI 写库失败语义比 Tauri 版更严格（见 [references/storage.md](references/storage.md)）。
- **与 Tauri 版的关系**：
  - 数据库路径相同（`%APPDATA%\com.blazesnow.wowsime\settings.db`），语言偏好、选中路径与自定义项沿用；
  - 两版共享同一个 Windows 命名互斥量 `com.blazesnow.wowsime-sim`（单实例互斥，不允许并行运行互写同一库）；
  - 版本号**相互独立**：GPUI 版本只改 `gpui/Cargo.toml`，根 `package.json` 属于 Tauri 版，根 `version.ps1` / `tag.ps1` 不处理 GPUI。

## 2. 技术栈

| 层 | 选型 | 说明 |
| --- | --- | --- |
| UI 框架 | `gpui-kit = "1.2.0"`（含 `gpui 0.3.0` / `gpui-component`） | 原生 Win32 窗口，`TitleBar` 自定义标题栏，`Sidebar` 侧边栏 |
| 异步与后台 | GPUI `cx.spawn` + `background_executor` | TSF 扫描、文件检查、XML 写入、打开目录均放后台执行 |
| 数据库 | `rusqlite = "0.44"`（`bundled`） | SQLite，随 exe 静态编译；用 MSVC `cl.exe`，不需要 CMake |
| Windows API | `windows = "0.101"` | TSF COM、语言列表、命名互斥量、窗口激活 |
| 系统交互 | `rfd = "0.18"`、`open = "5"`（`shellexecute-on-windows`） | 目录选择/弹窗、Shell 打开路径或网址 |
| 窗口图标与清单 | `winresource` + GPUI 平台层自带清单 | `build.rs` 只嵌图标；不要重复嵌 manifest（避免 CVT1100） |
| 本地化 | 自带 `src/i18n.rs`（JSON 查找）+ `gpui-kit` `set_locale` | 三语 `zh-Hans` / `zh-Hant` / `ja`，扁平键与 `{0}` 占位符 |

编译配置要点（`Cargo.toml`）：release 开启 `lto = true`、`codegen-units = 1`、`panic = "unwind"`（必须保留 `unwind` 以便 TSF `catch_unwind` 生效）、`strip = true`；`[profile.dev.package]` 对 GPUI 相关依赖开 `opt-level = 3`。release 链接为 Windows GUI 子系统（无黑色控制台），debug 保留控制台。

## 3. 常用命令

以下命令在 `gpui/` 目录内执行（根目录调用脚本时写 `gpui/...` 路径）：

```powershell
cargo run --release                 # 编译并启动原生窗口
cargo build --release               # 产出 target/release/wows-ime-gpui.exe
cargo check                         # 快速检查非测试构建告警（改 UI 后建议跑）
cargo test                          # debug 测试：98 项全部执行
cargo test --release                # release 测试：94 项执行，4 项 debug_bounds 测试自动 ignore

# 本地打包 MSIX bundle（输出到 gpui/msix/out/）
.\make-msix.ps1
.\make-msix.ps1 -TargetArch x64,arm64 -RustTarget x86_64-pc-windows-msvc,aarch64-pc-windows-msvc
.\make-msix.ps1 -Version 2027.1.1.0 -SkipBuild

# 独立打测试发布 tag（读取 gpui/Cargo.toml，生成 gpui-v* tag 并推送触发 GitHub prerelease）
powershell -ExecutionPolicy Bypass -File gpui/tag.ps1

# 本地化一致性（在仓库根目录执行，同时校验 gpui/locales 与根 src/locales 逐字节一致）
node tools/check-locales.mjs
```

前置环境：Windows、Rust `1.100+`（`x86_64-pc-windows-msvc`）、Visual Studio 2022 MSVC C++ 生成工具（`cl.exe`）。交叉编译 arm64 另需安装 `aarch64-pc-windows-msvc` Rust target 与 ARM64 C++ 交叉工具链。

## 4. 硬性约束（速查）

1. **XML 兼容**：`<游戏根目录>\bin\<所有纯数字目录>\res_mods\ime_config.xml`，UTF-8 无 BOM，分组顺序简→日→繁，Tag 固定；绝不硬编码版本目录号 → [references/game-config.md](references/game-config.md)。
2. **持久化可靠**：自定义列表与选中路径按主键增量事务写入，**先落库成功再改内存与弹成功提示**；失败只弹 `Status/SaveFailed` 并保持内存与 DB 一致 → [references/storage.md](references/storage.md)。
3. **主线程不阻塞**：TSF 扫描、目录文件检查、XML 写入、打开目录走后台 executor；回主线程用 `WeakEntity` + `window_handle().update` 安全落地。
4. **本地化零硬编码**：用户可见文本全部走 `i18n` 与三语 JSON（当前 105 键）；`gpui/locales` 必须与根 `src/locales` 逐字节一致 → [references/i18n.md](references/i18n.md)。
5. **UI 交互约定**：尽量使用 `gpui-kit` 原生组件——侧边栏 `Sidebar`、卡片 `GroupBox`、列表行 `ListItem`、步骤条 `Stepper`、汇总表 `Table`、弹窗 `Dialog`/`AlertDialog`（含 `Form`/`Field`/`DialogFooter`）、`Button`（loading 态）/`Link`/`Label`/`Tag`/`Spinner` 与原生滚动条 `overflow_y_scrollbar()`，不自绘样式覆盖；确认框接 `on_ok`/`on_cancel`；内部嵌套控件必须处理点击冒泡 → [references/ui.md](references/ui.md)。
6. **版本与发布独立**：GPUI 版本只改 `gpui/Cargo.toml` 并同步 `Cargo.lock`；`gpui/tag.ps1` 推 `gpui-v*` tag → CI 发 GitHub prerelease → 开发者手动上传商店测试 flight。正式分发渠道只有微软商店 MSIX → [references/release.md](references/release.md)。

## 5. 文档索引

| 文档 | 内容 |
| --- | --- |
| [references/README.md](references/README.md) | GPUI 参考文档总索引与和根文档的关系 |
| [references/architecture.md](references/architecture.md) | 模块划分、启动流程、异步回主线程模式、状态与生命周期 |
| [references/features.md](references/features.md) | 功能范围、三步向导与设置页流程、明确不做的事 |
| [references/ui.md](references/ui.md) | 标题栏、GPU Kit Sidebar、步骤交互、弹窗 `on_ok`、冒泡规则、无障碍与文本截断 |
| [references/game-config.md](references/game-config.md) | `ime_config.xml` 路径解析、结构、Tag、编码与后台写入校验 |
| [references/scanning.md](references/scanning.md) | TSF/COM 扫描、语言 ID、分类推断、警告码、扫描结果合并策略 |
| [references/storage.md](references/storage.md) | SQLite 表结构、数据目录、单实例互斥、增量事务写入、旧版数据迁移 |
| [references/i18n.md](references/i18n.md) | 语言模式、`auto` 首选语言列表探测、键与占位符规范、防漂移机制 |
| [references/release.md](references/release.md) | 独立版本号、MSIX 打包脚本、最低系统版本、tag 与 GitHub prerelease CI、手动上传商店测试 flight |
| [references/testing.md](references/testing.md) | 测试基线、宏作用域避坑、`test_support` 组件查询、后台任务等待与语言锁 |

## 6. 交付前检查

仅改 `gpui/` 时至少全部通过：

1. `gpui/` 下 `cargo test`（98 项）与 `cargo test --release`（94 过 + 4 ignore）；
2. `gpui/` 下 `cargo check`（非测试构建零警告）；
3. 根目录 `node tools/check-locales.mjs`（改了 locale 时必跑，没改也建议跑）。

若同时改了根 `src/locales`、`tools/check-locales.mjs` 或根 Tauri 代码，还需按根 `AGENTS.md` 跑 Tauri 侧 `cargo test`、`pnpm test`、`pnpm build`。
