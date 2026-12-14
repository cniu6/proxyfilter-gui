<#
  Build the per-user installer.

    powershell -File installer\build.ps1            # build release + installer
    powershell -File installer\build.ps1 -SkipBuild # reuse target\release\proxyfiter.exe

  Requires NSIS 3 (makensis). Install with `winget install NSIS.NSIS`.
#>
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
$exe = Join-Path $root 'target\release\proxyfiter.exe'

if (-not $SkipBuild) {
    cargo build --release -p proxyfiter
    if ($LASTEXITCODE -ne 0) { throw 'release build failed' }
}
if (-not (Test-Path $exe)) { throw "missing $exe" }

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) {
    foreach ($candidate in "${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe") {
        if (Test-Path $candidate) { $makensis = $candidate; break }
    }
}
if (-not $makensis) { throw 'makensis not found; run: winget install NSIS.NSIS' }

New-Item -ItemType Directory -Force -Path (Join-Path $root 'dist') | Out-Null
& $makensis "/DVERSION=$version" "/DEXE_PATH=$exe" (Join-Path $PSScriptRoot 'ProxyFiterGUI.nsi')
if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }

$setup = Join-Path $root "dist\ProxyFiterGUI-Setup-$version.exe"
Get-Item $setup | Select-Object FullName, Length
(Get-FileHash $setup -Algorithm SHA256).Hash
