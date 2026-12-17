<#
  Windows x64 distribution. Pass -PortableOnly to skip NSIS.
  -CheckOnly verifies the workspace versions without building or packaging.
  -SkipBuild packages the current release binary as supplied.
  -SkipDrivers builds a lean binary without downloading or embedding drivers.
#>
param(
    [switch]$CheckOnly,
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
    $metadata = cargo metadata --locked --offline --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Cargo metadata' }
    $version = $metadata.metadata.proxyfilter.'display-version'
    $numeric = ($metadata.packages | Where-Object { $_.name -eq 'proxyfilter' }).version
    if ($numeric -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
        throw 'Expected a stable workspace version'
    }
    if ($version -ne $numeric -and ($version -notmatch '^0\.[0-9]{2}$' -or "0.0.$([int]$version.Substring(2))" -ne $numeric)) {
        throw 'The display version does not match the workspace version'
    }
    if ($CheckOnly) {
        Write-Output "ProxyFilterGUI $version (Cargo $numeric)"
        return
    }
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
    $info = (Get-Item -LiteralPath $exe).VersionInfo
    if ($info.ProductVersion -ne $version -or $info.FileVersion -ne $version) {
        throw 'Executable metadata does not match the requested build. Rebuild with the Windows SDK.'
    }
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
        $nsisArgs = @('/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DNUMERIC_VERSION=$numeric", "/DEXE_PATH=$exe", "/DOUT_FILE=$setup")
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
