<#
  Stage, SHA-256 verify, and (only when needed) download official WHQL-signed
  Windows runtime drivers for ProxyFilterGUI:
    - WireGuard Wintun 0.14.1  (wintun.dll)
    - WinDivert 2.2.2-A        (WinDivert.dll + WinDivert64.sys / WinDivert32.sys)
    - WinpkFilter 3.6.2        (NT KERNEL's installer, saved as WinpkFilter.msi;
                                not open source, non-commercial use, see
                                installer\WinpkFilter-NOTICE.txt)

  The pinned, hash-verified payloads are vendored in installer\drivers\<arch>,
  so a normal checkout never touches the network: matching files are copied and
  verified in place. Downloading is only the fallback for architectures that
  are not vendored or when a vendored file fails its checksum.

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
    $OutDir = Join-Path (Join-Path $root 'dist') 'drivers'
}
$archOut = Join-Path $OutDir $Arch
New-Item -ItemType Directory -Force -Path $archOut | Out-Null
# Vendored copies committed with the repository; the first source, no download.
$vendored = Join-Path (Join-Path $root 'installer') 'drivers'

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

# The author's own release assets, which https://www.ntkernel.com links to.
$NdisBase = 'https://github.com/wiresock/ndisapi/releases/download/v3.6.2/Windows.Packet.Filter.3.6.2.1'
$NdisMsi  = @{
    amd64 = @{ Name = 'x64';   Sha = '9C388C0B7F189F7FA98720BAE2CAECF7D64F30910838B80B438ECF8956B8502C' }
    arm64 = @{ Name = 'ARM64'; Sha = 'B13C6832C9E5C0C14948BBF5C17CCBE65DFF55C0F6069DF01494D97EBD1F3D69' }
    x86   = @{ Name = 'x86';   Sha = 'FF882C295F9BB0C4465B179E912AD2D2C41EADC053142BD2F125F49A85EE4E1F' }
}

function Assert-Sha256([string]$Path, [string]$Expected) {
    $hash = Get-FileHash -LiteralPath $Path -Algorithm SHA256
    if (-not $hash) { throw "Cannot hash $Path" }
    $actual = $hash.Hash.ToUpperInvariant()
    if ($actual -ne $Expected.ToUpperInvariant()) {
        throw "SHA-256 mismatch for $Path`n  expected: $Expected`n  actual:   $actual"
    }
}

# Only read the explicitly named archive members. A failed hash never replaces a prior copy.
# Sources, in order: a verified copy already in the output directory, the
# repository's vendored payload, then (last resort) a pinned download.
function Copy-VerifiedMembers([string]$Archive, [string[]]$Urls, [string]$ExpectedSha, [array]$Members) {
    $missing = @($Members | Where-Object {
        if ($Force) { return $true }
        try { Assert-Sha256 (Join-Path $archOut $_.Name) $_.Hash; return $false } catch { return $true }
    })
    if (-not $missing.Count) { return }
    # Vendored payload first: verify, then copy. A failed hash falls through to
    # the pinned download below and never replaces a prior verified copy.
    $stillMissing = @()
    foreach ($member in $missing) {
        $vendoredFile = Join-Path (Join-Path $vendored $Arch) $member.Name
        if (-not $Force -and (Test-Path -LiteralPath $vendoredFile)) {
            try {
                Assert-Sha256 $vendoredFile $member.Hash
                Copy-Item -LiteralPath $vendoredFile -Destination (Join-Path $archOut $member.Name) -Force
                continue
            } catch { }
        }
        $stillMissing += $member
    }
    if (-not $stillMissing.Count) { return }
    $missing = $stillMissing
    $tempRoot = [IO.Path]::GetTempPath()
    $cached = Join-Path (Join-Path $tempRoot 'proxyfilter-driver-cache') $Archive
    $zip = $null
    if (-not $Force -and (Test-Path -LiteralPath $cached)) {
        try { Assert-Sha256 $cached $ExpectedSha; $zip = $cached } catch { $zip = $null }
    }
    $stage = New-Item -ItemType Directory -Path (Join-Path $tempRoot ("pf-drivers-" + [guid]::NewGuid()))
    try {
        if (-not $zip) {
            foreach ($url in $Urls) {
                $dest = Join-Path $stage.FullName $Archive
                try {
                    if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
                        curl.exe -fsSL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 60 -o $dest -- $url
                        if ($LASTEXITCODE -ne 0) { throw 'download failed' }
                    } else {
                        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $dest
                    }
                    Assert-Sha256 $dest $ExpectedSha
                    $zip = $dest
                    break
                } catch { Remove-Item -LiteralPath $dest -Force -ErrorAction SilentlyContinue }
            }
        }
        if (-not $zip) { throw "Cannot obtain a verified $Archive" }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $reader = [IO.Compression.ZipFile]::OpenRead($zip)
        try {
            foreach ($member in $missing) {
                $entry = $reader.GetEntry($member.Entry)
                if (-not $entry -or $entry.Length -gt 2MB) { throw "Invalid entry $($member.Entry)" }
                $path = Join-Path $stage.FullName $member.Name
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $path)
                Assert-Sha256 $path $member.Hash
                Copy-Item -LiteralPath $path -Destination (Join-Path $archOut $member.Name) -Force
            }
        } finally { $reader.Dispose() }
    } finally { Remove-Item -LiteralPath $stage.FullName -Force -Recurse }
}

