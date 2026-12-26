# The headless app on a throwaway Windows CI machine: the main port beside an
# engine, its password, and what is left after the process is force-killed.
# It adds a route to a documentation network, so do not run it on a real PC.
param([string]$Exe = 'target\debug\proxyfilter.exe')
$ErrorActionPreference = 'Stop'
if (-not $env:PROXYFILTER_HOST_ENGINES) { Write-Host 'skipped: CI only'; exit 0 }

function Fail($text) { throw "host app check: $text" }
function Curl-Code {
    param([string[]]$CurlArgs)
    $code = & curl.exe -s -o NUL -w '%{http_code}' --max-time 10 @CurlArgs
    return "$code"
}
function Lab-Route { Get-NetRoute -DestinationPrefix '203.0.113.0/24' -ErrorAction SilentlyContinue }

$default = Get-NetRoute -DestinationPrefix '0.0.0.0/0' | Sort-Object RouteMetric | Select-Object -First 1
$guid = (Get-NetAdapter -InterfaceIndex $default.ifIndex).InterfaceGuid
$tempBase = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$dir = Join-Path $tempBase 'pf-app-check'
New-Item -ItemType Directory -Force $dir | Out-Null
@"
schema_version = 6
active_engine = "DirectNic"
mixed_listen_addr = "127.0.0.1:8765"
default_action = "Direct"
proxies = []

[mixed_auth]
username = "me"
password = "ci-only"

[[rules]]
id = "lab"
name = "lab"
enabled = true
priority = 100
processes = []
domains = []
cidrs = ["203.0.113.0/24"]
ports = []
protocol = "Any"
action = { DirectNic = "$guid" }
"@ | Set-Content -Encoding utf8 (Join-Path $dir 'config.toml')

$app = Start-Process -FilePath $Exe -ArgumentList '--headless', '--data-dir', "`"$dir`"" -PassThru `
    -RedirectStandardOutput "$dir\out.txt" -RedirectStandardError "$dir\err.txt" -WindowStyle Hidden
try {
    foreach ($i in 1..100) {
        if ((Lab-Route) -and (Get-NetTCPConnection -State Listen -LocalPort 8765 -ErrorAction SilentlyContinue)) { break }
        if ($app.HasExited) { Get-Content "$dir\err.txt"; Fail 'the app exited' }
        Start-Sleep -Milliseconds 200
    }
    if (-not (Lab-Route)) { Get-Content "$dir\err.txt"; Fail 'no temporary route' }
    $url = 'http://1.1.1.1/'
    $code = Curl-Code '-x', 'http://127.0.0.1:8765', $url
    if ($code -ne '407') { Fail "without password: $code" }
    $code = Curl-Code '-x', 'http://me:ci-only@127.0.0.1:8765', $url
    if ($code -notmatch '^(200|301|302)$') { Fail "HTTP with password: $code" }
    $code = Curl-Code '-x', 'socks5h://me:ci-only@127.0.0.1:8765', $url
    if ($code -notmatch '^(200|301|302)$') { Fail "SOCKS5 with password: $code" }
    $code = Curl-Code '-x', 'socks4a://127.0.0.1:8765', $url
    if ($code -ne '000') { Fail "SOCKS4 must be refused on a password port: $code" }

    # What Task Manager's "End task" does: no chance to clean up.
    Stop-Process -Id $app.Id -Force
    foreach ($i in 1..50) {
        if (-not (Lab-Route)) { break }
        Start-Sleep -Milliseconds 200
    }
    if (Lab-Route) { Fail 'the temporary route stayed after the process was killed' }
    Write-Host 'host app check passed'
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    Lab-Route | Remove-NetRoute -Confirm:$false -ErrorAction SilentlyContinue
}

# The refused SOCKS4a request leaves curl's failing exit code behind, which the
# CI step would report as its own.
exit 0
