<#
  Optional Windows UI Automation smoke test. Uses only the test process's UIA tree.
  -CheckAbout makes a public GitHub release check. Never downloads a release.
  -CheckPorts checks one loopback listener in the local kernel snapshot. The
  test uses a temporary directory and never enables a capture engine or Wi-Fi.
#>
param(
    [string]$Exe = 'target\release\proxyfilter.exe',
    [switch]$CheckPorts,
    [switch]$CheckAbout
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$binary = (Resolve-Path -LiteralPath $Exe).Path
$root = Join-Path ([IO.Path]::GetTempPath()) ('pf-accessibility-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path $root | Out-Null
$socket = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$socket.Start()
try { $port = $socket.LocalEndpoint.Port } finally { $socket.Stop() }
$config = Join-Path $root 'config.toml'
if ($CheckPorts) {
    @"
schema_version = 5
active_engine = "Tun"
auto_start_listener = false
default_action = "Block"
[[proxy_ports]]
id = "test-only"
name = "QA loopback"
listen_addr = "127.0.0.1:$port"
enabled = true
follow_rules = true
[[proxy_ports]]
id = "v6"
name = "QA IPv6"
listen_addr = "[::1]:$port"
enabled = false
follow_rules = false
"@ | Set-Content -LiteralPath $config -Encoding ascii
} else {
    @"
schema_version = 4
active_engine = "MixedInbound"
mixed_listen_addr = "127.0.0.1:$port"
auto_start_listener = false
default_action = "Block"
"@ | Set-Content -LiteralPath $config -Encoding ascii
}
$hash = (Get-FileHash -LiteralPath $config).Hash
'language = "en"' | Set-Content -LiteralPath (Join-Path $root 'preferences.toml') -Encoding ascii
@'
onboarded = "yes"
animations = "no"
close_to_tray = "no"
'@ | Set-Content -LiteralPath (Join-Path $root 'ui_prefs.toml') -Encoding ascii

function Wait-Control([string]$Name, [string]$Kind) {
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    do {
        if ($app.HasExited) { throw 'Test app exited' }
        $controls = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($item in $controls) {
            if ($item.Current.Name -match $Name -and $item.Current.ControlType.ProgrammaticName -eq "ControlType.$Kind") {
                return $item
            }
        }
        Start-Sleep -Milliseconds 150
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Expected $Kind $Name in the test window"
}

function Invoke-Control($Control) {
    if (-not $Control.Current.IsKeyboardFocusable) { throw 'Control cannot take keyboard focus' }
    $Control.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

$bodySucceeded = $false
$app = Start-Process -FilePath $binary -ArgumentList "--data-dir `"$root`"" -PassThru
try {
    for ($i = 0; $i -lt 100 -and $app.MainWindowHandle -eq 0; $i++) {
        if ($app.HasExited) { throw 'Failed to launch test window' }
        Start-Sleep -Milliseconds 150
        $app.Refresh()
    }
    if ($app.MainWindowHandle -eq 0) { throw 'Timed out waiting for test window handle' }
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
    if ($window.Current.ProcessId -ne $app.Id) { throw 'Unexpected window' }
    foreach ($page in 'Current page: Overview','Connections','Rules','Proxies','Proxy ports','Proxy Engines','Protection','Tools','Settings') {
        $item = Wait-Control "^$page$" Button
        if (-not $item.Current.IsKeyboardFocusable) { throw "Unreachable page $page" }
    }
    $null = Wait-Control '^Download .+' Text
    $null = Wait-Control '^Memory [0-9]+(?:\.[0-9]+)? [KMG]iB$' Text
    $null = Wait-Control '^Active 0$' Text
    if ($CheckPorts) {
        $null = Wait-Control '^Running$' StatusBar
        Invoke-Control (Wait-Control '^Proxy ports$' Button)
        Invoke-Control (Wait-Control '^Select port QA loopback$' Button)
        $null = Wait-Control '^Delete selected$' Button
        Invoke-Control (Wait-Control '^Select port QA IPv6$' Button)
        Invoke-Control (Wait-Control '^Delete selected$' Button)
        Invoke-Control (Wait-Control '^Cancel$' Button)
        Invoke-Control (Wait-Control '^Inspect . QA loopback$' Button)
        $listener = Wait-Control "^127\.0\.0\.1:$port\b" CheckBox
        if (-not $listener.Current.IsKeyboardFocusable -or $listener.Current.Name -notmatch "PID $($app.Id)\b") {
            throw 'The loopback listener must be focusable and attributed to the test process'
        }
        foreach ($tool in 'Wi-Fi','IP info','DNS lookup','Port check') {
            $item = Wait-Control "^$tool, not selected$" RadioButton
            if (-not $item.Current.IsKeyboardFocusable) { throw "Unreachable tool $tool" }
        }
        Invoke-Control (Wait-Control '^Proxies$' Button)
        $null = Wait-Control '^Probe selected servers' Button
        $null = Wait-Control '^Check exits through selected nodes' Button
    } else {
        $null = Wait-Control '^Stopped$' StatusBar
    }
    Invoke-Control (Wait-Control '^Settings$' Button)
    $about = Wait-Control '^About$' Hyperlink
    if (-not $about.Current.IsKeyboardFocusable) { throw 'Unreachable About tab' }
    if ($CheckAbout) {
        Invoke-Control (Wait-Control '^Open About page' Button)
        $null = Wait-Control '^About$' Hyperlink
        $null = Wait-Control '^GitHub proxy$' Button
        $null = Wait-Control '^Check for updates$' Button
        $null = Wait-Control 'GitHub|stable release|PF54|is available' StatusBar
    }
    Write-Output 'UI Automation checks passed'
    $bodySucceeded = $true
} finally {
    $cleanupError = $null
    if ($app -and -not $app.HasExited) { [void]$app.CloseMainWindow() }
    if ($app -and -not $app.WaitForExit(15000)) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
        [void]$app.WaitForExit(5000)
        $cleanupError = 'The isolated window did not close'
    } elseif ($app -and ($app.ExitCode -ne 0 -or (Get-FileHash -LiteralPath $config).Hash -ne $hash)) {
        $cleanupError = 'Unexpected exit or routing change'
    }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
    if ($cleanupError -and $bodySucceeded) { throw $cleanupError }
}
