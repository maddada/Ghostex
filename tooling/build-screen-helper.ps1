<#
.SYNOPSIS
  Build the standalone `ghostex-screen.exe` helper (apps/screen-helper/, GPL-2.0-or-later because
  it links x264) and put it, with its licence texts, in `build/windows-screen-helper`.

.DESCRIPTION
  Installs the vcpkg packages `x264`, `libyuv` and `opus` first (about 5 minutes the first time,
  seconds after that). vcpkg comes from VCPKG_ROOT, VCPKG_INSTALLATION_ROOT (GitHub's runners) or
  C:\vcpkg. `apps/desktop/scripts/build-windows-app.ps1` copies the folder beside gxserver.exe, and
  `tooling/release-gpui/windows.ps1` signs it with the other programs and refuses a release without it.

  CDXC:RemoteScreen 2026-12-17 WHY: no Windows release through 13.6.0 ran this script, so a Windows
  computer could not share its screen. The C runtime and the libraries are linked statically, as in
  every other Ghostex program (+crt-static): a PC without Microsoft's runtime could not start it
  otherwise, so the build fails if the helper would load VCRUNTIME, x264, Opus or libyuv as a DLL.
#>
param(
    [ValidateSet("x64", "arm64")][string]$Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }),
    [string]$DestDir = "",
    [switch]$DebugBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$HelperDir = Join-Path $RepoRoot "apps/screen-helper"
if (-not $DestDir) { $DestDir = Join-Path $RepoRoot "build/windows-screen-helper" }
$Triplet = "$Arch-windows-static"

$VcpkgRoot = @($env:VCPKG_ROOT, $env:VCPKG_INSTALLATION_ROOT, "C:\vcpkg") |
    Where-Object { $_ -and (Test-Path (Join-Path $_ "vcpkg.exe")) } |
    Select-Object -First 1
if (-not $VcpkgRoot) { throw "vcpkg was not found. Install it and set VCPKG_ROOT to its folder." }
& (Join-Path $VcpkgRoot "vcpkg.exe") install x264 libyuv opus --triplet $Triplet
if ($LASTEXITCODE -ne 0) { throw "vcpkg could not install x264, libyuv and opus for $Triplet" }
$env:VCPKG_ROOT = $VcpkgRoot
$env:VCPKGRS_TRIPLET = $Triplet

# bun installs esbuild.exe; npm installs an esbuild.cmd shim.
if (-not $env:ESBUILD) {
    $env:ESBUILD = @("esbuild.exe", "esbuild.cmd") |
        ForEach-Object { Join-Path $RepoRoot "node_modules/.bin/$_" } |
        Where-Object { Test-Path $_ } |
        Select-Object -First 1
    if (-not $env:ESBUILD) { throw "esbuild was not found. Run bun install first." }
}

$CargoArgs = @("build", "--locked", "--bin", "ghostex-screen")
if (-not $DebugBuild) { $CargoArgs += "--release" }
# From inside the crate, so its rust-toolchain.toml and .cargo/config.toml apply.
Push-Location $HelperDir
try {
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo build ghostex-screen failed with exit code $LASTEXITCODE" }
}
finally { Pop-Location }

$ProfileDir = if ($DebugBuild) { "debug" } else { "release" }
$BuiltBin = Join-Path $HelperDir "target/$ProfileDir/ghostex-screen.exe"
if (-not (Test-Path $BuiltBin)) { throw "Expected built helper at $BuiltBin" }

# The import table names every DLL the helper loads as plain ASCII.
$Image = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($BuiltBin))
$Foreign = [regex]::Matches($Image, '(?i)\b(vcruntime|msvcp)\d+[a-z0-9_]*\.dll|\b(lib)?(x264|opus|yuv)[a-z0-9_-]*\.dll') |
    ForEach-Object { $_.Value } | Sort-Object -Unique
if ($Foreign) { throw "ghostex-screen.exe would load libraries a customer's PC may not have: $($Foreign -join ', ')" }

New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
Copy-Item -Force $BuiltBin (Join-Path $DestDir "ghostex-screen.exe")
Copy-Item -Force (Join-Path $HelperDir "LICENSE") (Join-Path $DestDir "LICENSE.ghostex-screen")
Copy-Item -Force (Join-Path $HelperDir "vendor/voxl-server-0.4.0/LICENSE") (Join-Path $DestDir "LICENSE.voxl")
foreach ($Library in @("opus", "libyuv")) {
    Copy-Item -Force (Join-Path $VcpkgRoot "installed/$Triplet/share/$Library/copyright") (Join-Path $DestDir "LICENSE.$Library")
}

# The GPL asks for the source of exactly what ships, and vcpkg installs whatever version its checkout
# has, so each copy carries a record of them (LICENSE.ghostex-screen points here).
$Commit = & git -C $RepoRoot rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw "git could not name the Ghostex commit" }
$VcpkgCommit = & git -C $VcpkgRoot rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw "git could not name the vcpkg commit" }
$Sources = @(
    "This copy of ghostex-screen was built from:",
    "ghostex-screen: https://github.com/maddada/Ghostex/tree/$Commit/apps/screen-helper",
    "Rust crates: the versions in Cargo.lock there, from https://crates.io"
)
foreach ($Library in @("x264", "opus", "libyuv")) {
    # vcpkg's own record of the package: its version, and the upstream source and commit.
    $Sbom = Get-Content -Raw (Join-Path $VcpkgRoot "installed/$Triplet/share/$Library/vcpkg.spdx.json") | ConvertFrom-Json
    $Port = $Sbom.packages | Where-Object { $_.SPDXID -eq "SPDXRef-port" }
    $Upstream = @($Sbom.packages | Where-Object { $_.SPDXID -like "SPDXRef-resource-*" } | ForEach-Object { $_.downloadLocation })
    if (-not $Port -or -not $Upstream) { throw "vcpkg's record of $Library does not name its source" }
    $Sources += "$Library $($Port.versionInfo): $($Upstream -join ' ')"
    $Sources += "$Library was built by vcpkg, with its changes: https://github.com/microsoft/vcpkg/tree/$VcpkgCommit/ports/$Library"
}
Set-Content -Path (Join-Path $DestDir "SOURCES.ghostex-screen") -Value $Sources -Encoding ascii
Write-Host "Staged ghostex-screen.exe in $DestDir"
