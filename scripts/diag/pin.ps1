# Temporary: where does a UDP socket pinned with IP_UNICAST_IF really go when
# two tunnels are up? Removed before the pull request is merged.
$ErrorActionPreference = 'Continue'
$root = Join-Path $env:RUNNER_TEMP 'pin'; $data = Join-Path $root 'pf'; $clash = Join-Path $root 'clash'
New-Item -ItemType Directory -Force -Path $root, $clash | Out-Null
$pf = (Resolve-Path target\debug\proxyfilter.exe).Path
Copy-Item (Join-Path $env:RUNNER_TEMP 'mihomo.exe') (Join-Path $root 'verge-mihomo.exe') -Force
@"
mixed-port: 7890
mode: rule
log-level: debug
ipv6: false
dns:
  enable: true
  ipv6: false
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  default-nameserver: [1.1.1.1]
  nameserver: ['udp://1.1.1.1:53', 'udp://8.8.8.8:53']
tun:
  enable: true
  stack: gvisor
  auto-route: true
  auto-detect-interface: true
  dns-hijack: ['any:53']
rules:
  - MATCH,DIRECT
"@ | Set-Content -Encoding ascii (Join-Path $clash 'config.yaml')
$core = Start-Process -PassThru -NoNewWindow (Join-Path $root 'verge-mihomo.exe') -ArgumentList '-d', $clash `
  -RedirectStandardOutput (Join-Path $root 'clash.log') -RedirectStandardError (Join-Path $root 'clash.err')
Start-Sleep 6
$meta = (Get-NetAdapter -Name 'Meta').ifIndex
$eth = (Get-NetRoute -DestinationPrefix '0.0.0.0/0' | Where-Object { $_.InterfaceAlias -ne 'Meta' } | Select-Object -First 1).ifIndex
Write-Host "Meta=$meta Ethernet=$eth"

function Query {
  $q = [System.Collections.Generic.List[byte]]::new()
  $q.AddRange([byte[]](0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0))
  foreach ($label in 'example', 'org') { $q.Add($label.Length); $q.AddRange([Text.Encoding]::ASCII.GetBytes($label)) }
  $q.AddRange([byte[]](0, 0, 1, 0, 1))
  , $q.ToArray()
}
$script:ports = [ordered]@{}
function Udp($label, $bind, $if, $to = '8.8.8.8', [switch]$NoConnect) {
  $s = [System.Net.Sockets.Socket]::new('InterNetwork', 'Dgram', 'Udp')
  $s.ReceiveTimeout = 2500
  try {
    $s.Bind([System.Net.IPEndPoint]::new([System.Net.IPAddress]::Parse($bind), 0))
    if ($if) { $s.SetSocketOption('IP', [System.Net.Sockets.SocketOptionName]31, [System.Net.IPAddress]::HostToNetworkOrder([int]$if)) }
    $end = [System.Net.IPEndPoint]::new([System.Net.IPAddress]::Parse($to), 53)
    if ($NoConnect) { [void]$s.SendTo((Query), $end) } else { $s.Connect($end); [void]$s.Send((Query)) }
    $port = ([System.Net.IPEndPoint]$s.LocalEndPoint).Port
    $script:ports[$label] = $port
    try { $n = $s.Receive([byte[]]::new(512)); $answer = "answer $n bytes" } catch { $answer = 'no answer' }
    Write-Host "SEND $script:phase [udp $label] local=$($s.LocalEndPoint) port=$port $answer"
  } catch { Write-Host "SEND $script:phase [udp $label] failed: $($_.Exception.Message)" }
  $s.Dispose()
}
function Tcp($label, $bind, $if, $to = '1.1.1.1') {
  $s = [System.Net.Sockets.Socket]::new('InterNetwork', 'Stream', 'Tcp')
  $s.ReceiveTimeout = 3000
  try {
    $s.Bind([System.Net.IPEndPoint]::new([System.Net.IPAddress]::Parse($bind), 0))
    if ($if) { $s.SetSocketOption('IP', [System.Net.Sockets.SocketOptionName]31, [System.Net.IPAddress]::HostToNetworkOrder([int]$if)) }
    if (-not $s.ConnectAsync($to, 80).Wait(4000)) { throw 'connect timed out' }
    $port = ([System.Net.IPEndPoint]$s.LocalEndPoint).Port
    $script:ports["tcp $label"] = $port
    [void]$s.Send([Text.Encoding]::ASCII.GetBytes("HEAD / HTTP/1.1`r`nHost: $to`r`nConnection: close`r`n`r`n"))
    $n = $s.Receive([byte[]]::new(512))
    Write-Host "SEND $script:phase [tcp $label] local=$($s.LocalEndPoint) port=$port answer $n bytes"
  } catch { Write-Host "SEND $script:phase [tcp $label] failed: $($_.Exception.InnerException.Message) $($_.Exception.Message)" }
  $s.Dispose()
}
function Variants($phase) {
  $script:phase = $phase
  $script:ports = [ordered]@{}
  Udp 'unpinned' '0.0.0.0' 0
  Udp 'pin eth' '0.0.0.0' $eth
  Udp 'pin meta' '0.0.0.0' $meta
  Udp 'pin meta sendto' '0.0.0.0' $meta -NoConnect
  Udp 'bind meta address' '198.18.0.1' 0
  Udp 'bind meta address + pin' '198.18.0.1' $meta
  Tcp 'unpinned' '0.0.0.0' 0
  Tcp 'pin eth' '0.0.0.0' $eth
  Tcp 'pin meta' '0.0.0.0' $meta
  Tcp 'bind meta address' '198.18.0.1' 0
  Tcp 'bind meta address + pin' '198.18.0.1' $meta
  $hits = Select-String -Path (Join-Path $root 'clash.log') -Pattern '198\.18\.0\.1:(\d+)' -AllMatches |
    ForEach-Object { $_.Matches } | ForEach-Object { [int]$_.Groups[1].Value }
  foreach ($label in $script:ports.Keys) {
    $port = $script:ports[$label]
    $line = "PATH $phase [$label] port=$port seenByClash=$($hits -contains $port)"
    if ($script:pfRunning) {
      $records = (& $pf --data-dir $data connections --limit 1000 | Out-String | ConvertFrom-Json).records
      $line += " capturedByProxyFilter=$(@($records | Where-Object { $_.src_addr -like "*:$port" }).Count)"
    }
    Write-Host $line
  }
}

Add-Type -Namespace Diag -Name Net -MemberDefinition @"
[DllImport("iphlpapi.dll")] public static extern uint GetBestRoute2(IntPtr luid, uint index, IntPtr src, byte[] dst, uint options, byte[] row, byte[] source);
"@
function Best($dst, $if) {
  $d = [byte[]]::new(28); $d[0] = 2; [System.Net.IPAddress]::Parse($dst).GetAddressBytes().CopyTo($d, 4)
  $row = [byte[]]::new(128); $src = [byte[]]::new(28)
  $rc = [Diag.Net]::GetBestRoute2([IntPtr]::Zero, $if, [IntPtr]::Zero, $d, 0, $row, $src)
  Write-Host "BEST $script:phase dst=$dst asked=$if rc=$rc index=$([BitConverter]::ToUInt32($row, 8)) source=$(($src[4..7]) -join '.')"
}
function Pins($phase, $to) {
  $script:phase = $phase
  $script:ports = [ordered]@{}
  Best $to 0; Best $to $meta; Best $to $eth
  Udp "pin meta $to" '0.0.0.0' $meta $to
  Tcp "pin meta $to" '0.0.0.0' $meta $to
  $hits = Select-String -Path (Join-Path $root 'clash.log') -Pattern '198\.18\.0\.1:(\d+)' -AllMatches |
    ForEach-Object { $_.Matches } | ForEach-Object { [int]$_.Groups[1].Value }
  foreach ($label in $script:ports.Keys) {
    $port = $script:ports[$label]
    $line = "PATH $phase [$label] port=$port seenByClash=$($hits -contains $port)"
    if ($script:pfRunning) {
      $records = (& $pf --data-dir $data connections --limit 1000 | Out-String | ConvertFrom-Json).records
      $line += " capturedByProxyFilter=$(@($records | Where-Object { $_.src_addr -like "*:$port" }).Count)"
    }
    Write-Host $line
  }
}
$gw = (Get-NetRoute -DestinationPrefix '0.0.0.0/0' -InterfaceIndex $eth | Select-Object -First 1).NextHop
Pins 'clash-only' '1.0.0.1'
# The best route for 9.9.9.9 is Ethernet here: does pinning to Meta still win?
New-NetRoute -DestinationPrefix '9.9.9.9/32' -InterfaceIndex $eth -NextHop $gw -PolicyStore ActiveStore | Out-Null
Pins 'clash-only, host route on ethernet' '9.9.9.9'
Remove-NetRoute -DestinationPrefix '9.9.9.9/32' -Confirm:$false

& $pf --data-dir $data engine mode tun | Out-Host
$config = Join-Path $data 'config.toml'
(Get-Content $config -Raw) -replace 'default_action = "Direct"', 'default_action = "Block"' | Set-Content -Encoding ascii $config
$run = Start-Process -PassThru -NoNewWindow $pf -ArgumentList '--data-dir', $data, '--headless', '--run-for', '150' `
  -RedirectStandardOutput (Join-Path $root 'pf.log') -RedirectStandardError (Join-Path $root 'pf.err')
