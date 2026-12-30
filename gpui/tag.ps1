<#
.SYNOPSIS
  为 GPUI 版打测试发布 tag（gpui-vX.Y.Z.W）并可选推送到远程。

.DESCRIPTION
  GPUI 版本独立于根 package.json（根 package.json / version.ps1 / tag.ps1 属于 Tauri 版）。
  本脚本只读取 gpui/Cargo.toml 的 [package].version 作为版本来源，三段数字自动补 .0 成四段 MSIX 版本。

  推送 gpui-v* tag 后触发 .github/workflows/gpui-release.yml：运行检查与 release 测试、
  构建 x64+arm64 bundle 并创建 GitHub prerelease；CI 不直接上传微软商店，需在 GitHub Release
  下载 msixbundle 后手动上传到 Partner Center 的包 flight（测试通道）。

  前置条件：gpui/Cargo.lock 根包版本与 Cargo.toml 一致，且工作区干净（确保 tag 指向已提交代码）。

.PARAMETER NoPush
  只创建本地 tag，不推送到 origin（不触发 CI）。

.PARAMETER Yes
  跳过交互确认（用于已确认的自动化场景）。

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File gpui/tag.ps1
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File gpui/tag.ps1 -Yes
#>
[CmdletBinding()]
param(
    [switch]$NoPush,
    [switch]$Yes
)

$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$CargoTomlPath = Join-Path $PSScriptRoot 'Cargo.toml'
$CargoLockPath = Join-Path $PSScriptRoot 'Cargo.lock'

foreach ($path in @($CargoTomlPath, $CargoLockPath)) {
    if (-not (Test-Path -LiteralPath $path)) { throw "缺少文件：$path" }
}

Push-Location $RepoRoot
try {
    $cargoToml = [System.IO.File]::ReadAllText($CargoTomlPath)
    $packageSection = [regex]::Match($cargoToml, '(?ms)^\[package\]\s*$.*?(?=^\[|\z)').Value
    $cargoVersion = [regex]::Match($packageSection, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if ($cargoVersion -notmatch '^\d+\.\d+\.\d+(\.\d+)?$') {
        throw "gpui/Cargo.toml 的 version 需为数字三段或四段版本（如 2027.1.1）：当前为 $cargoVersion"
    }

    $lockPattern = '(?ms)^\[\[package\]\]\r?\nname = "wows-ime-gpui"\r?\nversion = "([^"]+)"'
    $lockVersion = [regex]::Match([System.IO.File]::ReadAllText($CargoLockPath), $lockPattern).Groups[1].Value
    if ($lockVersion -ne $cargoVersion) {
        throw "gpui/Cargo.lock 根包版本 $lockVersion 与 Cargo.toml $cargoVersion 不一致；请先运行 cargo metadata --manifest-path gpui/Cargo.toml --format-version 1 > `$null 同步锁文件并提交"
    }

    $status = git status --porcelain
    if ($LASTEXITCODE -ne 0) { throw 'git status 执行失败' }
    if ($status) {
        throw "工作区存在未提交改动，请先提交后再打发布 tag：`n$status"
    }

    $msixVersion = if ($cargoVersion -match '^\d+\.\d+\.\d+$') { "$cargoVersion.0" } else { $cargoVersion }
    $tag = "gpui-v$msixVersion"
    $currentBranch = git rev-parse --abbrev-ref HEAD

    if (git tag --list $tag) {
        throw "本地已存在 tag：$tag"
    }
    if (-not $NoPush) {
        git ls-remote --tags origin $tag | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'git ls-remote 执行失败（检查 origin 与网络）' }
        if (git ls-remote --tags origin $tag) {
            throw "远程已存在 tag：$tag"
        }
    }

    Write-Host '即将创建 GPUI 测试发布 tag：' -ForegroundColor Cyan
    Write-Host "  Cargo 版本   : $cargoVersion"
    Write-Host "  MSIX 版本    : $msixVersion"
    Write-Host "  tag          : $tag"
    Write-Host "  分支         : $currentBranch（$(git rev-parse --short HEAD)）"
    Write-Host "  是否推送     : $(-not $NoPush)"
    Write-Host '  后续流程     : CI 构建 x64+arm64 bundle 并发布 GitHub prerelease，手动下载上传到 Partner Center 包 flight'

    if (-not $Yes) {
        $confirm = Read-Host '确认继续？输入 y 创建 tag，其他任意键取消'
        if ($confirm -ne 'y' -and $confirm -ne 'Y') {
            Write-Host '已取消，未创建 tag。'
            return
        }
    }

    git tag -a $tag -m "GPUI $msixVersion"
    if ($LASTEXITCODE -ne 0) { throw "创建 tag $tag 失败" }
    Write-Host "已创建本地 tag：$tag" -ForegroundColor Green

    if (-not $NoPush) {
        git push origin $tag
        if ($LASTEXITCODE -ne 0) { throw "推送 tag $tag 失败（本地 tag 已保留）" }
        Write-Host "已推送 $tag，GPUI Release (GitHub prerelease) 工作流将被触发。" -ForegroundColor Green
    } else {
        Write-Host "未推送（-NoPush）。稍后推送可执行：git push origin $tag"
    }
}
finally {
    Pop-Location
}
