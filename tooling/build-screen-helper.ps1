<#
.SYNOPSIS
  Build the standalone `ghostex-screen.exe` helper (apps/screen-helper/, GPL-2.0-or-later because
  it links x264) and optionally copy it beside `gxserver.exe`.

.DESCRIPTION
  Requires vcpkg packages `x264`, `libyuv`, and `opus` installed for `$Triplet`
  (default: `x64-windows-static-md` for a self-contained binary with zero extra DLLs).
  When staged into `resources/native/ghostex-screen.exe`, `tooling/release-gpui/windows.ps1`
  automatically includes it in SignPath Round 1 code signing.
#>
param(
    [string]$Triplet = "x64-windows-static-md",
    [string]$DestDir = "",
    [switch]$DebugBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$HelperDir = Join-Path $RepoRoot "apps/screen-helper"

$env:VCPKGRS_TRIPLET = $Triplet
$LocalEsbuild = Join-Path $RepoRoot "node_modules/.bin/esbuild.cmd"
if (-not $env:ESBUILD -and (Test-Path $LocalEsbuild)) {
    $env:ESBUILD = $LocalEsbuild
}

$CargoArgs = @("build", "--manifest-path", (Join-Path $HelperDir "Cargo.toml"), "--bin", "ghostex-screen")
if (-not $DebugBuild) {
    $CargoArgs += "--release"
}

& cargo @CargoArgs
if ($LASTEXITCODE -ne 0) {
    throw "cargo build ghostex-screen failed with exit code $LASTEXITCODE"
}

$ProfileDir = if ($DebugBuild) { "debug" } else { "release" }
$BuiltBin = Join-Path $HelperDir "target/$ProfileDir/ghostex-screen.exe"
if (-not (Test-Path $BuiltBin)) {
    throw "Expected built helper at $BuiltBin"
}

if ($DestDir) {
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
    Copy-Item -Force $BuiltBin (Join-Path $DestDir "ghostex-screen.exe")
    Copy-Item -Force (Join-Path $HelperDir "vendor/voxl-server-0.4.0/LICENSE") (Join-Path $DestDir "LICENSE.voxl")
    Write-Host "Staged ghostex-screen.exe at $(Join-Path $DestDir 'ghostex-screen.exe')"
} else {
    Write-Host $BuiltBin
}