Start-Sleep 6
$script:pfRunning = $true
$ours = (Get-NetAdapter -Name 'ProxyFilter-TUN').ifIndex
Write-Host "ProxyFilter=$ours"
Pins 'both' '1.0.0.1'
netsh interface ipv4 show interfaces $meta | Out-Host
netsh interface ipv4 show interfaces $eth | Out-Host
Set-NetIPInterface -InterfaceIndex $meta -AddressFamily IPv4 -InterfaceMetric 1
Pins 'both, meta metric 1' '1.0.0.1'
Set-NetIPInterface -InterfaceIndex $meta -AddressFamily IPv4 -WeakHostSend Enabled -WeakHostReceive Enabled
Pins 'both, meta weak host' '1.0.0.1'
New-NetRoute -DestinationPrefix '1.0.0.1/32' -InterfaceIndex $meta -NextHop 198.18.0.2 -PolicyStore ActiveStore | Out-Null
Pins 'both, host route on meta' '1.0.0.1'
Remove-NetRoute -DestinationPrefix '1.0.0.1/32' -Confirm:$false
# Same prefix length as ours but a worse metric on the pinned adapter.
New-NetRoute -DestinationPrefix '0.0.0.0/1' -InterfaceIndex $meta -NextHop 198.18.0.2 -RouteMetric 0 -PolicyStore ActiveStore | Out-Null
Pins 'both, /1 on meta' '1.0.0.1'

if (-not $run.HasExited) { $run.WaitForExit(160000) | Out-Null }
Stop-Process -Id $core.Id -Force -ErrorAction SilentlyContinue
