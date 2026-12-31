# GPUI 版本、打包与测试发布

本文档只管 **`gpui/`** 的版本与发布。根 `package.json`、根 `version.ps1`、根 `tag.ps1` 属于 Tauri 版，GPUI 不使用它们。

## 1. 版本号规则（完全独立）

- 唯一维护位置：**`gpui/Cargo.toml` 的 `[package].version`**。
- 允许数字三段（`X.Y.Z`，如 `2027.1.1`）或四段（`X.Y.Z.W`）；MSIX 商店包版本必须是数字四段，`make-msix.ps1` 对三段自动补 `.0`。
- `gpui/Cargo.lock` 中 `[[package]] name = "wows-ime-gpui"` 的 `version` 必须与 `Cargo.toml` 一致：改完 `Cargo.toml` 后运行：

  ```powershell
  cargo metadata --manifest-path gpui/Cargo.toml --format-version 1 > $null
  ```

  然后把 `Cargo.toml` 和 `Cargo.lock` 一起提交。
- 版本升级方向：微软商店要求新包版本**严格高于已上架/已提交版本**。当前 `gpui/Cargo.toml` 为 `2027.1.1`（包版本 `2027.1.1.0`），刻意高于商店现有 Tauri 版 `2026.12.22`（包版本 `2026.12.22.0`），用于 GPUI 接替商店身份测试。每次再传商店新包要继续递增版本号（不能重传相同四段版本）。
- 应用内设置页显示 `env!("CARGO_PKG_VERSION")`（三段 `Cargo.toml` 原值），打包 bundle 用四段版本（多 `.0` 后缀）。

## 2. 包身份、图标、资源与最低系统版本

- MSIX 包 Identity：复用根 `msix/AppxManifest.template.xml`，即商店身份 `BlazeSnow.WOWS-IME`，Publisher `CN=C171AF55-419C-4E73-B34E-CB98C8F1EB78`，商店产品 ID `9P0R5GM2PTKW`。包内可执行文件统一命名为 `wows-ime.exe`（源码包名 `wows-ime-gpui` 编译出的 exe 复制进 stage 时改名）。
- 图标：`build.rs` + `winresource` 把 `../src-tauri/icons/icon.ico` 嵌进 exe `.rsrc`；包内 `Assets/*.png` 商店磁贴图标复用根 `msix/assets/`。
- 清单资源 `resources.pri`：脚本调 Windows SDK `makepri` 生成并打入全部 scale/targetsize 图标变体。
- **最低 Windows 版本**：
  - 二进制导入表静态依赖系统 `icuuc.dll`（Windows 10 **1903 / build 18362** 才作为系统组件提供），同时动态依赖 VC++ 运行库 `VCRUNTIME140.dll` 与常规系统 DLL（无 WebView2 依赖）；
  - 根 `msix/AppxManifest.template.xml` 的 `MinVersion="10.0.17763.0"` 同时供 Tauri 版使用，**不要为 GPUI 去改根模板**；
  - `gpui/make-msix.ps1` 只在 stage 副本中把 `MinVersion` 替换为 `10.0.18362.0`（变量 `$MinOsVersion`），并断言替换成功且旧值不再存在。

## 3. 本地打包脚本 `gpui/make-msix.ps1`

在 `gpui/` 目录运行（或用 `powershell -ExecutionPolicy Bypass -File gpui/make-msix.ps1 ...`）：

```powershell
.\make-msix.ps1                                  # 编译并打包 x64 → msix/out/wows-ime-gpui_<版本>_x64.msixbundle
.\make-msix.ps1 -TargetArch x64,arm64 -RustTarget x86_64-pc-windows-msvc,aarch64-pc-windows-msvc
.\make-msix.ps1 -Version 2027.1.1.0 -SkipBuild   # 跳过 cargo 编译，直接打已有 exe
.\make-msix.ps1 -TargetArch x64 -SkipBundle      # 只出单架构 .msix，不合并 bundle
```

关键行为与保护：

1. **版本**：默认读 `gpui/Cargo.toml` `[package]` 的 `version` 并三段补 `.0`，也可用 `-Version` 传 `x.y.z` 或 `x.y.z.w` 数字版本（`-beta.N` 后缀会被拒绝，MSIX 不支持非数字后缀）。
2. **架构与 Rust triple 配对**：
   - 映射：`x64` ↔ `x86_64-pc-windows-msvc`，`arm64` ↔ `aarch64-pc-windows-msvc`。
   - `$RustTarget` 段数超过 `$TargetArch` 架构数，或非空段与对应架构不匹配 → 在编译前立即 throw。
   - 空 triple 段推断：`arm64` 固定用 `aarch64-pc-windows-msvc`（防止只传 `-TargetArch arm64` 却编出宿主 x64）；`x64` 在 `AMD64` 宿主机保持空（用 `target/<configuration>` 目录，兼容 `-SkipBuild` 直接打 `target/release` 产物），非 AMD64 宿主自动用 `x86_64-pc-windows-msvc`。
   - 编译循环与找产物循环统一使用 `$ResolvedRtList`。
