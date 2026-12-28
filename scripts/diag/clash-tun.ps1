# Temporary: a real Clash core (mihomo) on the same machine as the TUN engine.
# Removed before the pull request is merged.
param([string]$Exe = 'verge-mihomo.exe', [string]$Dns = 'udp', [string]$Engine = 'tun', [switch]$CoreTun, [switch]$CoreSecond, [switch]$Alone)
$ErrorActionPreference = 'Continue'
$root = Join-Path $env:RUNNER_TEMP "diag-$Engine-$Dns-$($CoreTun.IsPresent)-$($CoreSecond.IsPresent)"
$data = Join-Path $root 'pf'; $clash = Join-Path $root 'clash'
New-Item -ItemType Directory -Force -Path $root, $clash | Out-Null
$pf = (Resolve-Path target\debug\proxyfilter.exe).Path
Copy-Item (Join-Path $env:RUNNER_TEMP 'mihomo.exe') (Join-Path $root $Exe) -Force

Get-Process verge-mihomo, clash-win64, proxyfilter -ErrorAction SilentlyContinue | Stop-Process -Force
$tunBlock = if ($CoreTun) { @"
tun:
  enable: true
  stack: gvisor
  auto-route: true
  auto-detect-interface: true
  dns-hijack: ['any:53']
"@ } else { '' }
$dnsBlock = if ($Dns -eq 'udp') { @"
dns:
  enable: true
  ipv6: false
  enhanced-mode: $(if ($CoreTun) { 'fake-ip' } else { 'redir-host' })
  fake-ip-range: 198.18.0.1/16
  default-nameserver: [1.1.1.1]
  nameserver: ['udp://1.1.1.1:53', 'udp://8.8.8.8:53']
"@ } else { "dns:`n  enable: false" }
@"
mixed-port: 7890
bind-address: "*"
allow-lan: false
mode: rule
log-level: debug
ipv6: false
$dnsBlock
$tunBlock
rules:
  - MATCH,DIRECT
"@ | Set-Content -Encoding ascii (Join-Path $clash 'config.yaml')

function Start-Core {
$script:proc = Start-Process -PassThru -NoNewWindow (Join-Path $root $Exe) -ArgumentList '-d', $clash `
  -RedirectStandardOutput (Join-Path $root 'clash.log') -RedirectStandardError (Join-Path $root 'clash.err')
Start-Sleep 6

}
if (-not $CoreSecond) { Start-Core }

function Probe($label, [string[]]$curl) {
  $out = & curl.exe -sS -o NUL -m 12 -w '%{http_code} %{time_total}s %{remote_ip}' @curl 2>&1
  Write-Host "PROBE [$label] rc=$LASTEXITCODE $out"
}
function Dump($when) {
  Write-Host "=== state $when"
  Get-NetRoute -AddressFamily IPv4 | Where-Object { $_.DestinationPrefix -match '/0$|/1$|^198' } |
    Format-Table ifIndex, InterfaceAlias, DestinationPrefix, NextHop, RouteMetric -AutoSize | Out-String | Out-Host
  Get-NetIPAddress -AddressFamily IPv4 | Format-Table InterfaceAlias, InterfaceIndex, IPAddress, AddressState -AutoSize | Out-String | Out-Host
  foreach ($ip in '1.1.1.1', '198.18.0.5') {
    Find-NetRoute -RemoteIPAddress $ip -ErrorAction SilentlyContinue | Select-Object -First 2 |
      Format-List IPAddress, InterfaceAlias, DestinationPrefix, NextHop | Out-String | Out-Host
  }
}
function Records {
  & $pf --data-dir $data status | Out-Host
  Write-Host '=== connections'
  $json = & $pf --data-dir $data connections --limit 300 | Out-String
  ($json | ConvertFrom-Json).records | Group-Object process_name, protocol, dst_port, rule_name, state, failure |
    Sort-Object Name | ForEach-Object { '{0,4}  {1}' -f $_.Count, $_.Name } | Out-Host
  ($json | ConvertFrom-Json).records | Select-Object -First 30 | ForEach-Object { '{0} {1} {2} -> {3}:{4} {5} {6} up={7} down={8}' -f $_.process_name, $_.protocol, $_.src_addr, $_.dst_host, $_.dst_port, $_.rule_name, $_.state, $_.up_bytes, $_.down_bytes } | Out-Host
  Write-Host '=== proxyfilter logs'
  & $pf --data-dir $data logs --limit 40 | Out-Host
}
function Probes($when) {
  Write-Host "=== $when"
  Probe "$when via-clash-proxy https" @('-x', 'socks5h://127.0.0.1:7890', 'https://www.cloudflare.com/cdn-cgi/trace')
  Probe "$when via-clash-proxy http"  @('-x', 'http://127.0.0.1:7890', 'http://www.msftconnecttest.com/connecttest.txt')
  Probe "$when plain https" @('https://www.microsoft.com/')
  Probe "$when plain https by ip" @('https://1.1.1.1/cdn-cgi/trace')
  $r = & nslookup.exe -timeout=4 example.org 1.1.1.1 2>&1 | Out-String
  Write-Host "PROBE [$when direct udp dns from nslookup]`n$r"
  $r = & nslookup.exe -timeout=4 example.net 2>&1 | Out-String
  Write-Host "PROBE [$when system-server dns]`n$r"
}

Probes 'baseline'
# Control: the same core with no ProxyFilter at all.
if ($Alone) {
  foreach ($round in 1..15) { Probe "alone $round plain https" @('https://www.microsoft.com/'); Start-Sleep 2 }
  Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
  return
}

& $pf --data-dir $data proxies add --name clash --protocol socks5 --host 127.0.0.1 --port 7890 --udp | Out-Host
& $pf --data-dir $data engine mode $Engine | Out-Host
& $pf --data-dir $data rules add --name lookups --action direct --process nslookup.exe | Out-Host
$config = Join-Path $data 'config.toml'
$id = (Select-String -Path $config -Pattern '^id = "(proxy-[^"]+)"').Matches[0].Groups[1].Value
(Get-Content $config -Raw) -replace 'default_action = "Direct"', "default_action = { Proxy = `"$id`" }" | Set-Content -Encoding ascii $config
& $pf --data-dir $data config validate | Out-Host

$run = Start-Process -PassThru -NoNewWindow $pf -ArgumentList '--data-dir', $data, '--headless', '--run-for', '170' `
  -RedirectStandardOutput (Join-Path $root 'pf.log') -RedirectStandardError (Join-Path $root 'pf.err')
Start-Sleep 6
if ($CoreSecond) { Start-Core }
& $pf --data-dir $data status | Out-Host
Dump 'tun-on'
Probes 'tun-on'
Records
Start-Sleep 2
Probes 'tun-on-again'
Records

if (-not $run.HasExited) { $run.WaitForExit(180000) | Out-Null }
Probes 'after-stop'
Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
Write-Host '=== clash log (warnings and errors)'
Get-Content (Join-Path $root 'clash.log') | Select-String 'level=(warn|error)' | Select-Object -First 60 | ForEach-Object Line | Out-Host
Write-Host '=== clash log (tail)'
Get-Content (Join-Path $root 'clash.log') -Tail 40 | Out-Host
Write-Host '=== proxyfilter output'
Get-Content (Join-Path $root 'pf.log'), (Join-Path $root 'pf.err') | Out-Host
