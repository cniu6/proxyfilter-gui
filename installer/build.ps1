<#
  Windows x64 distribution. Pass -PortableOnly to skip NSIS.
  -SkipBuild packages the current release binary as supplied.
  -SkipDrivers builds a lean binary without downloading or embedding drivers.
#>
param(
    [switch]$SkipBuild,
    [switch]$SkipDrivers,
    [switch]$PortableOnly,
    [string]$OutDir = 'dist'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
$previous = $env:PROXYFILTER_EMBED_DRIVERS
try {
    $version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable workspace version' }
    if (-not ((rustc -vV) -match '^host: x86_64-pc-windows-')) { throw 'Windows x64 toolchain required' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $exe = Join-Path $target 'release\proxyfilter.exe'
    $out = (New-Item -ItemType Directory -Force -Path $OutDir).FullName
    $drivers = Join-Path $root 'dist\drivers'
    $licenses = @()
    if (-not $SkipDrivers) {
        & (Join-Path $PSScriptRoot 'fetch_drivers.ps1') -OutDir $drivers -Arch amd64
        $env:PROXYFILTER_EMBED_DRIVERS = Join-Path $drivers 'amd64'
        $licenses = @('Wintun-LICENSE.txt', 'WinDivert-LICENSE.txt')
    } else {
        Remove-Item Env:PROXYFILTER_EMBED_DRIVERS -ErrorAction SilentlyContinue
    }
    if (-not $SkipBuild) {
        cargo build --locked --release -p proxyfilter --bin proxyfilter
        if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    }
    $exe = (Resolve-Path -LiteralPath $exe).Path
    $guide = Join-Path $root 'agent-readme.md'
    $files = @($exe, $guide, (Join-Path $root 'LICENSE'))
    foreach ($license in $licenses) {
        $files += Join-Path $drivers "amd64\$license"
    }
    # Build the archive from an explicit file list. Never include neighboring profiles or stale DLLs.
    $raw = Join-Path $out "ProxyFilterGUI-$version-windows-x64-portable.exe"
    $archive = [IO.Path]::ChangeExtension($raw, '.zip')
    Copy-Item -LiteralPath $exe -Destination $raw -Force
    Copy-Item -LiteralPath $guide -Destination $out -Force
    Compress-Archive -LiteralPath $files -DestinationPath $archive -Force
    $artifacts = @($raw, $archive)
    if (-not $PortableOnly) {
        $makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
        if (-not $makensis) {
            foreach ($candidate in "${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe") {
                if (Test-Path $candidate) { $makensis = $candidate; break }
            }
        }
        if (-not $makensis) { throw 'NSIS 3 required for the installer. Use -PortableOnly to build only the ZIP and EXE.' }
        $setup = Join-Path $out "ProxyFilterGUI-Setup-$version.exe"
        $nsisArgs = @('/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DEXE_PATH=$exe", "/DOUT_FILE=$setup")
        if ($licenses.Count) { $nsisArgs += "/DDRIVER_LICENSES=$drivers\amd64" }
        $nsisArgs += Join-Path $PSScriptRoot 'ProxyFilterGUI.nsi'
        & $makensis @nsisArgs
        if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }
        $artifacts += $setup
    }
    Get-FileHash -LiteralPath $artifacts -Algorithm SHA256
} finally {
    $env:PROXYFILTER_EMBED_DRIVERS = $previous
    Pop-Location
}