3. **PE Machine 双保险**：打包前对 `$builtExe` 调 `Assert-PeMachineMatchesArch` 读 DOS MZ、`0x3C` PE 偏移、`PE\0\0` 签名和 `PE+4` 的 `UInt16` Machine（`x64` = `0x8664`，`arm64` = `0xAA64`）。即使 `-SkipBuild` 拿错目录的旧 exe 也会拦下，不会打出“清单标 arm64、内容却是 x64”的包。
4. **编译前置**：bundled SQLite（`libsqlite3-sys`）通过 `cc` crate 直接调用 MSVC `cl.exe`，**不需要 CMake**（脚本不注入 CMake PATH）。正常构建前用 `cargo metadata` 取 target 目录（`$LASTEXITCODE` 非 0 或返回空时明确报错）。
5. **SDK 定位**：扫描环境变量 `WindowsSdkDir`、ProgramFiles 的 `Windows Kits\10\bin` 以及**所有固定磁盘的 `Windows Kits\10\bin`**，找版本号最大的 `10.*` 目录下 `x64\makeappx.exe` 和同目录 `makepri.exe`（不假定在 C 盘）。
6. **中文/非 ASCII 路径支持**：`makeappx` 的 `pack-mapping-*.txt` 和 `bundle-mapping.txt` 用 **UTF-8 无 BOM** 写文件（实测 `ASCII` 会把中文路径字符替换成 `?` 导致 `makeappx pack` 失败，而 UTF-8 无 BOM 正常）。清单本身读取 `-Encoding UTF8`、写入用 UTF-8 无 BOM。
7. **bundle 版本**：逐架构 `makeappx pack` 后，`makeappx bundle` 显式传 `/bv $Version`（否则 bundle 版本会取打包时刻 UTC 时间导致商店显示不一致）。单架构 bundle 文件名带 `_x64` 后缀，多架构合并文件名不带后缀（如 `wows-ime-gpui_2027.1.1.0.msixbundle`）。
8. 每次运行先清空重建 `gpui/msix/out`（已 gitignore），**不动** Tauri 的 `msix/out/`。脚本不做 `signtool` 签名：未签名 MSIX 直接双击安装会被 Windows 拒绝；本地体验直接跑 `target/release/wows-ime-gpui.exe`，测试上传走 Partner Center（微软负责签名）。
9. 脚本含 `if ($SkipBundle) { ...; return }`：用 `return` 而不是 `exit`，避免被开发者用 `& ./make-msix.ps1` 调用时把宿主 PowerShell 窗口一起关掉。

## 4. 独立测试 tag 脚本 `gpui/tag.ps1`

用途：不碰 Tauri 的 `v*` tag，独立给 GPUI 打测试发布标签。

```powershell
powershell -ExecutionPolicy Bypass -File gpui/tag.ps1            # 交互确认（输入 y）后打 tag 并推送
powershell -ExecutionPolicy Bypass -File gpui/tag.ps1 -Yes       # 跳过交互确认直接执行
powershell -ExecutionPolicy Bypass -File gpui/tag.ps1 -NoPush    # 只打本地 tag，不推送（不触发 CI）
```

规则与前置检查（不满足即报错、无副作用退出）：

- 从 `gpui/Cargo.toml` 读版本，必须为数字三段或四段（三段补 `.0` 成 `$msixVersion`）；tag 名为 **`gpui-v<msixVersion>`**（如 `gpui-v2027.1.1.0`）。
- 校验 `gpui/Cargo.lock` 根包 `wows-ime-gpui` 版本等于 `Cargo.toml` 版本（不一致提示先跑 `cargo metadata` 同步锁文件并提交）。
- 校验 `git status --porcelain` 为空（**工作区必须干净**，确保 tag 指向已提交代码）。
- 校验本地 `git tag --list` 和远程 `git ls-remote --tags origin` 均无同名 tag（`-NoPush` 时跳过远程检查）。
- 打印分支、commit、版本和后续说明，确认后 `git tag -a` 创建带注释 tag 并 `git push origin <tag>`。

## 5. GitHub Actions CI（只打包发 GitHub prerelease）

### `.github/workflows/gpui-release.yml`（当前 GPUI 发布流）

