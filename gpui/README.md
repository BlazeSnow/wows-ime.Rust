# wows-ime GPUI 原生版

用 [GPUI Kit](https://gpui-kit.com/)（基于 Zed GPUI 的原生 Rust 桌面 UI）复刻 `wows-ime`，**不依赖 Tauri / WebView2**，启动后是一个纯原生 Win32 窗口。

## 与 Tauri 版的关系

- 业务层模块（`gameconfig`、`scanner`、`storage`、`models`、`language`、`error`、`state`）直接从 `src-tauri/src` 移植，连同单元测试一起保留，生成的 `ime_config.xml` 与 WinUI 3 / Tauri 版完全一致（UTF-8 无 BOM、分组顺序简→日→繁）。
- **共用同一个数据库**：数据目录沿用 Tauri 版的 `%APPDATA%\com.blazesnow.wowsime\settings.db`，所以从 Tauri 版切换到 GPUI 版会自动沿用已选路径、自定义游戏路径、自定义输入法和语言偏好；旧 WinUI 3 版数据迁移逻辑同样保留。自定义路径与自定义输入法的增删/分类修改改为按主键增量写库（多步写入走单事务），先落库成功再更新内存，不再全量快照覆盖其它行。两版还共用同一个单实例命名互斥量（`com.blazesnow.wowsime-sim`），防止双开或两版同时运行互写数据库。
- 界面结构对齐原版本：左侧「主页 / 设置」导航（切页保留向导状态），主页三步向导、toast 通知、覆盖/新增确认弹窗、自定义路径与自定义输入法增删、设置页语言切换（立即生效）与官网/仓库/版本卡片。
- 多语言复用 `src/locales/*.json`（复制到本目录 `locales/`，根目录文案变动时需同步复制过来；单测校验 101 键完整且两份文件内容一致），用 Rust 端查找器支持扁平键与 `{0}` 占位符；同时调用 `gpui-kit` 的 `set_locale` 让组件内置文案跟随语言。
- 窗口图标通过 `build.rs` + `winresource` 嵌入 exe；PerMonitorV2 DPI 感知与应用清单由 GPUI 平台层自带（不要再重复嵌清单，否则链接报 CVT1100 资源重复）。

## 构建与运行

前置条件（Windows）：

- Rust `1.100+`（msvc 工具链）与 Visual Studio 2022 C++ 构建工具
- CMake：若本机没有独立安装，可使用 Visual Studio 自带的那份加入 `PATH`：

```powershell
$vsDir = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -property installationPath
$env:Path = "$vsDir\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;$env:Path"
```

## 打包 MSIX bundle

GPUI Kit 只产出原生 exe，MSIX 打包由本目录的 `make-msix.ps1` 完成：自动调用 cargo 编译、定位 Windows SDK 的 `makepri` / `makeappx`（扫描所有盘符，不假定盘符），复用根目录 `msix/AppxManifest.template.xml` 与 `msix/assets/` 图标生成 `resources.pri`，最后逐架构 `pack` 并 `bundle`（显式 `/bv` 保证 bundle 版本与包内一致）。

在 `gpui/` 目录（或在根目录用 `powershell -ExecutionPolicy Bypass -File gpui/make-msix.ps1`）执行：

```powershell
.\make-msix.ps1                                  # 编译并打包 x64 → msix/out/wows-ime-gpui_<version>_x64.msixbundle
.\make-msix.ps1 -TargetArch x64,arm64 -RustTarget x86_64-pc-windows-msvc,aarch64-pc-windows-msvc
.\make-msix.ps1 -Version 2026.12.22.0 -SkipBuild # 用已有编译产物直接打包
```

- 版本默认取 `gpui/Cargo.toml` 的 `version` 并补足四段式（如 `2026.12.22` → `2026.12.22.0`）。
- 脚本在 `cmake` 不在 `PATH` 时会通过 `vswhere` 自动加入 Visual Studio 自带 CMake 目录（编译 bundled SQLite 需要）。
- arm64 编译本机需要已安装 ARM64 C++ 交叉工具链与 `aarch64-pc-windows-msvc` Rust target。
- 打包后文件在 `gpui/msix/out/`，不会触碰 Tauri 版的 `msix/out/`。
- 注意包身份与商店版一致（`BlazeSnow.WOWS-IME`）。MSIX 安装包内 Windows 会把 `%APPDATA%` 重定向到包私有 `LocalCache` 目录，因此 **MSIX 包之间共享数据库**（与商店版共享），而直接运行的未打包 exe 写真实 `%APPDATA%\com.blazesnow.wowsime`。未签名包本地直接双击安装会被系统拒绝，本地体验用 `cargo build --release` 的原生 exe，商店发布走签名流程。

## 绿色单文件分发（小范围测试）

不需要商店身份、不经过 MSIX 时，编译出的单个原生 exe 即可直接分发（自包含、无需 WebView2 Runtime 与外部 DLL），改名叫 `wows-ime.exe` 或直接发送均可：

```powershell
cargo build --release
New-Item -ItemType Directory -Force -Path "out" | Out-Null
Copy-Item "target\release\wows-ime-gpui.exe" "out\wows-ime.exe"
```

便携 exe 直接使用真实 `%APPDATA%\com.blazesnow.wowsime\settings.db`，首次运行会自动尝试迁移旧 WinUI 3 MSIX 版的 LocalState 数据。若需邮件/IM 压缩传输，用系统右键「压缩为 ZIP 文件」手动打包即可（24 MB 可压到约 9.4 MB）。

## 编译运行（原生 exe）

```powershell
cargo run --release        # 编译并启动（首次编译 gpui 约需几分钟）
cargo test                 # debug 下 93 个测试：后端业务、单实例互斥、本地化键集/占位符一致性、增量持久化、后台异步写入校验及 GPUI 无头 UI 测试（含 simulate_click / simulate_input / Enter / Esc）
cargo test --release       # release 下 89 项通过、4 个依赖 debug_bounds 的点击测试因 release 不记录边界而自动 ignore（具体数量以实际 cargo test 输出为准）
```

测试小提示：在使用 `#[gpui::test]` 的模块里不要 `use super::*` / `use gpui_kit::*`——它们会把宏名 `test` 带进作用域，让宏内部生成的裸 `#[test]` 解析成宏自身造成无限自递归（本仓库已在 `app.rs` 测试模块里避坑并注释说明）。

## 目录说明

- `Cargo.toml`：独立包（`wows-ime-gpui`）与独立 `[workspace]`，不参与 `src-tauri` 构建；`panic = "unwind"` 与 Tauri 版一样必须保留。
- `src/main.rs` / `src/single_instance.rs`：先获取共享命名互斥量（已有实例则尝试激活已有窗口或提示后退出），再初始化数据库/语言/主题并打开窗口（默认 1000×720，最小 860×600）。
- `src/app.rs`：`WowsApp` 数据结构、构造、通用小工具与主框架渲染；细分逻辑在 `src/app/` 下：`game_path.rs`（第 1 步）、`input_method.rs`（第 2 步与扫描）、`steps.rs`（步骤条与第 3 步写入）、`dialogs.rs`（弹窗）、`settings.rs`（设置页与语言切换）、`tests.rs`（无头 UI 测试）。
- `src/i18n.rs`：三语 JSON 查找、`auto` 系统语言探测、扫描警告格式化。
- `src/service.rs`：数据目录、库初始化与迁移、语言偏好读写、配置写入校验顺序。
