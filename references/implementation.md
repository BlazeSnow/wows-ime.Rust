# 实现记录

按里程碑记录本仓库的实现决策与取舍。编辑历史以 git 提交信息为准，本文只保留「为什么这么做」。

## M0 · 仓库初始化

- Git 配置：`*.ps1` 用 CRLF、其余文本统一 LF；图片类资产走 Git LFS（`.gitattributes`）。
- 入口脚本：`run.ps1`（一键运行）、`version.ps1`（版本同步）、`tag.ps1`（打 tag 发布），均取自软件开发规范模板。
- 版本号只维护在 `package.json`，`version.ps1` 负责同步到 `tauri.conf.json` / `Cargo.toml` / `Cargo.lock`。

## M1 · 脚手架

- 技术栈：Tauri 2 + Rust + React + TypeScript + Vite + shadcn/ui（Tailwind CSS v4）+ SQLite（rusqlite，bundled）。
- 参考 `MessagesEncrypter.WinUI → MessagesEncrypter.Rust` 的迁移结构：前端 `src/`、后端 `src-tauri/`、`references/` 文档索引、`tools/check-locales.mjs` 本地化校验。
- 图标：用原 WinUI 3 项目的 `Square150x150Logo` 生成 Tauri 全套图标（`pnpm tauri icon`）；应用仅支持 Windows，移动端图标不入库。
- 窗口：默认隐藏，`setup` 中恢复几何并钳制到工作区后再显示，避免启动闪窗。

## M2 · 后端核心

### TSF 扫描

- 原版直接走 vtable 裸调 COM 接口；本版改用 `windows` crate 的 `Win32_UI_TextServices` 绑定（`ITfInputProcessorProfiles`），语义更安全且不必手写 vtable 索引。
- 已核对 `windows` crate 的 vtable 顺序与原版硬编码的索引一致（`GetLanguageList`=15、`EnumLanguageProfiles`=16、`GetLanguageProfileDescription`=12、`IsEnabledLanguageProfile`=18），行为与原版等价。
- 语言 ID、分类关键词、噪音项过滤、警告码全部沿用原版常量，警告码是前端文案契约。

### 配置文件生成

- 原版用 `XDocument` 生成，本版手写字符串序列化：结构、缩进、分组顺序、`Tag` 取值全部对齐原版。
- 明确 UTF-8 无 BOM（BOM 会让部分解析器读不到根元素）。
- 名称做 XML 转义，避免破坏文档结构。

### 持久化

- 原版用 `ApplicationData.Current.LocalSettings` + `Microsoft.Data.Sqlite` 两处存储；本版统一为单一 SQLite：新增 `settings` 键值表承接「简单状态」，列表表结构与原版一致。
- 旧 `config.json` 迁移按原版规则执行，仍用「改名为 `config.json.migrated`」作为已迁移标记，不额外写标记位。
- 所有持久化异常静默吞掉，与原版一致。

### 警告码与异常边界

- 原版的 COM 调用失败会以 `COMException` 抛出并被捕获，上报 `Tsf/ComException`。Rust 侧 COM 调用返回 `Result`，因此改为在枚举语言配置文件失败时上报 `COM_EXCEPTION_WARNING`（带 HRESULT），语义等价。
- 原版的兜底 `catch (Exception)` 对应本版的 `Tsf/GenericException`：扫描命令用 `catch_unwind` 捕获未预期的 panic，转成该警告码，保证「扫描异常不中断界面」。
- **因此 release profile 不能用 `panic = "abort"`**：abort 模式下 `catch_unwind` 失效，panic 会直接终止进程，该保证形同虚设。`Cargo.toml` 的 release profile 保留 `panic = "unwind"`，并由 `panic_is_catchable_in_this_profile` 用例（需用 `cargo test --release` 运行）守住这条约束。

### 语言模式

- 新增 `language.rs`，对应原 WinUI 3 版的 `Rules/LanguageRules.cs`：语言模式只有 `auto` / `zh-Hans` / `zh-Hant` / `ja` 四种取值。
- 写库前先归一化（`set_setting` 遇到 `Settings.Language` 走 `normalize_mode`），读取时校验（`get_language_preference` 遇到非法值回退 `auto`），与原版 `SaveLanguageMode` / `LoadLanguageMode` 的语义一致。
- 显示语言的推断留在前端（用 `navigator.languages`），后端只负责存取与校验。

### 应用名称

