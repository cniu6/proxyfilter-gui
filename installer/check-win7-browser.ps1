# Installs a Windows 7 installer that carries a browser on this computer and
# checks it: the program starts and opens its own browser, the page is drawn,
# traffic passes through a proxy port, and uninstalling while it runs removes
# everything. For a disposable CI machine: it installs and uninstalls.
# It runs on the runner's Windows, not on Windows 7, and tries no driver mode.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$dir = Join-Path $env:LOCALAPPDATA 'Programs\ProxyFilterGUI'
$exe = Join-Path $dir 'proxyfilter.exe'
$browser = Join-Path $dir 'browser\chrome.exe'

function Invoke-App {
    # Piping makes PowerShell wait for a program built for the desktop.
    $output = & $exe @args | Out-String
    if ($LASTEXITCODE -ne 0) { throw "proxyfilter $args failed: $output" }
    $output
}
function Ours {
    @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like "$dir\*" })
}

$install = Start-Process $Setup '/S' -PassThru
if (-not $install.WaitForExit(600000)) { throw 'setup did not finish' }
if ($install.ExitCode -ne 0) { throw "setup exited with $($install.ExitCode)" }
foreach ($file in $exe, $browser, (Join-Path $dir 'browser\proxyfilter-bundled.txt'), (Join-Path $dir 'Uninstall.exe')) {
    if (-not (Test-Path $file)) { throw "missing $file" }
}
'installed: {0:N0} MB' -f ((Get-ChildItem $dir -Recurse -File | Measure-Object Length -Sum).Sum / 1MB)

Start-Process $exe
Start-Sleep -Seconds 40
$windows = @(Ours | Where-Object { $_.ExecutablePath -eq $browser })
"program processes: $(@(Ours | Where-Object Name -eq 'proxyfilter.exe').Count), browser processes: $($windows.Count)"
if ($windows.Count -eq 0) { throw 'the program did not open its own browser' }
$main = $windows | Where-Object { $_.CommandLine -like '*--app=*' } | Select-Object -First 1
if (-not $main) { throw 'no window process with the page' }
# The switches the program really passes, without the link and the profile.
$switches = @([regex]::Matches($main.CommandLine, '"--[^"]*"|--[^\s"]+') |
    ForEach-Object { $_.Value.Trim('"') } |
    Where-Object { $_ -notlike '--app=*' -and $_ -notlike '--user-data-dir=*' })
"switches: $($switches -join ' | ')"
foreach ($needed in '--no-proxy-server', '--no-sandbox', '--enable-unsafe-swiftshader') {
    if ($switches -notcontains $needed) { throw "the window lacks $needed" }
}
if (-not ($switches -like '--host-resolver-rules=*')) { throw 'the window can reach other computers' }

# Several starts: a browser that dies only now and then must not get through.
foreach ($start in 1..5) {
    "page start $start"
    $link = (Invoke-App web url | ConvertFrom-Json).url
    node --experimental-websocket (Join-Path $here 'check-win7-browser.mjs') $browser $link @switches
    if ($LASTEXITCODE -ne 0) { throw "the page check failed on start $start" }
    $env:PF_WAIT = '12'
}

# A proxy port carrying HTTP and SOCKS5 to a small server on this computer.
$server = Start-Job {
    $listener = [System.Net.HttpListener]::new()
    $listener.Prefixes.Add('http://127.0.0.1:18111/')
    $listener.Start()
    while ($true) {
        $context = $listener.GetContext()
        $body = [Text.Encoding]::ASCII.GetBytes('through-the-proxy')
        $context.Response.OutputStream.Write($body, 0, $body.Length)
        $context.Response.Close()
    }
}
Start-Sleep -Seconds 3
"ports add: $(Invoke-App ports add --name check --listen 127.0.0.1:18222)"
Start-Sleep -Seconds 5
"status: $(Invoke-App status)"
foreach ($proxy in 'http://127.0.0.1:18222', 'socks5h://127.0.0.1:18222') {
    $answer = curl.exe -s -S --max-time 20 --noproxy '' -x $proxy http://127.0.0.1:18111/
    "$proxy -> $answer"
    if ($answer -ne 'through-the-proxy') { throw "nothing came through $proxy" }
}
Stop-Job $server

$left = Start-Process (Join-Path $dir 'Uninstall.exe') "/S _?=$dir" -PassThru
if (-not $left.WaitForExit(180000)) { throw 'the uninstaller did not finish' }
if ($left.ExitCode -ne 0) { throw "uninstall exited with $($left.ExitCode)" }
Start-Sleep -Seconds 5
if ((Ours).Count -ne 0) { Ours | Format-Table ProcessId, ExecutablePath; throw 'processes left running' }
if ((Test-Path $browser) -or (Test-Path $exe)) { throw 'files left behind' }
'uninstalled while running: nothing left'
Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
