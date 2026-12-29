<#
  Windows distribution for one architecture: -Arch x64 (default) or arm64.
  Builds an installer (NSIS) for this architecture, the portable ZIP and the raw
  portable EXE the in-app updater downloads. The release installer, one file for
  every system, comes from installer/build-setup.sh. Both kinds keep settings in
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
$callerDir = (Get-Location).Path
$root = Split-Path -Parent $PSScriptRoot
$resolvedOutDir = if ([IO.Path]::IsPathRooted($OutDir)) {
    $OutDir
} elseif ($PSBoundParameters.ContainsKey('OutDir')) {
    [IO.Path]::GetFullPath((Join-Path $callerDir $OutDir))
} else {
    [IO.Path]::GetFullPath((Join-Path $root $OutDir))
}
$resolvedCargoTarget = if ($env:CARGO_TARGET_DIR) {
    if ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { $env:CARGO_TARGET_DIR } else { [IO.Path]::GetFullPath((Join-Path $callerDir $env:CARGO_TARGET_DIR)) }
} else {
    $null
}
Push-Location $root
$previous = $env:PROXYFILTER_EMBED_DRIVERS
$previousNdis = $env:PROXYFILTER_EMBED_NDIS
$previousHook = $env:PROXYFILTER_EMBED_HOOK
$previousTarget = $env:CARGO_TARGET_DIR
$previousWintunLicense = $env:PROXYFILTER_WINTUN_LICENSE
try {
    if ($resolvedCargoTarget) {
        $env:CARGO_TARGET_DIR = $resolvedCargoTarget
    }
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
    $target = if ($resolvedCargoTarget) { $resolvedCargoTarget } else { Join-Path $root 'target' }
    $exe = Join-Path $target "$triple\release\proxyfilter.exe"
    if ($SkipBuild -and -not (Test-Path -LiteralPath $exe)) {
        $hostFallback = Join-Path $target 'release\proxyfilter.exe'
        if (Test-Path -LiteralPath $hostFallback) { $exe = $hostFallback }
    }
    $out = (New-Item -ItemType Directory -Force -Path $resolvedOutDir).FullName
    $drivers = Join-Path $root 'dist\drivers'
    $driverDir = Join-Path $drivers $driverArch
    # x64 embeds the verified Wintun and WinDivert files in the executable.
    # WinDivert has no ARM64 build, so arm64 ships only Wintun, beside the app.
    $licenses = @()
    $shipped = @()
    Remove-Item Env:PROXYFILTER_EMBED_DRIVERS -ErrorAction SilentlyContinue
    Remove-Item Env:PROXYFILTER_EMBED_NDIS -ErrorAction SilentlyContinue
    Remove-Item Env:PROXYFILTER_WINTUN_LICENSE -ErrorAction SilentlyContinue
    if (-not $SkipDrivers) {
        & (Join-Path $PSScriptRoot 'fetch_drivers.ps1') -OutDir $drivers -Arch $driverArch
        $licenses = @('Wintun-LICENSE.txt')
        $env:PROXYFILTER_WINTUN_LICENSE = Join-Path $driverDir 'Wintun-LICENSE.txt'
        if ($Arch -eq 'x64') {
            $env:PROXYFILTER_EMBED_DRIVERS = $driverDir
            $env:PROXYFILTER_EMBED_NDIS = Join-Path $driverDir 'WinpkFilter.msi'
            $licenses += 'WinDivert-LICENSE.txt'
        } else {
            $shipped = @('wintun.dll', 'WinpkFilter.msi')
        }
    }
    if (-not $SkipBuild) {
        rustup target add $triple
        if ($LASTEXITCODE -ne 0) { throw "Cannot add the $triple target" }
        # The process injection DLL, for 64-bit and 32-bit programs, goes inside
        # the x64 executable. It links the C runtime statically: the programs it
        # is loaded into may not have it.
        Remove-Item Env:PROXYFILTER_EMBED_HOOK -ErrorAction SilentlyContinue
        if ($Arch -eq 'x64') {
            $payload = Join-Path $target 'hook-payload'
            $flags = $env:RUSTFLAGS
            try {
                $env:RUSTFLAGS = '-C target-feature=+crt-static'
                foreach ($hook in @(@('x64', 'x86_64-pc-windows-msvc'), @('x86', 'i686-pc-windows-msvc'))) {
                    rustup target add $hook[1]
                    if ($LASTEXITCODE -ne 0) { throw "Cannot add the $($hook[1]) target" }
                    $hookTarget = Join-Path $target 'hook'
                    cargo build --locked --release -p proxyfilter-hook --target $hook[1] --target-dir $hookTarget
                    if ($LASTEXITCODE -ne 0) { throw 'Injection DLL build failed' }
                    $dest = New-Item -ItemType Directory -Force -Path (Join-Path $payload $hook[0])
                    Copy-Item -LiteralPath (Join-Path $hookTarget "$($hook[1])\release\proxyfilter_hook.dll") -Destination $dest -Force
                }
            } finally {
                $env:RUSTFLAGS = $flags
            }
            $env:PROXYFILTER_EMBED_HOOK = $payload
        }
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
    if ($bytes.Length -lt 0x40) { throw "proxyfilter.exe is truncated" }
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($pe -lt 0 -or ($pe + 6) -gt $bytes.Length -or [BitConverter]::ToInt32($bytes, $pe) -ne 0x00004550) {
        throw "proxyfilter.exe is not a valid PE executable"
    }
    if ([BitConverter]::ToUInt16($bytes, $pe + 4) -ne $machine) { throw "proxyfilter.exe is not a windows-$Arch binary" }
    if ($SkipBuild -and -not $SkipDrivers -and $Arch -eq 'x64') {
        function Test-Subslice([byte[]]$Haystack, [byte[]]$Needle) {
            if ($Needle.Length -eq 0 -or $Haystack.Length -lt $Needle.Length) { return $false }
            $first = $Needle[0]
            $limit = $Haystack.Length - $Needle.Length
            $idx = [Array]::IndexOf($Haystack, $first, 0)
            while ($idx -ge 0 -and $idx -le $limit) {
                $match = $true
                for ($k = 1; $k -lt $Needle.Length; $k += [Math]::Max(1, [int]($Needle.Length / 64))) {
                    if ($Haystack[$idx + $k] -ne $Needle[$k]) { $match = $false; break }
                }
                if ($match -and $Haystack[$idx + $Needle.Length - 1] -eq $Needle[$Needle.Length - 1]) {
                    for ($k = 1; $k -lt $Needle.Length; $k++) {
                        if ($Haystack[$idx + $k] -ne $Needle[$k]) { $match = $false; break }
                    }
                    if ($match) { return $true }
                }
                $idx = [Array]::IndexOf($Haystack, $first, $idx + 1)
            }
            return $false
        }
        foreach ($embedded in 'wintun.dll', 'WinDivert.dll', 'WinDivert64.sys', 'WinpkFilter.msi') {
            $needle = [IO.File]::ReadAllBytes((Join-Path $driverDir $embedded))
            if (-not (Test-Subslice $bytes $needle)) {
                throw "Prebuilt proxyfilter.exe does not embed $embedded. Rebuild without -SkipBuild (or with PROXYFILTER_EMBED_DRIVERS), or pass -SkipDrivers."
            }
        }
    }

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
        Copy-Item -LiteralPath (Join-Path $root 'THIRD-PARTY-NOTICES.txt') -Destination $stage
        foreach ($license in $licenses) {
            Copy-Item -LiteralPath (Join-Path $driverDir $license) -Destination $stage
        }
        if (-not $SkipDrivers) {
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'WinpkFilter-NOTICE.txt') -Destination $stage
        }
        if ($shipped.Count) {
            $dest = New-Item -ItemType Directory -Force -Path (Join-Path $stage "drivers\$driverArch")
            foreach ($file in $shipped) { Copy-Item -LiteralPath (Join-Path $driverDir $file) -Destination $dest }
        }
        $archive = Join-Path $out "$base-portable.zip"
        $stagedEntries = @(Get-ChildItem -LiteralPath $stage | ForEach-Object { $_.FullName })
        Compress-Archive -LiteralPath $stagedEntries -DestinationPath $archive -Force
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
            # One architecture only; installer/build-setup.sh makes the release installer.
            $payload = @{ x64 = 'GUI_X64'; arm64 = 'GUI_ARM64' }[$Arch]
            $nsisArgs = @('/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DNUMERIC_VERSION=$numeric", "/D$payload=$stage", "/DOUT_FILE=$setup")
            $nsisArgs += Join-Path $PSScriptRoot 'ProxyFilterGUI.nsi'
            & $makensis @nsisArgs
            if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }
            $artifacts += $setup
        }
        Get-FileHash -LiteralPath $artifacts -Algorithm SHA256
    } finally {
        Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
} finally {
    $env:PROXYFILTER_EMBED_DRIVERS = $previous
    $env:PROXYFILTER_EMBED_NDIS = $previousNdis
    $env:PROXYFILTER_EMBED_HOOK = $previousHook
    $env:PROXYFILTER_WINTUN_LICENSE = $previousWintunLicense
    if ($null -eq $previousTarget) {
        Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_TARGET_DIR = $previousTarget
    }
    Pop-Location
}
