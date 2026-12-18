<#
  Windows distribution for one architecture: -Arch x64 (default) or arm64.
  Builds the installer (NSIS), the portable ZIP and the raw portable EXE the
  in-app updater downloads. Both kinds keep settings in
  %LOCALAPPDATA%\ProxyFilterGUI; nothing is written beside the executable.
  An x64 host builds arm64 through the aarch64-pc-windows-msvc target.
  -PortableOnly skips NSIS. -CheckOnly verifies the workspace versions only.
  -SkipBuild packages the current release binary as supplied.
  -SkipDrivers builds without downloading, embedding or shipping drivers.
  Nothing is signed, uploaded or published here.
#>
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Arch = 'x64',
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
        Write-Output "ProxyFilterGUI $version (Cargo $numeric) windows-$Arch"
        return
    }
    if (-not ((rustc -vV) -match '^host: (x86_64|aarch64)-pc-windows-msvc')) { throw 'A Windows MSVC Rust toolchain is required' }
    $triple = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Arch]
    $driverArch = @{ x64 = 'amd64'; arm64 = 'arm64' }[$Arch]
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $exe = Join-Path $target "$triple\release\proxyfilter.exe"
    $out = (New-Item -ItemType Directory -Force -Path $OutDir).FullName
    $drivers = Join-Path $root 'dist\drivers'
    $driverDir = Join-Path $drivers $driverArch
    # x64 embeds the verified Wintun and WinDivert files in the executable.
    # WinDivert has no ARM64 build, so arm64 ships only Wintun, beside the app.
    $licenses = @()
    $shipped = @()
    Remove-Item Env:PROXYFILTER_EMBED_DRIVERS -ErrorAction SilentlyContinue
    if (-not $SkipDrivers) {
        & (Join-Path $PSScriptRoot 'fetch_drivers.ps1') -OutDir $drivers -Arch $driverArch
        $licenses = @('Wintun-LICENSE.txt')
        if ($Arch -eq 'x64') {
            $env:PROXYFILTER_EMBED_DRIVERS = $driverDir
            $licenses += 'WinDivert-LICENSE.txt'
        } else {
            $shipped = @('wintun.dll')
        }
    }
    if (-not $SkipBuild) {
        rustup target add $triple
        if ($LASTEXITCODE -ne 0) { throw "Cannot add the $triple target" }
        cargo build --locked --release -p proxyfilter --bin proxyfilter --target $triple
        if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    }
    $exe = (Resolve-Path -LiteralPath $exe).Path
    $info = (Get-Item -LiteralPath $exe).VersionInfo
    if ($info.ProductVersion -ne $version -or $info.FileVersion -ne $version) {
        throw 'Executable metadata does not match the requested build. Rebuild with the Windows SDK.'
    }
    # Refuse a binary for the other architecture (PE machine field).
    $machine = @{ x64 = 0x8664; arm64 = 0xAA64 }[$Arch]
    $bytes = [IO.File]::ReadAllBytes($exe)
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    if ([BitConverter]::ToUInt16($bytes, $pe + 4) -ne $machine) { throw "proxyfilter.exe is not a windows-$Arch binary" }

    $guide = Join-Path $root 'agent-readme.md'
    $base = "ProxyFilterGUI-$version-windows-$Arch"
    # Stage an explicit file list. Never include neighboring profiles or stale DLLs.
    $stage = Join-Path ([IO.Path]::GetTempPath()) "$base-$PID"
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    New-Item -ItemType Directory -Path $stage | Out-Null
    try {
        Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'proxyfilter.exe')
        Copy-Item -LiteralPath $guide -Destination $stage
        Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $stage 'LICENSE.txt')
        foreach ($license in $licenses) {
            Copy-Item -LiteralPath (Join-Path $driverDir $license) -Destination $stage
        }
        if ($shipped.Count) {
            $dest = New-Item -ItemType Directory -Force -Path (Join-Path $stage "drivers\$driverArch")
            foreach ($file in $shipped) { Copy-Item -LiteralPath (Join-Path $driverDir $file) -Destination $dest }
        }
        $archive = Join-Path $out "$base-portable.zip"
        Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $archive -Force
    } finally {
        Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    # The updater replaces only the executable of a portable copy.
    $raw = Join-Path $out "$base-portable.exe"
    Copy-Item -LiteralPath $exe -Destination $raw -Force
    Copy-Item -LiteralPath $guide -Destination $out -Force
    $artifacts = @($raw, $archive)
    if (-not $PortableOnly) {
        $makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
        if (-not $makensis) {
            foreach ($candidate in "${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe") {
                if (Test-Path $candidate) { $makensis = $candidate; break }
            }
        }
        if (-not $makensis) { throw 'NSIS 3 required for the installer. Use -PortableOnly to build only the ZIP and EXE.' }
        $setup = Join-Path $out "$base-setup.exe"
        $nsisArgs = @('/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DNUMERIC_VERSION=$numeric", "/DARCH=$Arch", "/DEXE_PATH=$exe", "/DOUT_FILE=$setup")
        if ($licenses.Count) { $nsisArgs += "/DDRIVER_LICENSES=$driverDir" }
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
