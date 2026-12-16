<#
  Download, SHA-256 verify, and extract official WHQL-signed Windows runtime
  drivers for ProxyFilterGUI:
    - WireGuard Wintun 0.14.1  (wintun.dll)
    - WinDivert 2.2.2-A        (WinDivert.dll + WinDivert64.sys / WinDivert32.sys)

  Usage:
    pwsh -File installer\fetch_drivers.ps1
    pwsh -File installer\fetch_drivers.ps1 -OutDir target\release\drivers -Arch amd64
#>
param(
    [string]$OutDir = "",
    [ValidateSet("amd64", "arm64", "x86")]
    [string]$Arch = "amd64",
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $root 'dist\drivers'
}
$archOut = Join-Path $OutDir $Arch
New-Item -ItemType Directory -Force -Path $archOut | Out-Null

# Pinned official upstream artifacts + verified SHA-256 checksums.
$WintunUrl    = 'https://www.wintun.net/builds/wintun-0.14.1.zip'
$WintunZipSha = '07C256185D6EE3652E09FA55C0B673E2624B565E02C4B9091C79CA7D2F24EF51'
$WintunDllSha = @{
    amd64 = 'E5DA8447DC2C320EDC0FC52FA01885C103DE8C118481F683643CACC3220DAFCE'
    arm64 = 'F7BA89005544BE9D85231A9E0D5F23B2D15B3311667E2DAD0DEBD344918A3F80'
    x86   = 'D694FA46AB4CFEBCB2632D094C7AA97278EEF2F8052438621766D863AE98A931'
}

$DivertUrls   = @(
    'https://reqrypt.org/download/WinDivert-2.2.2-A.zip',
    'https://github.com/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip'
)
$DivertZipSha = '63CB41763BB4B20F600B6DE04E991A9C2BE73279E317D4D82F237B150C5F3F15'
$DivertFiles  = @{
    amd64 = @{
        SubDir = 'x64'
        DllSha = 'C1E060EE19444A259B2162F8AF0F3FE8C4428A1C6F694DCE20DE194AC8D7D9A2'
        Sys    = 'WinDivert64.sys'
        SysSha = '8DA085332782708D8767BCACE5327A6EC7283C17CFB85E40B03CD2323A90DDC2'
    }
    x86 = @{
        SubDir = 'x86'
        DllSha = 'A321649090C21AAA7529CE5D019D242B1D5F2A2AFF04BC3224DB409641604A83'
        Sys    = 'WinDivert32.sys'
        SysSha = '2F43F4251BE4D72DD56C91BF6CCE475D379EB9BA6C4DDA2BE3022EA633D5E807'
    }
}

function Assert-Sha256([string]$Path, [string]$Expected) {
    $actual = (Get-FileHash -Path $Path -Algorithm SHA256).Hash.ToUpperInvariant()
    if ($actual -ne $Expected.ToUpperInvariant()) {
        throw "SHA-256 mismatch for $Path`n  expected: $Expected`n  actual:   $actual"
    }
}

function Download-Verified([string[]]$Urls, [string]$Dest, [string]$ExpectedSha) {
    if ((-not $Force) -and (Test-Path $Dest)) {
        try {
            Assert-Sha256 $Dest $ExpectedSha
            return
        } catch {
            Remove-Item -Force $Dest -ErrorAction SilentlyContinue
        }
    }
    $lastErr = $null
    foreach ($url in $Urls) {
        try {
            Write-Host "Fetching $url ..."
            $curl = (Get-Command curl.exe -ErrorAction SilentlyContinue).Source
            if ($curl) {
                & $curl -fsSL --connect-timeout 15 --max-time 60 $url -o $Dest
                if ($LASTEXITCODE -ne 0) { throw "curl exited with $LASTEXITCODE" }
            } else {
                Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $Dest
            }
            Assert-Sha256 $Dest $ExpectedSha
            return
        } catch {
            $lastErr = $_
            Remove-Item -Force $Dest -ErrorAction SilentlyContinue
        }
    }
    throw "Failed to download verified artifact ($ExpectedSha): $lastErr"
}

$cacheDir = Join-Path $env:TEMP 'proxyfilter-driver-cache'
New-Item -ItemType Directory -Force -Path $cacheDir | Out-Null

# 1. Wintun
$targetWintun = Join-Path $archOut 'wintun.dll'
$needWintun = $Force -or (-not (Test-Path $targetWintun))
if (-not $needWintun) {
    try { Assert-Sha256 $targetWintun $WintunDllSha[$Arch] } catch { $needWintun = $true }
}
if ($needWintun) {
    $zip = Join-Path $cacheDir 'wintun-0.14.1.zip'
    Download-Verified @($WintunUrl) $zip $WintunZipSha
    $stage = Join-Path $cacheDir 'wintun-0.14.1'
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    Expand-Archive -Force -Path $zip -DestinationPath $stage
    $src = Join-Path $stage "wintun\bin\$Arch\wintun.dll"
    Assert-Sha256 $src $WintunDllSha[$Arch]
    Copy-Item -Force $src $targetWintun
    Write-Host "Installed $targetWintun"
}

# 2. WinDivert (official WHQL builds exist for amd64 and x86; not arm64)
if ($DivertFiles.ContainsKey($Arch)) {
    $spec = $DivertFiles[$Arch]
    $targetDll = Join-Path $archOut 'WinDivert.dll'
    $targetSys = Join-Path $archOut $spec.Sys
    $needDivert = $Force -or (-not (Test-Path $targetDll)) -or (-not (Test-Path $targetSys))
    if (-not $needDivert) {
        try {
            Assert-Sha256 $targetDll $spec.DllSha
            Assert-Sha256 $targetSys $spec.SysSha
        } catch {
            $needDivert = $true
        }
    }
    if ($needDivert) {
        $zip = Join-Path $cacheDir 'WinDivert-2.2.2-A.zip'
        Download-Verified $DivertUrls $zip $DivertZipSha
        $stage = Join-Path $cacheDir 'WinDivert-2.2.2-A'
        if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
        Expand-Archive -Force -Path $zip -DestinationPath $stage
        $srcDll = Join-Path $stage "WinDivert-2.2.2-A\$($spec.SubDir)\WinDivert.dll"
        $srcSys = Join-Path $stage "WinDivert-2.2.2-A\$($spec.SubDir)\$($spec.Sys)"
        Assert-Sha256 $srcDll $spec.DllSha
        Assert-Sha256 $srcSys $spec.SysSha
        Copy-Item -Force $srcDll $targetDll
        Copy-Item -Force $srcSys $targetSys
        Write-Host "Installed $targetDll + $targetSys"
    }
}

Write-Host "Drivers ready in $archOut"
Get-ChildItem -File $archOut | Select-Object Name, Length