- 触发：仅 `push` tags **`gpui-v*`**（Tauri 的 `v*` 不会触发 GPUI，GPUI tag 也不会触发 Tauri）。权限 `contents: write`。
- 运行环境：`windows-latest`，步骤顺序：
  1. `actions/checkout@v7`（`lfs: true`）→ `actions/setup-node@v7`（node 26，只用于跑 node 脚本）→ `dtolnay/rust-toolchain@stable`（targets `x86_64-pc-windows-msvc,aarch64-pc-windows-msvc`）→ `Swatinem/rust-cache@v2`（`workspaces: gpui`）；
  2. 本地化检查：`node tools/check-locales.mjs`（同时校验 `gpui/locales` 与根同步）；
  3. GPUI release 测试：`working-directory: gpui` 下 `cargo test --release`；
  4. `Get version`（`shell: pwsh`）：
     - 从 `GITHUB_REF_NAME` 去掉 `^gpui-v` 前缀，三段补 `.0`，必须是数字四段；
     - 读 `gpui/Cargo.toml` `[package].version` 归一化为期望四段版本，两者不一致直接 throw（提示改 `gpui/Cargo.toml` 并用 `gpui/tag.ps1` 打 tag）；
     - 输出 `version=` 到 `$env:GITHUB_OUTPUT`（`utf8NoBom`）；
  5. 构建与打包：`pwsh -File gpui/make-msix.ps1 -Version '<四段版本>' -TargetArch x64,arm64 -RustTarget x86_64-pc-windows-msvc,aarch64-pc-windows-msvc`（脚本自己完成两架构 cargo release 编译 + PE 校验 + pack + bundle，产出 `gpui/msix/out/wows-ime-gpui_<版本>.msixbundle`）；
  6. 发布：`ncipollo/release-action@v1`，参数 `artifacts: gpui/msix/out/wows-ime-gpui_*.msixbundle`、`name: 'GPUI <版本>'`、`prerelease: true`、`generateReleaseNotes: true`、`allowUpdates: true`。

### CI 边界

- CI **不持有微软商店凭据，不调用 `msstore` 或 Partner Center API，也不传生产通道**；产物发布在 GitHub **prerelease** 上。
- `.github/workflows/release.yml` 是原 Tauri 发布流：已**暂时禁用 `v*` tag 自动触发**，只保留 `workflow_dispatch` 手动触发（需填四段 `version` 输入）。如需恢复 Tauri 自动发布，把它的 `on` 改回 `push.tags: ["v*"]` 即可（它与 GPUI 的 `gpui-v*` 不会互相触发）。

## 6. 手动上传到微软商店测试 flight 的流程

1. 确认 `gpui/Cargo.toml` 版本已高于商店当前已发布版本，且改动已提交。运行 `gpui/tag.ps1`（如 `-Yes`）推送 `gpui-vX.Y.Z.W` tag；建议同时把分支推上 `origin` 方便追溯。
2. 等 GitHub Actions `Release (GPUI)` 全部绿（编译 release + arm64 交叉编译通常需要约半小时，首次或缓存冷时更久）。
3. 在仓库 Releases 页面找到对应的 prerelease（标题 `GPUI X.Y.Z.W`，tag `gpui-vX.Y.Z.W`），下载附件 `wows-ime-gpui_X.Y.Z.W.msixbundle`（x64 + arm64 双架构 bundle）。
4. 登录 Partner Center → 进入应用（身份 `BlazeSnow.WOWS-IME`）→ **包 flight（Package flight）**：
   - 有现成测试 flight 就进入它；没有则先创建 flight 并关联一个 flight group（测试人员 Microsoft 账户所在的 group）；
   - 在该 flight 的提交里上传刚下载的 `msixbundle`（上传后微软负责签名和分发）；
   - 检查提交中的包列表，移除/替换残留的旧版单独 `.msix` 包，确保这一 bundle 正常覆盖 x64 和 arm64；
   - **不要传到正式生产提交**；确认无误后提交审核。
5. 商店审核通过并由微软签名分发后，用加入测试 group 的 Microsoft 账户登录目标测试机（应用商店账号/开发者模式按商店包 flight 要求设置），即可在 Microsoft Store 收到该测试包更新。商店包内 `%APPDATA%` 数据目录行为与便携 exe 的关系见 [storage.md](storage.md)。

## 7. 便携单文件 exe（仅本地测试）

本地直接 `cargo build --release` 得到单个 `target/release/wows-ime-gpui.exe`，无需随附 WebView2 或额外 DLL 文件，但依赖系统 `icuuc.dll`（**Windows 10 1903 及以上**）和 `VCRUNTIME140.dll`（VC++ 运行库）。它同样读写 `%APPDATA%\com.blazesnow.wowsime\settings.db` 并受共享互斥量 `com.blazesnow.wowsime-sim` 约束——测试前先退出正在运行的 Tauri 或 GPUI 实例，否则新进程只会激活旧窗口后自己退出（这也是自测时常见“改了代码怎么没变化”的原因之一）。
