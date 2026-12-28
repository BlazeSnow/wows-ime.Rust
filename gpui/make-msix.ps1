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
    # 与 TargetArch 一一对应的 Rust target triple，逗号分隔；空段 = 宿主默认目标目录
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
foreach ($a in $ArchList) {
    if (@('x64', 'arm64') -notcontains $a) { throw "无效的目标架构: $a（仅支持 x64 / arm64）" }
}
$TripleList = @($RustTarget -split ',' | ForEach-Object { $_.Trim() })

# ---- 定位 MSVC 与 CMake（libsqlite3-sys 编译 bundled SQLite 需要 cl.exe / cmake）----
function Test-CMakeOnPath {
    $null = Get-Command cmake.exe -ErrorAction SilentlyContinue
    return $null -ne $null
}
if (-not (Test-CMakeOnPath)) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $vsRoot = & $vswhere -latest -property installationPath
        if ($vsRoot) {
            $vsCmake = Join-Path $vsRoot "Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin"
            if (Test-Path (Join-Path $vsCmake "cmake.exe")) {
                $env:Path = "$vsCmake;$env:Path"
            }
        }
    }
}

# ---- cargo target 目录 ----
$cargoMeta = cargo metadata --manifest-path $CargoToml --no-deps --format-version 1 | ConvertFrom-Json
$CargoTarget = $cargoMeta.target_directory

# ---- 编译 ----
if (-not $SkipBuild) {
    Push-Location $GpuiDir
    try {
        for ($i = 0; $i -lt $ArchList.Count; $i++) {
            $rt = if ($i -lt $TripleList.Count) { $TripleList[$i] } else { '' }
            if ($rt) {
                Write-Host "构建 $arch ($rt) ..." -ForegroundColor Cyan
                cargo build --$Configuration --target $rt
            } else {
                Write-Host "构建 $($ArchList[$i])（宿主默认目标）..." -ForegroundColor Cyan
                cargo build --$Configuration
            }
            if ($LASTEXITCODE -ne 0) { throw "cargo build 失败（$($ArchList[$i])）" }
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

for ($i = 0; $i -lt $ArchList.Count; $i++) {
    $arch = $ArchList[$i]
    $rt = if ($i -lt $TripleList.Count) { $TripleList[$i] } else { '' }
    $targetRoot = if ($rt) {
        Join-Path $CargoTarget (Join-Path $rt $Configuration)
    } else {
        Join-Path $CargoTarget $Configuration
    }
    # 源码里包名是 wows-ime-gpui，所以编译产物是 wows-ime-gpui.exe；进包统一命名 wows-ime.exe
    $builtExe = Join-Path $targetRoot "wows-ime-gpui.exe"
    if (-not (Test-Path $builtExe)) { throw "找不到编译产物: $builtExe（请先构建对应目标或检查 RustTarget 参数）" }

    $stageDir = Join-Path $OutDir "stage-$arch"
    New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "Assets") | Out-Null
    Copy-Item $builtExe (Join-Path $stageDir "wows-ime.exe")

    $manifest = (Get-Content $ManifestTpl -Raw -Encoding UTF8) `
        -replace '@VERSION@', $Version -replace '@ARCH@', $arch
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
    [System.IO.File]::WriteAllLines($packMapping, $lines, [System.Text.Encoding]::ASCII)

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
[System.IO.File]::WriteAllLines($bundleMapping, $lines, [System.Text.Encoding]::ASCII)

Write-Host "正在合并 $bundleName ..."
# /bv 必须显式指定，否则 bundle 版本会取打包时刻的 UTC 时间
& $MakeAppx bundle /f $bundleMapping /p $bundlePath /bv $Version /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makeappx bundle 失败" }

Write-Host ""
Write-Host "完成: $bundlePath" -ForegroundColor Green
Write-Host "Identity: BlazeSnow.WOWS-IME, CN=C171AF55-419C-4E73-B34E-CB98C8F1EB78, Version=$Version"
