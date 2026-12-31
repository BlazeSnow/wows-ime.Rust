# wows-ime GPUI 原生版

用 [GPUI Kit](https://gpui-kit.com/)（基于 Zed GPUI 的原生 Rust 桌面 UI）复刻 `wows-ime`，**不依赖 Tauri / WebView2**，启动后是一个纯原生 Win32 窗口。

开发文档：GPUI 专属开发索引与命令见 [DEVELOPMENT.md](DEVELOPMENT.md)，架构、存储、UI、i18n、测试与发布规范见 [references/](references/README.md)。

## 与 Tauri 版的关系

- 业务层模块（`gameconfig`、`scanner`、`storage`、`models`、`language`、`error`、`state`）直接从 `src-tauri/src` 移植，连同单元测试一起保留，生成的 `ime_config.xml` 与 WinUI 3 / Tauri 版完全一致（UTF-8 无 BOM、分组顺序简→日→繁）。
- **共用同一个数据库**：数据目录沿用 Tauri 版的 `%APPDATA%\com.blazesnow.wowsime\settings.db`，所以从 Tauri 版切换到 GPUI 版会自动沿用已选路径、自定义游戏路径、自定义输入法和语言偏好；旧 WinUI 3 版数据迁移逻辑同样保留。自定义路径与自定义输入法的增删/分类修改改为按主键增量写库（多步写入走单事务），先落库成功再更新内存，不再全量快照覆盖其它行。两版还共用同一个单实例命名互斥量（`com.blazesnow.wowsime-sim`），防止双开或两版同时运行互写数据库。
- 界面结构对齐原版本：左侧使用 `gpui-kit` 原生 `Sidebar` + `SidebarMenu` + `SidebarMenuItem` 组件（主页 / 设置，内置选中/悬停样式与方向键/Home/End + Enter/Space 键盘导航，切页保留向导状态）；步骤进度用 `Stepper`、第 3 步汇总用轻量 `Table` 家族、确认弹窗用原生 `AlertDialog` + `DialogFooter`、添加输入法表单用 `Form`/`Field`、分隔线用 `Separator`（按钮、输入、下拉、勾选、Tag、Toast 等控件同样均为 `gpui-kit` 组件）；保留第 1 步路径复合行、第 2 步交互勾选行外壳与卡片外壳为布局容器。
- 多语言复用 `src/locales/*.json`（复制到本目录 `locales/`，根目录文案变动时需同步复制过来；Rust 单测与 `tools/check-locales.mjs` 双重校验 105 键完整且与根目录文件逐字节一致），用 Rust 端查找器支持扁平键与 `{0}` 占位符；同时调用 `gpui-kit` 的 `set_locale` 让组件内置文案跟随语言。
- 窗口图标通过 `build.rs` + `winresource` 嵌入 exe；PerMonitorV2 DPI 感知与应用清单由 GPUI 平台层自带（不要再重复嵌清单，否则链接报 CVT1100 资源重复）。

## 构建与运行

前置条件（Windows）：

- Rust `1.100+`（msvc 工具链）与 Visual Studio 2022 MSVC C++ 生成工具（`cl.exe` 可用即可；bundled SQLite 经 `libsqlite3-sys` 的 `cc` crate 直接调用 MSVC 编译，不需要 CMake）

## 打包 MSIX bundle

GPUI Kit 只产出原生 exe，MSIX 打包由本目录的 `make-msix.ps1` 完成：自动调用 cargo 编译、定位 Windows SDK 的 `makepri` / `makeappx`（扫描所有盘符，不假定盘符），复用根目录 `msix/AppxManifest.template.xml` 与 `msix/assets/` 图标生成 `resources.pri`，最后逐架构 `pack` 并 `bundle`（显式 `/bv` 保证 bundle 版本与包内一致）。

在 `gpui/` 目录（或在根目录用 `powershell -ExecutionPolicy Bypass -File gpui/make-msix.ps1`）执行：

```powershell
.\make-msix.ps1                                  # 编译并打包 x64 → msix/out/wows-ime-gpui_<version>_x64.msixbundle
.\make-msix.ps1 -TargetArch x64,arm64 -RustTarget x86_64-pc-windows-msvc,aarch64-pc-windows-msvc
.\make-msix.ps1 -Version 2026.12.22.0 -SkipBuild # 用已有编译产物直接打包
```

- 版本只取 `gpui/Cargo.toml` 的 `version` 并补足四段式（如 `2027.1.1` → `2027.1.1.0`），与根 `package.json` 解耦（根 `package.json`、根 `version.ps1`/`tag.ps1` 属于 Tauri 版，不要用来发 GPUI）。当前 `2027.1.1` 是刻意高于商店现有版本 `2026.12.22` 的接替预备版本。
- 脚本不改根模板，只在 stage 副本里把清单 `MinVersion` 从 `10.0.17763.0` 提到 `10.0.18362.0`（Windows 10 1903+，因 GPUI exe 静态导入系统 `icuuc.dll`），并做替换结果断言。
- arm64 编译本机需要已安装 ARM64 C++ 交叉工具链与 `aarch64-pc-windows-msvc` Rust target。`-TargetArch` 与显式非空 `-RustTarget` 会校验匹配（`x64`↔`x86_64-pc-windows-msvc`、`arm64`↔`aarch64-pc-windows-msvc`），段数超出或 triple 不匹配会立即报错；`arm64` 省略 `-RustTarget` 时自动用 `aarch64-pc-windows-msvc`。打包前还会读取 PE `Machine` 字段核验产物架构（`-SkipBuild` 用错旧 exe 也会拦截）。映射表用 UTF-8 无 BOM 写入，支持中文检出路径打包。
- 打包后文件在 `gpui/msix/out/`，不会触碰 Tauri 版的 `msix/out/`。
- 注意包身份与商店版一致（`BlazeSnow.WOWS-IME`）。数据目录固定取进程环境变量 `%APPDATA%\com.blazesnow.wowsime\settings.db`：在本机（Windows 11 fullTrust MSIX）实测包内 `APPDATA` 未重定向，商店 Tauri MSIX、GPUI MSIX 与未打包便携 exe 共用同一个真实 `settings.db`；不同 Windows 版本若对包进程重定向 `APPDATA` 则由系统行为决定。GPUI 与 Tauri 版共用同一个 Windows 命名互斥量 `com.blazesnow.wowsime-sim`，不能同时运行：重复启动 GPUI 会尝试聚焦已有窗口或弹提示后以退出码 0 退出，同机互斥已防止多开互写数据库。未签名包本地直接双击安装会被系统拒绝，本地体验用 `cargo build --release` 的原生 exe，商店发布走签名流程。

## 发布测试包到 GitHub Release 并手动上传商店测试 flight

CI **不直接上传微软商店**，只负责构建双架构 `.msixbundle` 并发布到 **GitHub prerelease**，由开发者下载后手动上传到 Partner Center 的包 flight（Package flight，测试通道）：

1. 修改 `gpui/Cargo.toml` 的 `version`（必须高于商店当前已发布版本，商店不会接受版本号回退或重复）；若版本变化，在 `gpui/` 运行一次 `cargo metadata --format-version 1 > $null` 同步 `Cargo.lock` 根包版本，并把 `Cargo.toml` 与 `Cargo.lock` 提交干净。
2. 在仓库根目录执行：

   ```powershell
   powershell -ExecutionPolicy Bypass -File gpui/tag.ps1
   # 或确认无交互直接推送：加 -Yes；只打本地 tag 不触发 CI：加 -NoPush
   ```

   `gpui/tag.ps1` 校验 `Cargo.lock` 版本一致、工作区干净、本地与远程 tag 不重复，然后创建并推送 `gpui-v<四段版本>`（如 `gpui-v2027.1.1.0`）。它与 Tauri 的 `v*` tag 互不干扰。
3. `.github/workflows/gpui-release.yml` 自动运行文案一致性检查与 `cargo test --release`，用 `gpui/make-msix.ps1` 交叉编译并打包 x64 + arm64 双架构 bundle（`Version` 与 tag 对齐），随后用 `ncipollo/release-action` 创建 **GitHub prerelease**（名称 `GPUI <版本>`），附上 `wows-ime-gpui_<版本>.msixbundle`。
4. 从 GitHub Release 下载该 `msixbundle`（包本身未签名，上传 Partner Center 后会由微软签名），在 Partner Center 对应应用 → **包 flight（Package flight）** 中选择目标测试 flight（或先新建 flight 并关联测试 group），在 flight 的提交里上传 bundle 并提交审核。测试时**不要**上传到正式生产提交。若商店生产包仍包含旧的单独 `.msix` 包，新建/更新 flight 提交时以本 bundle 替换旧包（Partner Center 会按架构合并/替换，上传后确认包列表只有这一个 bundle 覆盖 x64+arm64）。

## 便携单文件 exe（仅本地测试用）

正式分发渠道只有 MSIX 商店包；不经过 MSIX 编译出的单个 exe 仅作本地测试用，不作为正式分发产物。它无需 WebView2 Runtime、无需随包附带外部 DLL，但并非完全无依赖：二进制动态依赖系统 ICU `icuuc.dll`（要求 **Windows 10 1903 / build 18362 及以上**）和 VC++ 运行库 `VCRUNTIME140.dll`（以及常规系统 DLL），MSIX 打包脚本已同步把包清单 `MinVersion` 提到 `10.0.18362.0`：

```powershell
cargo build --release
New-Item -ItemType Directory -Force -Path "out" | Out-Null
Copy-Item "target\release\wows-ime-gpui.exe" "out\wows-ime.exe"
```

本地测试用便携 exe 读取进程环境变量下的 `%APPDATA%\com.blazesnow.wowsime\settings.db`（在本机 fullTrust 环境下与 MSIX 共用同一文件，见上文），首次运行会自动尝试迁移旧 WinUI 3 MSIX 版的 LocalState 数据；它同样受 `com.blazesnow.wowsime-sim` 单实例互斥约束，测试前需先退出已运行的 Tauri / GPUI 实例。若需压缩传输测试包，用系统右键「压缩为 ZIP 文件」压缩即可。

## 编译运行（原生 exe）

```powershell
cargo run --release        # 编译并启动（首次编译 gpui 约需几分钟）
cargo test                 # debug 下 98 个测试：后端业务、单实例互斥、首选语言列表匹配与多字符串解析、本地化一致性、增量持久化、后台异步写入及 GPUI 无头 UI 测试（含 GPU Kit Sidebar/Stepper 组件点击与键盘导航、simulate_click / Enter / Esc）
cargo test --release       # release 下 94 项通过、4 个依赖 debug_bounds 的鼠标测试因 release 不记录边界而自动 ignore（具体数量以实际 cargo test 输出为准）
```

测试小提示：在使用 `#[gpui::test]` 的模块里不要 `use super::*` / `use gpui_kit::*`——它们会把宏名 `test` 带进作用域，让宏内部生成的裸 `#[test]` 解析成宏自身造成无限自递归（本仓库已在 `src/app/tests.rs` 测试模块里避坑并注释说明）。

## 目录说明

- `Cargo.toml`：独立包（`wows-ime-gpui`）与独立 `[workspace]`，不参与 `src-tauri` 构建；`version` 由 GPUI 独立维护；`panic = "unwind"` 与 Tauri 版一样必须保留。
- `make-msix.ps1` / `tag.ps1`：本地 MSIX bundle 打包脚本 / 独立 `gpui-v*` 测试发布 tag 脚本（对应 `.github/workflows/gpui-release.yml`）。
- `src/main.rs` / `src/single_instance.rs`：先获取共享命名互斥量（已有实例则尝试激活已有窗口或提示后退出），再初始化数据库/语言/主题并打开窗口（默认 1000×720，最小 860×600）。
- `src/app.rs`：`WowsApp` 数据结构、构造、通用小工具与主框架渲染；细分逻辑在 `src/app/` 下：`game_path.rs`（第 1 步）、`input_method.rs`（第 2 步与扫描）、`steps.rs`（步骤条与第 3 步写入）、`dialogs.rs`（弹窗）、`settings.rs`（设置页与语言切换）、`tests.rs`（无头 UI 测试）。
- `src/i18n.rs`：三语 JSON 查找、`auto` 系统语言探测、扫描警告格式化。
- `src/service.rs`：数据目录、库初始化与迁移、语言偏好读写、配置写入校验顺序。
