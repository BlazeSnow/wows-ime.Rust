# GPUI 原生版的构建与 MSIX bundle 打包脚本（与 Tauri 版的 scripts/make-msix.ps1 互不影响）。
#
# 用法:
#   gpui/make-msix.ps1                                   # 编译并打包 x64（版本取 Cargo.toml 补 .0）
#   gpui/make-msix.ps1 -Version 2026.12.22.0 -TargetArch x64,arm64
#   gpui/make-msix.ps1 -SkipBuild                        # 跳过编译，直接打已有的 exe
param(
    [string]$Version = "",
    [ValidateSet("debug", "release")]
    [string]$Configuration = "release",
    # 目标架构，逗号分隔（x64 / x64,arm64）
    [string]$TargetArch = "x64",
    # 与 TargetArch 一一对应的 Rust target triple，逗号分隔；非空段必须与架构匹配，空段自动推断（arm64→aarch64，x64→宿主默认）
    [string]$RustTarget = "",
    # 跳过 cargo 编译，直接打包已有产物
    [switch]$SkipBuild,
    # 仅生成单架构 .msix，不合并 .msixbundle
    [switch]$SkipBundle
)

$ErrorActionPreference = 'Stop'

# cargo metadata 输出 UTF-8，必须强制控制台按 UTF-8 解码，否则中文机器 GBK 下 ConvertFrom-Json 失败
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)

$GpuiDir    = $PSScriptRoot
$RepoRoot   = Split-Path -Parent $GpuiDir
$MsixDir    = Join-Path $GpuiDir "msix"
$OutDir     = Join-Path $MsixDir "out"
$AssetsDir  = Join-Path $RepoRoot "msix\assets"
$ManifestTpl = Join-Path $RepoRoot "msix\AppxManifest.template.xml"
$CargoToml  = Join-Path $GpuiDir "Cargo.toml"

# ---- 版本号：缺省取 Cargo.toml 的 [package] version，三段式补 .0 ----
if (-not $Version) {
    $cargoText = [System.IO.File]::ReadAllText($CargoToml, [System.Text.Encoding]::UTF8)
    $section = [regex]::Match($cargoText, '(?ms)^\[package\]\s*$.*?(?=^\[|\z)').Value
    $pkgVer = [regex]::Match($section, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if (-not $pkgVer) { throw "未能从 Cargo.toml 读取 package.version" }
    $Version = $pkgVer
}
if ($Version -notmatch '^\d+\.\d+\.\d+$' -and $Version -notmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw "版本号需为 x.y.z 或 x.y.z.w：$Version"
}
if ($Version -match '^\d+\.\d+\.\d+$') { $Version = "$Version.0" }

$ArchList = @($TargetArch -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($ArchList.Count -lt 1) { throw "至少指定一个目标架构（x64 或 arm64）" }
foreach ($a in $ArchList) {
    if (@('x64', 'arm64') -notcontains $a) { throw "无效的目标架构: $a（仅支持 x64 / arm64）" }
}

$ArchTripleMap = @{ 'x64' = 'x86_64-pc-windows-msvc'; 'arm64' = 'aarch64-pc-windows-msvc' }
$TripleList = @($RustTarget -split ',' | ForEach-Object { $_.Trim() })
if ($TripleList.Count -gt $ArchList.Count) {
    throw "-RustTarget 段数（$($TripleList.Count)）超过 -TargetArch 架构数（$($ArchList.Count)）：$RustTarget"
}
$ResolvedRtList = @()
for ($i = 0; $i -lt $ArchList.Count; $i++) {
    $arch = $ArchList[$i]
    $explicitRt = if ($i -lt $TripleList.Count) { $TripleList[$i] } else { '' }
    if ($explicitRt) {
        $expectedRt = $ArchTripleMap[$arch]
        if ($explicitRt -ne $expectedRt) {
            throw "-RustTarget 与 -TargetArch 不匹配：第 $($i + 1) 个架构 $arch 期望 $expectedRt，实际传入 $explicitRt"
        }
        $ResolvedRtList += $explicitRt
    }
    elseif ($arch -eq 'arm64') {
        # arm64 省略 triple 时必须交叉编译 aarch64，不能误编宿主 x64 再标成 arm64
        $ResolvedRtList += $ArchTripleMap['arm64']
    }
    else {
        # x64 在 AMD64 宿主机保持 ''（读 target/release 宿主目录）；非 x64 宿主显式指定 x86_64 triple
        $ResolvedRtList += $(if ($env:PROCESSOR_ARCHITECTURE -eq 'AMD64') { '' } else { $ArchTripleMap['x64'] })
    }
}
Write-Host "目标架构与 Rust target 对应关系: " -NoNewline
for ($i = 0; $i -lt $ArchList.Count; $i++) {
    $rtLabel = if ($ResolvedRtList[$i]) { $ResolvedRtList[$i] } else { '<宿主默认>' }
    Write-Host ("{0}=>{1} " -f $ArchList[$i], $rtLabel) -NoNewline
}
Write-Host ""

# 校验 exe 的 PE Machine 字段与目标架构一致，防止拿错目录的旧产物打包
function Assert-PeMachineMatchesArch($ExePath, $Arch) {
    if (-not (Test-Path -LiteralPath $ExePath)) { throw "找不到编译产物: $ExePath" }
    $bytes = [System.IO.File]::ReadAllBytes($ExePath)
    if ($bytes.Length -lt 0x40) { throw "PE 校验失败（文件太小）: $ExePath" }
    if ($bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) { throw "PE 校验失败（缺少 MZ 头，非 PE 可执行文件）: $ExePath" }
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOffset -lt 0 -or ($peOffset + 6) -gt $bytes.Length) { throw "PE 校验失败（PE 头偏移越界）: $ExePath" }
    if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "PE 校验失败（缺少 PE 签名）: $ExePath"
    }
    $machine = [BitConverter]::ToUInt16($bytes, $peOffset + 4)
    $expected = switch ($Arch) {
        'x64' { 0x8664 }
        'arm64' { 0xAA64 }
        default { throw "PE 校验不支持的目标架构: $Arch" }
    }
    if ($machine -ne $expected) {
        $machineHex = '0x{0:X4}' -f $machine
        $expectedHex = '0x{0:X4}' -f $expected
        $actualArch = switch ($machine) { 0x8664 { 'x64' } 0xAA64 { 'arm64' } default { '未知' } }
        throw "PE 机器类型不匹配：$ExePath 期望 $Arch ($expectedHex)，实际为 $actualArch ($machineHex)"
    }
    Write-Host ("PE 校验通过: {0} -> {1} (Machine=0x{2:X4})" -f (Split-Path $ExePath -Leaf), $Arch, $machine) -ForegroundColor DarkGray
}