- **微软商店政策 10.1.1**：应用标题不得以所参照软件或服务的名称开头。因此「应用名」（商店列表名与原生窗口标题）由「战舰世界输入法配置工具」更名为「**WOWS输入法工具**」（繁体「WOWS輸入法工具」、日语「WOWS用IMEツール」）。
- **应用内标题栏展示的仍是描述性的旧名**（`App/Title`）——它说明这个应用做什么；10.1.1 约束的是应用名（商店列表名与窗口标题），不是界面正文。两处用不同的名字是有意为之：窗口标题给系统看（须合规），应用内标题给用户看（须说明功能）。
- 名称分工：

  | 位置 | 键 | 取值 | 用途 |
  | --- | --- | --- | --- |
  | `src/locales/*.json` | `App/Title` | 旧名 | 应用内标题栏 |
  | `src/locales/*.json` | `AppDisplayName` | 新名（分语种） | 原生窗口标题（运行时设置） |
  | `src-tauri/tauri.conf.json` | `window.title` | 新名 | 原生窗口标题初值（打包后可见） |
  | `msix/AppxManifest.template.xml` | `DisplayName` / `uap:VisualElements/@DisplayName` | `WOWS-IME` | 商店包显示名（开始菜单） |

- **商店包显示名固定为英文 `WOWS-IME`，不随语种变化**。MSIX 清单里的字符串要按语种区分，得靠 `ms-resource:` 引用加 resources.pri 生成；本项目不做这套机制，于是清单里只能硬编码。硬编码中文会让繁中与日语用户在开始菜单看到简体名，改成 ASCII 品牌名就没有这个问题。窗口标题仍按界面语言设置，不受影响。
- 界面内标题栏不设副标题：原生窗口标题已经显示应用名，再带一句「战舰世界输入法配置工具」属重复信息。原先承载副标题的 `AppDescription` 键已从本地化资源中移除；清单的 `uap:VisualElements/@Description` 同样无法按语种区分，固定写英文 `IME configuration tool for World of Warships`（应用同时支持中文与日文输入法，不只写「Chinese IME」）。
- `productName` 与包身份 `BlazeSnow.WOWS-IME` 保持不变：前者决定二进制文件名，后者是商店里已登记的身份，不能随意改。
- 原生窗口标题用 `getCurrentWindow().setTitle()` 在运行时跟随界面语言，需要在 `capabilities/default.json` 里放行 `core:window:allow-set-title`。

### 深色模式

- 原生标题栏的深浅由 `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)` 控制——
  WebView2 应用的标题栏按钮跟随「应用配色」而非系统配色，必须显式设置。
- 主题变更用 **系统通知**感知：Tauri 的 `WindowEvent::ThemeChanged` 由系统广播
  `WM_SETTINGCHANGE` 驱动，是推送式的，应用不轮询。应用侧只做一件事——收到事件后
  把新主题套用到标题栏与窗口底色。
- 启动时用 `window.theme()` 取当前值（由 tao 读系统设置），先设好再显示窗口，避免深色下白底闪烁。
- 页面内容无需干预：CSS 的 `prefers-color-scheme` 已经跟随系统。

### 依赖与索引镜像
- 本机直连 `index.crates.io:443` 会超时（`static.crates.io` 反而可达），因此 cargo 拉不到 crates.io 稀疏索引。已在 **cargo 全局配置**（`$CARGO_HOME/config.toml`）里配置 rsproxy 镜像做 source replacement：

  ```toml
  [source.crates-io]
  replace-with = 'rsproxy-sparse'
  [source.rsproxy-sparse]
  registry = "sparse+https://rsproxy.cn/index/"
  ```

  这属于**机器级网络配置**，不进仓库——CI 与其它机器不需要，且镜像同步有延迟。
