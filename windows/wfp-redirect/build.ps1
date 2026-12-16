# Build proxyfilter_redirect.sys and package it for signing.
#
#   .\build.ps1                     build x64 and ARM64 (test-signed by the WDK)
#   .\build.ps1 -Cab                also make build\proxyfilter_redirect.cab for
#                                   Microsoft attestation signing (EV-signed CAB)
#   .\build.ps1 -Cab -EvThumbprint <sha1>   sign the CAB with your EV certificate
#
# Needs Visual Studio 2022 with the "Desktop development with C++" workload,
# the Windows SDK and the matching Windows Driver Kit (WDK).
param(
    [switch]$Cab,
    [string]$EvThumbprint = ""
)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$msbuild = & $vswhere -latest -requires Microsoft.Component.MSBuild -find "MSBuild\**\Bin\MSBuild.exe" | Select-Object -First 1
if (-not $msbuild) { throw "MSBuild not found; install Visual Studio 2022 and the WDK" }

foreach ($platform in "x64", "ARM64") {
    & $msbuild proxyfilter_redirect.vcxproj /p:Configuration=Release /p:Platform=$platform /p:SolutionDir="$PSScriptRoot\" /m
    if ($LASTEXITCODE -ne 0) { throw "build failed for $platform" }
}

if ($Cab) {
    $ddf = @"
.OPTION EXPLICIT
.Set CabinetFileCountThreshold=0
.Set FolderFileCountThreshold=0
.Set FolderSizeThreshold=0
.Set MaxCabinetSize=0
.Set MaxDiskFileCount=0
.Set MaxDiskSize=0
.Set CompressionType=MSZIP
.Set Cabinet=on
.Set Compress=on
.Set CabinetNameTemplate=proxyfilter_redirect.cab
.Set DiskDirectoryTemplate=build
.Set DestinationDir=amd64
build\x64\proxyfilter_redirect\proxyfilter_redirect.sys
build\x64\proxyfilter_redirect\proxyfilter_redirect.inf
build\x64\proxyfilter_redirect.pdb
.Set DestinationDir=arm64
build\ARM64\proxyfilter_redirect\proxyfilter_redirect.sys
build\ARM64\proxyfilter_redirect\proxyfilter_redirect.inf
build\ARM64\proxyfilter_redirect.pdb
"@
    Set-Content -Path build\cab.ddf -Value $ddf -Encoding ASCII
    makecab /f build\cab.ddf
    if ($LASTEXITCODE -ne 0) { throw "makecab failed" }
    if ($EvThumbprint) {
        signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /sha1 $EvThumbprint build\proxyfilter_redirect.cab
        if ($LASTEXITCODE -ne 0) { throw "signing the CAB failed" }
    }
    Write-Host "Submit build\proxyfilter_redirect.cab in Partner Center (Hardware > Submit new hardware)."
}