Copy-VerifiedMembers 'wintun-0.14.1.zip' @($WintunUrl) $WintunZipSha @(
    @{ Name = 'wintun.dll'; Entry = "wintun/bin/$Arch/wintun.dll"; Hash = $WintunDllSha[$Arch] },
    @{ Name = 'Wintun-LICENSE.txt'; Entry = 'wintun/LICENSE.txt'; Hash = '183ADAC21E7D96C508C8FD34D394B7B6708BC81564AD1BAD61AB66143A008CD2' }
)
if ($DivertFiles.ContainsKey($Arch)) {
    $spec = $DivertFiles[$Arch]
    $prefix = "WinDivert-2.2.2-A/$($spec.SubDir)"
    Copy-VerifiedMembers 'WinDivert-2.2.2-A.zip' $DivertUrls $DivertZipSha @(
        @{ Name = 'WinDivert.dll'; Entry = "$prefix/WinDivert.dll"; Hash = $spec.DllSha },
        @{ Name = $spec.Sys; Entry = "$prefix/$($spec.Sys)"; Hash = $spec.SysSha },
        @{ Name = 'WinDivert-LICENSE.txt'; Entry = 'WinDivert-2.2.2-A/LICENSE'; Hash = '14A0CB5214D536E4FDAE6AA3F5696F981EEDA106CD026E9794BBA489EE79D628' }
    )
}
$ndis = $NdisMsi[$Arch]
$msi = Join-Path $archOut 'WinpkFilter.msi'
$have = $false
if (-not $Force) { try { Assert-Sha256 $msi $ndis.Sha; $have = $true } catch { $have = $false } }
if (-not $have) {
    $vendoredMsi = Join-Path (Join-Path $vendored $Arch) 'WinpkFilter.msi'
    if (-not $Force -and (Test-Path -LiteralPath $vendoredMsi)) {
        try {
            Assert-Sha256 $vendoredMsi $ndis.Sha
            Copy-Item -LiteralPath $vendoredMsi -Destination $msi -Force
            $have = $true
        } catch { }
    }
}
if (-not $have) {
    $part = "$msi.part"
    $url = "$NdisBase.$($ndis.Name).msi"
    try {
        if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
            curl.exe -fsSL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 120 -o $part -- $url
            if ($LASTEXITCODE -ne 0) { throw "download failed: $url" }
        } else {
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $part
        }
        Assert-Sha256 $part $ndis.Sha
        Move-Item -LiteralPath $part -Destination $msi -Force
    } finally { Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue }
}
Write-Host "Verified files ready in $archOut"
