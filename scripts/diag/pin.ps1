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

& $pf --data-dir $data engine mode tun | Out-Host
$run = Start-Process -PassThru -NoNewWindow $pf -ArgumentList '--data-dir', $data, '--headless', '--run-for', '60' `
  -RedirectStandardOutput (Join-Path $root 'pf.log') -RedirectStandardError (Join-Path $root 'pf.err')
Start-Sleep 6
$ours = (Get-NetAdapter -Name 'ProxyFilter-TUN').ifIndex
Write-Host "ProxyFilter=$ours"

function Query {
  $name = 'example.org'.Split('.')
  $q = [System.Collections.Generic.List[byte]]::new()
  $q.AddRange([byte[]](0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0))
  foreach ($label in $name) { $q.Add($label.Length); $q.AddRange([Text.Encoding]::ASCII.GetBytes($label)) }
  $q.AddRange([byte[]](0, 0, 1, 0, 1))
  , $q.ToArray()
}
$sent = @{}
function Send($label, $bind, $if, [switch]$NoConnect, [switch]$PinLate) {
  $s = [System.Net.Sockets.Socket]::new('InterNetwork', 'Dgram', 'Udp')
  $s.ReceiveTimeout = 2000
  $s.Bind([System.Net.IPEndPoint]::new([System.Net.IPAddress]::Parse($bind), 0))
  $pin = { if ($if) { $s.SetSocketOption('IP', [System.Net.Sockets.SocketOptionName]31, [System.Net.IPAddress]::HostToNetworkOrder([int]$if)) } }
  $to = [System.Net.IPEndPoint]::new([System.Net.IPAddress]::Parse('8.8.8.8'), 53)
  try {
    if (-not $PinLate) { & $pin }
    if (-not $NoConnect) { $s.Connect($to) }
    if ($PinLate) { & $pin }
    $local = $s.LocalEndPoint.ToString()
    if ($NoConnect) { [void]$s.SendTo((Query), $to); $local = $s.LocalEndPoint.ToString() } else { [void]$s.Send((Query)) }
    $buf = [byte[]]::new(512)
    try { $n = $s.Receive($buf); $answer = "answer $n bytes" } catch { $answer = 'no answer' }
    $port = ([System.Net.IPEndPoint]$s.LocalEndPoint).Port
    $sent[$label] = $port
    Write-Host "SEND [$label] local=$local port=$port $answer"
  } catch { Write-Host "SEND [$label] failed: $($_.Exception.Message)" }
  $s.Dispose()
}
Send 'unpinned' '0.0.0.0' 0
Send 'eth connect' '0.0.0.0' $eth
Send 'meta connect' '0.0.0.0' $meta
Send 'meta sendto' '0.0.0.0' $meta -NoConnect
Send 'meta connect then pin' '0.0.0.0' $meta -PinLate
Send 'meta bound to its address' '198.18.0.1' $meta
Send 'meta bound, sendto' '198.18.0.1' $meta -NoConnect
Send 'meta address only' '198.18.0.1' 0
Start-Sleep 2
$json = & $pf --data-dir $data connections --limit 500 | Out-String
$records = ($json | ConvertFrom-Json).records
foreach ($label in $sent.Keys) {
  $port = $sent[$label]
  $seen = @($records | Where-Object { $_.src_addr -like "*:$port" })
  $inClash = @(Select-String -Path (Join-Path $root 'clash.log') -Pattern ":$port\b").Count
  Write-Host "PATH [$label] port=$port capturedByProxyFilter=$($seen.Count) $($seen[0].src_addr) linesInClash=$inClash"
}
$records | Group-Object process_name, protocol, dst_ip, dst_port | ForEach-Object { '{0,4}  {1}' -f $_.Count, $_.Name } | Out-Host
if (-not $run.HasExited) { $run.WaitForExit(70000) | Out-Null }
Stop-Process -Id $core.Id -Force -ErrorAction SilentlyContinue