# bundled SQLite 经 libsqlite3-sys 的 cc crate 直接调用 MSVC cl.exe 编译，无需 CMake

# ---- cargo target 目录 ----
$cargoMeta = cargo metadata --manifest-path $CargoToml --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or -not $cargoMeta) { throw "cargo metadata 读取失败（请检查 Cargo.toml 是否有效）" }
$CargoTarget = $cargoMeta.target_directory

# ---- 编译 ----
if (-not $SkipBuild) {
    Push-Location $GpuiDir
    try {
        for ($i = 0; $i -lt $ArchList.Count; $i++) {
            $arch = $ArchList[$i]
            $rt = $ResolvedRtList[$i]
            if ($rt) {
                Write-Host "构建 $arch ($rt) ..." -ForegroundColor Cyan
                cargo build --$Configuration --target $rt
            } else {
                Write-Host "构建 $arch（宿主默认目标）..." -ForegroundColor Cyan
                cargo build --$Configuration
            }
            if ($LASTEXITCODE -ne 0) { throw "cargo build 失败（$arch）" }
        }
    }
    finally {
        Pop-Location
    }
}

# ---- 定位 MakeAppx / MakePri（Windows SDK，不假定盘符）----
$CandidateRoots = @()
if ($env:WindowsSdkDir) { $CandidateRoots += (Join-Path $env:WindowsSdkDir "bin") }
$CandidateRoots += (Join-Path $env:ProgramFiles "Windows Kits\10\bin")
$pf86 = ${env:ProgramFiles(x86)}
if ($pf86) { $CandidateRoots += (Join-Path $pf86 "Windows Kits\10\bin") }
$CandidateRoots += [System.IO.DriveInfo]::GetDrives() |
    Where-Object { $_.DriveType -eq 'Fixed' -and $_.IsReady } |
    ForEach-Object { Join-Path $_.RootDirectory.FullName "Windows Kits\10\bin" }

$MakeAppx = $null
foreach ($root in ($CandidateRoots | Select-Object -Unique)) {
    if (-not (Test-Path $root)) { continue }
    $verDir = Get-ChildItem -Path $root -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like "10.*" } |
        Sort-Object { try { [version]$_.Name } catch { [version]'0.0' } } -Descending |
        Select-Object -First 1
    if ($verDir) {
        $p = Join-Path $verDir.FullName "x64\makeappx.exe"
        if (Test-Path $p) { $MakeAppx = $p; break }
    }
}
if (-not $MakeAppx) { throw "未找到 makeappx.exe（请安装 Windows 10/11 SDK）" }
$MakePri = Join-Path (Split-Path -Parent $MakeAppx) "makepri.exe"
if (-not (Test-Path $MakePri)) { throw "未找到 makepri.exe" }
Write-Host "MakeAppx: $MakeAppx"
Write-Host "MakePri:  $MakePri"

# ---- 检查模板与图标资源 ----
$RequiredAssets = @(
    "StoreLogo.png", "Square150x150Logo.png", "Square44x44Logo.png",
    "Wide310x150Logo.png", "SmallTile.png", "LargeTile.png", "SplashScreen.png"
)
if (-not (Test-Path $ManifestTpl)) { throw "缺少清单模板: $ManifestTpl" }
foreach ($asset in $RequiredAssets) {
    $src = Join-Path $AssetsDir $asset
    if (-not (Test-Path $src)) { throw "缺少资源文件: $src" }
}