- 注意 cargo 只读 `$CARGO_HOME/config.toml`。若本机 `CARGO_HOME` 与用户目录不一致（例如 scoop 装 Rust 时指向 `D:\...\rustup\.cargo`），写进 `C:\Users\<用户>\.cargo\` 是不生效的。
- 镜像配好后 `cargo update` / `cargo build` 均可正常联网执行；`cargo update` 会先拉一次索引，约十几秒。
- 排查手段：直接用 TCP 探活（`Test-NetConnection index.crates.io -Port 443`）比 cargo 的报错更能定位是网络不通还是 cargo 配置问题。

### windows 0.62 → 0.101 / rusqlite 0.40 → 0.44 升级适配

- `BSTR` 不再实现 `Display`：`GetLanguageProfileDescription` 的返回值改用 `String::try_from(&bstr)` 转换（UTF-16 可能非法，故为 TryFrom）。
- `window.hwnd()` 返回的是 tauri 依赖的旧版 windows crate 的 `HWND`，与本项目直接依赖的新版 `HWND` 是不同类型；两者同为 `*mut c_void` 的透明包装，取裸指针重新构造（`HWND(hwnd.0)`）即可。
- rusqlite 的破坏性变更集中在 VTab API，本项目未使用，无需改动。
- 升级后须跑一次 `cargo test --release panic_is_catchable`，确认 release 下 `catch_unwind` 兜底仍有效。

## M3 · 前端

- 三步向导用组件内 `step` 状态驱动，不用路由，与原版 `NavigationView` + 页面切换的行为对齐。
- 文案资源由原版三份 `Resources.resw` 转换生成（94 键 × 3 语种），键名与文案完全沿用，避免人工转录误差。
- i18next 的 `keySeparator` / `nsSeparator` 关闭（键名含 `.` 与 `/`），插值分隔符改为单花括号以匹配原版 `{0}` 风格。
- 语言切换改为立即生效（原版需重启应用），因为 i18next 支持运行时切换。
- 状态反馈统一用 `sonner` 的 toast。

## M6 · 打包与发布

- 商店包身份沿用原 WinUI 3 版本的 `BlazeSnow.WOWS-IME`，商店列表得以延续；打包脚本与清单模板参照 `MessagesEncrypter` 的成熟方案移植。
- 商店图标资源直接复用原 WinUI 3 项目的 `Assets`（含 `scale` / `targetsize` / `altform-unplated` 全部变体），并补齐清单按裸文件名引用所需的副本。
- `make-msix.ps1` 默认从 `package.json` 取版本号并补足四段式；`makeappx bundle` 必须显式传 `/bv`，否则 bundle 版本会取打包时刻的 UTC 时间，与包内版本不一致。
- `make-msix.ps1` 开头固定 `[Console]::OutputEncoding` 为 UTF-8：否则中文机器控制台代码页为 GBK，PowerShell 5.1 与 pwsh 7 都会把 `cargo metadata` 的中文 description 解码成乱码，`ConvertFrom-Json` 报错（本机实测 `pnpm msix` 走 PS 5.1 必现）。x64 打包与 bundle 版本已在本地用 Windows SDK 实测通过；本机未装 ARM64 C++ 交叉编译工具链（`Hostx64/arm64/cl.exe`），arm64 依赖 CI 构建。
- GitHub Actions 在推送 `v*` tag 时构建 x64 + arm64 并发布 `.msixbundle`。

## 图标资源

图标改为新的高清 IME 字样 artwork（原 WinUI 3 版用的是游戏锚形徽标）。仓库内保留唯一来源，可完整复现：

| 位置 | 作用 |
| --- | --- |
| `assets/icon-source.png` | 原始高清图（1240×1240，透明背景），唯一来源，改图只改这里 |
| `assets/icon-square.png` | 生成物：按内容包围盒裁出的方形母图 |
| `msix/assets/` | 生成物：MSIX 商店资源（scale / targetsize / altform 全变体） |
| `src-tauri/icons/` | 生成物：Tauri 图标集（含 Appx 徽标、ico、icns） |

重新生成：

```powershell
pnpm icons     # = icons:store + tauri icon assets/icon-square.png
```

- `scripts/make-store-assets.ps1` 先由原图求内容包围盒（只看 alpha），生成带 8% 边距的方形母图，再用母图渲染各规格资源；方形资源等比缩放到画布内，宽幅资源按高度缩放并水平居中。
- 母图统一后，Tauri 图标集与商店资源的留白比例完全一致，不会出现两处图标大小不同的情况。
- 原 WinUI 3 版的 MRT scale 表（50/63/75/100/200、44/55/66/88/176、150/188/225/300/600 等）逐项沿用，只换图像来源。

## 待办

- 旧 WinUI 3 版本真实数据的迁移实测。

## 脚本编码约定

仓库内所有 `.ps1` 脚本必须满足三点，否则在 PowerShell 5.1 下会出怪问题：

1. **UTF-8 带 BOM**：无 BOM 时 PowerShell 5.1 按系统 ANSI 代码页（本机为 GBK）解码，中文注释会被误解码，轻则报错、重则静默改变脚本语义。
2. **CRLF 换行**：与 `.gitattributes` 的 `*.ps1 text eol=crlf` 一致。
3. **首字符不可丢**：规范化编码时要用「按字节剥离 BOM 三字节再解码」的方式，**不要**用 `Substring(1)` 之类的字符串截断——一旦判断条件与实际不符，会把 BOM 后的第一个字符（常常是 `#` 或 `<`）吃掉，脚本会以莫名其妙的语法错误告终。

校验方式（每次改动脚本后执行）：

```powershell
foreach ($f in (Get-ChildItem -Recurse -Filter *.ps1)) {
    $errors = $null
    [void][System.Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$null, [ref]$errors)
    if ($errors) { Write-Error "$($f.Name): $($errors[0].Message)" }
}
```

只做语法解析不够——首字符被吃掉时 `run.ps1` 仍能解析通过，但运行时会报「xx 不是可识别的 cmdlet」。改完脚本务必实跑一次。
