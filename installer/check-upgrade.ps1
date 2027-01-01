# Installs a published release, then a newly built installer over it, and checks
# what an upgrade must do: the running program is closed, files of the old
# version go, the boot service gets the new program, and user data stays.
# For a disposable CI machine run as administrator: it installs a service.
# -ShipsDrivers: the new installer is a release one, which brings its own driver
# license files. Without it (the test installer) those must be gone.
param([Parameter(Mandatory)][string]$Old, [Parameter(Mandatory)][string]$New, [switch]$ShipsDrivers)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\ProxyFilterGUI'
$exe = Join-Path $dir 'proxyfilter.exe'
$data = Join-Path $env:LOCALAPPDATA 'ProxyFilterGUI'
$serviceData = Join-Path $env:RUNNER_TEMP 'service-data'
$copy = Join-Path $env:ProgramFiles 'ProxyFilterGUI Service\proxyfilter.exe'

function Invoke-Setup([string]$Setup, [string[]]$Arguments = @('/S')) {
    $run = Start-Process $Setup $Arguments -PassThru
    if (-not $run.WaitForExit(300000)) { throw "$Setup did not finish" }
    if ($run.ExitCode -ne 0) { throw "$Setup exited with $($run.ExitCode)" }
}
function Ours { @(Get-Process proxyfilter -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) }
function Digest($path) { (Get-FileHash -LiteralPath $path).Hash }

'== a running program is closed, old files go, data stays'
Invoke-Setup $Old
if (-not (Test-Path $exe)) { throw 'the old release did not install' }
$log = Join-Path $env:RUNNER_TEMP 'old-app.log'
$app = Start-Process $exe '--headless' -PassThru -RedirectStandardError $log
Start-Sleep -Seconds 10
if ($app.HasExited) { Get-Content $log; throw "the old program did not stay running: $($app.ExitCode)" }
New-Item -ItemType Directory -Force $data | Out-Null
Set-Content (Join-Path $data 'my-file') 'mine'
Set-Content (Join-Path $dir 'my-note.txt') 'not a program file'
New-Item -ItemType Directory -Force (Join-Path $dir 'browser') | Out-Null
Set-Content (Join-Path $dir 'browser\proxyfilter-bundled.txt') 'left by the browser installer'
$oldFiles = @(Get-ChildItem $dir -Recurse -File | ForEach-Object { $_.FullName.Substring($dir.Length + 1) })
"old version's files: $($oldFiles -join ', ')"
Invoke-Setup $New
Start-Sleep -Seconds 3
if (-not $app.HasExited) { throw 'the old program is still running' }
'ok - the running program was closed'
if ((Get-Content (Join-Path $data 'my-file')) -ne 'mine') { throw 'user data changed' }
if ((Get-Content (Join-Path $dir 'my-note.txt')) -ne 'not a program file') { throw 'a file that is not ours was removed' }
$stale = @('browser', 'drivers', 'README-windows7.txt')
if (-not $ShipsDrivers) { $stale += 'Wintun-LICENSE.txt' }
foreach ($gone in $stale) {
    if (Test-Path (Join-Path $dir $gone)) { throw "left from the old version: $gone" }
}
'ok - old program files are gone, user data is as it was'
Ours | Stop-Process -Force

'== the boot service gets the new program'
Invoke-Setup $Old
New-Item -ItemType Directory -Force $serviceData | Out-Null
$install = Start-Process $exe @('--install-boot-service', "`"$serviceData`"") -PassThru -Wait
if ($install.ExitCode -ne 0) { throw "service install exited with $($install.ExitCode)" }
Start-Sleep -Seconds 5
if ((Get-Service ProxyFilterService).Status -ne 'Running') { throw 'the old service did not start' }
if ((Digest $copy) -ne (Digest $exe)) { throw 'the service did not copy the program' }
Invoke-Setup $New
Start-Sleep -Seconds 5
if ((Get-Service ProxyFilterService).Status -ne 'Running') { throw 'the service is not running after the upgrade' }
if ((Digest $copy) -ne (Digest $exe)) { throw 'the service still runs the old program' }
'ok - the service runs the new program'

'== another folder: nothing of the old one stays'
$other = Join-Path $env:LOCALAPPDATA 'Programs\ProxyFilterGUI-moved'
Ours | Stop-Process -Force
Invoke-Setup $New @('/S', "/D=$other")
if (Test-Path $exe) { throw 'the old folder still has the program' }
if (-not (Test-Path (Join-Path $dir 'my-note.txt'))) { throw 'a file that is not ours was removed' }
if (-not (Test-Path (Join-Path $other 'proxyfilter.exe'))) { throw 'not installed in the new folder' }
'ok - moved'

'== silent uninstall keeps data'
Get-Process proxyfilter -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$other\*" } | Stop-Process -Force
Invoke-Setup (Join-Path $other 'Uninstall.exe') @('/S', "_?=$other")
if (Test-Path (Join-Path $other 'proxyfilter.exe')) { throw 'the program was not removed' }
if ((Get-Content (Join-Path $data 'my-file')) -ne 'mine') { throw 'uninstall changed user data' }
if (Get-Service ProxyFilterService -ErrorAction SilentlyContinue) { throw 'the service is left' }
'PASS upgrade checks'