# ---- 清理并生成包内容 ----
if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$MsixPaths = @()

# GPUI 二进制静态导入系统 icuuc.dll（Windows 10 1903 / build 18362 起内置），包最低系统版本须不低于 10.0.18362.0；
# 根模板同时供 Tauri 版使用，故只在 stage 清单中替换。
$MinOsVersion = '10.0.18362.0'

for ($i = 0; $i -lt $ArchList.Count; $i++) {
    $arch = $ArchList[$i]
    $rt = $ResolvedRtList[$i]
    $targetRoot = if ($rt) {
        Join-Path $CargoTarget (Join-Path $rt $Configuration)
    } else {
        Join-Path $CargoTarget $Configuration
    }
    # 源码里包名是 wows-ime-gpui，所以编译产物是 wows-ime-gpui.exe；进包统一命名 wows-ime.exe
    $builtExe = Join-Path $targetRoot "wows-ime-gpui.exe"
    Assert-PeMachineMatchesArch $builtExe $arch

    $stageDir = Join-Path $OutDir "stage-$arch"
    New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "Assets") | Out-Null
    Copy-Item $builtExe (Join-Path $stageDir "wows-ime.exe")

    $manifest = (Get-Content $ManifestTpl -Raw -Encoding UTF8) `
        -replace '@VERSION@', $Version -replace '@ARCH@', $arch
    $expectedMin = 'MinVersion="' + $MinOsVersion + '"'
    $manifest = $manifest.Replace('MinVersion="10.0.17763.0"', $expectedMin)
    if (-not $manifest.Contains($expectedMin) -or $manifest.Contains('MinVersion="10.0.17763.0"')) {
        throw "清单 MinVersion 替换失败：期望 $MinOsVersion（请检查根模板 MinVersion 写法）"
    }
    [System.IO.File]::WriteAllText(
        (Join-Path $stageDir "AppxManifest.xml"),
        $manifest,
        $utf8NoBom
    )
    Copy-Item (Join-Path $AssetsDir "*.png") (Join-Path $stageDir "Assets")

    $priConfig = Join-Path $OutDir "priconfig.xml"
    & $MakePri createconfig /cf $priConfig /dq en-us /o | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "makepri createconfig 失败" }
    & $MakePri new /pr $stageDir /cf $priConfig /of (Join-Path $stageDir "resources.pri") /in wows-ime /o | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "makepri new 失败" }

    $msixName = "wows-ime-gpui_$($Version)_$arch.msix"
    $msixPath = Join-Path $OutDir $msixName
    $packMapping = Join-Path $OutDir "pack-mapping-$arch.txt"
    $lines = @('[Files]')
    $lines += ('"{0}" "AppxManifest.xml"' -f (Join-Path $stageDir "AppxManifest.xml"))
    $lines += ('"{0}" "wows-ime.exe"' -f (Join-Path $stageDir "wows-ime.exe"))
    $lines += ('"{0}" "resources.pri"' -f (Join-Path $stageDir "resources.pri"))
    Get-ChildItem (Join-Path $stageDir "Assets") -File | ForEach-Object {
        $lines += ('"{0}" "Assets\{1}"' -f $_.FullName, $_.Name)
    }
    [System.IO.File]::WriteAllLines($packMapping, $lines, $utf8NoBom)

    Write-Host "正在打包 $msixName ..."
    & $MakeAppx pack /f $packMapping /p $msixPath /o | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "makeappx pack 失败（$arch）" }
    $MsixPaths += $msixPath
}

if ($SkipBundle) {
    Write-Host "完成（跳过 bundle）:" -ForegroundColor Green
    foreach ($p in $MsixPaths) { Write-Host "  $p" }
    return
}

# ---- 合并 .msixbundle（单架构保留后缀，多架构合并不带后缀）----
$suffix = if ($ArchList.Count -gt 1) { "" } else { "_$($ArchList[0])" }
$bundleName = "wows-ime-gpui_$($Version)$suffix.msixbundle"
$bundlePath = Join-Path $OutDir $bundleName
$bundleMapping = Join-Path $OutDir "bundle-mapping.txt"
$lines = @('[Files]')
foreach ($p in $MsixPaths) {
    $lines += ('"{0}" "{1}"' -f $p, (Split-Path $p -Leaf))
}
[System.IO.File]::WriteAllLines($bundleMapping, $lines, $utf8NoBom)

Write-Host "正在合并 $bundleName ..."
# /bv 必须显式指定，否则 bundle 版本会取打包时刻的 UTC 时间
& $MakeAppx bundle /f $bundleMapping /p $bundlePath /bv $Version /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makeappx bundle 失败" }

Write-Host ""
Write-Host "完成: $bundlePath" -ForegroundColor Green
Write-Host "Identity: BlazeSnow.WOWS-IME, CN=C171AF55-419C-4E73-B34E-CB98C8F1EB78, Version=$Version"
