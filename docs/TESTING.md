# 构建、测试与验收

[文档索引](INDEX.md) · [需求编号](REQUIREMENTS.md) · [未完成事项与验收计划](ROADMAP_AND_ISSUES.md)

## 已验基线 `8bb9fda`

Windows 11 Pro 26300 x64，i5-12450H，Rust 1.99.0 MSVC。本地格式、编译、严格 Clippy、`actionlint` 及工作流触发与制品断言通过。默认工作区 140/140、无窗口 133/133、引擎全特性 65/65，测试集有重叠。另验 13 个存储与 PAC 进程场景，包括端口冲突保留原件、旧配置和备份授权。Windows Release 单文件为 15,056,896 字节。

| 本机实测 | 方法和结果 |
| --- | --- |
| 离线规则 | 按下方基准运行一次，9 组 p99 均低于 100 ms。1 万条规则的动作更新、端口重建、查询 p99 分别为 21.37、42.88、1.80 ms。不计磁盘、界面和网络 |
| 回环 CONNECT | 从客户端发起 TCP 到收齐 HTTP 200 响应头，串行 100 次，无预热，均成功。最近秩 p50/p95/p99/最大值为 27.88/50.78/70.29/72.64 ms。默认阻断，仅放行自建回显，重复目标阈值由默认 40 次调为 200 次/5 秒 |
| 窗口与用量 | 96 DPI、1200×780，从创建进程到窗口响应 0.479 秒，重启 0.715 秒，各一次，未清系统缓存。另验 760×540、两种主题、规则和节点保存、端口与 PAC 切换。回显双向各 2,322,432 字节，匿名账本一致 |
| 空闲内存 | 同一 EXE 启动约 2/4/6 秒各读一次 `WorkingSetSize`。桌面为 72.83/72.85/72.98 MiB，无窗口均为 11.54 MiB。这是进程工作集，含可共享页面，不是私有内存 |

**首轮未测** 远程 Actions、Linux/macOS 实际运行（Linux musl 仅无窗口交叉检查）、真实双网卡和第三方客户端互操作、系统剪贴板、高 DPI、多屏、连续切页及私有工作集。以上短样本不能外推到公网或长期负载。启动耗时不代表切页耗时。

## 第二阶段起点补测，2026-12-13

`2951a14` 相对 `8bb9fda` 只有文档变动。离线 `cargo metadata --locked --no-deps` 通过。复用原 Windows Release，SHA-256 为 `389F0A9F161A63A68036CDFD557A1C99C3800D9909D351EC122D11B7E4333252`。未把这一轮复测计作改版后的构建与验收。

Windows 11 26300、96 DPI、深色 1200×780，使用独立目录、无节点或规则的 `Block` 配置，无客户端。先预热 6 次，再在总览与连接之间往返，每页各 20 次。从发出操作起，用 `PrintWindow` 采集测试窗口，直到目标标题和正文固定区域同时可确认。40 次都在首次采集确认，按最近秩取分位数。

| 共 40 次的序列 | p50 | p95 | 最大值 |
| --- | --- | --- | --- |
| 热切页到首次确认绘制 | 20.89 ms | 28.89 ms | 35.41 ms |
| 另测同窗静态采集开销 | 14.35 ms | 22.00 ms | 25.00 ms |

切页数据含采集开销，两组不相减，不代表纯渲染或物理屏幕延迟。切页后静置 2/4/6 秒，`EX2` 工作集为 68.84/68.93/68.83 MiB，私有工作集为 18.86/18.95/18.85 MiB。单机单轮，无持续流量或编辑负载。改版后需用相同条件复验，并另测保存、大规则集和持续流量。

## 手动运行 GitHub Actions

[工作流定义](../.github/workflows/ci.yml)只监听 `workflow_dispatch`。推送、PR、打标签均不会触发。工作流位于默认分支且操作者有运行权限时，打开 **Actions → ProxyFiterGUI → Run workflow**，选好分支后必须从下面两种 `mode` 中选择一种。

| 模式 | 检查 | 下载内容 |
| --- | --- | --- |
| `test`（默认） | Ubuntu、macOS、Windows 的无窗口测试和引擎特性检查。Windows 桌面格式、Clippy、工作区测试 | 不打包，无制品 |
| `build` | 先执行相同检查。全部通过才构建 Windows x64 Release | 在本次运行的 **Artifacts** 下载 `proxyfiter-windows-x64-release`，解压后只有 `proxyfiter.exe` |

仓库内容权限只读，不创建 GitHub Release。同一分支和模式重复分派可能取消前次运行。改工作流时用 `actionlint` 验证，并检查事件、选项、任务依赖和上传路径。静态检查不代表远程运行已成功。

## 本地命令

在仓库根目录执行。使用当前 Rust stable 和随仓库提交的锁文件。Windows 桌面需 MSVC C++ 构建工具、Windows SDK、`rustfmt` 和 `clippy`。首次构建要下载依赖，发行构建比增量检查耗时长。

```powershell
# 记录验证环境
rustc -Vv
cargo -V
git rev-parse HEAD

# 无窗口测试。Linux、macOS 也执行这一组
cargo test --locked --workspace --no-default-features
cargo check --locked -p proxyfiter-engine --no-default-features
cargo check --locked -p proxyfiter-engine --all-targets --all-features

# Windows 默认桌面构建
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --release -p proxyfiter --bin proxyfiter
```

局部修改可先执行 `cargo test --locked -p proxyfiter-core -p proxyfiter-engine`。上面的 `cargo check` 只做编译检查。复现全特性引擎测试用 `cargo test --locked -p proxyfiter-engine --all-features`，不安装或启动驱动。`--no-default-features` 省去 GPUI 编译，不等于已验证各平台的桌面窗口。

[TCP 集成测试](../crates/proxyfiter-engine/tests/mixed_tcp.rs)和 [UDP 集成测试](../crates/proxyfiter-engine/tests/udp_associate.rs)使用本地回环端点。可单独执行 `cargo test --locked -p proxyfiter-engine --test mixed_tcp --test udp_associate`，检查握手、转发、DNS、防环、规则切换、用量与释放。测试不会验证真实公网代理的兼容性。

## 规则预览与 100 毫秒目标

```powershell
# 内置示例应命中 Block 并显示 hits=unchanged，不需要代理、网络或本地配置
cargo run --locked -p proxyfiter-core --example rule_preview
# 自定义试算需要一份本地 TOML 或 JSON 配置，最后一个参数是已知目标 IP
cargo run --locked -p proxyfiter-core --example rule_preview -- profile.toml editor.exe files.example.org 443 tcp 192.0.2.5
# 输出微秒。有任一组 p99 超过 100 ms 则 --check 返回失败
cargo run --locked --release -p proxyfiter-core --example rule_bench -- --check
```

[预览](../crates/proxyfiter-core/examples/rule_preview.rs)使用传入的进程名或路径。`-` 表示未知。协议可选 `tcp`、`udp`、`quic`。预览不查询 DNS，也不证明出口可用。[基准](../crates/proxyfiter-core/examples/rule_bench.rs)对 100、1,000、10,000 条规则分别测量。每组预热后各执行 100 次单动作修改和端口修改重建，再执行 2,000 次查询（80% 命中）。记录每组 p50、p95、p99、最大值和环境。单写后单读，不计输入复制、配置解析、磁盘、UI 或网络时间。测试结果不代表端到端延迟保证。

## 隔离运行

用独立目录，勿复用个人配置。以下示例让系统选一个回环端口并在写入配置前释放。若端口随后被占用，程序应报错，换新目录和端口重试。不要终止占用者。测试默认动作设为 `Block`，不需要公网连接或修改系统网络。

```powershell
$exe = (Resolve-Path .\target\release\proxyfiter.exe).Path
$dir = Join-Path $env:TEMP ("proxyfiter-check-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null
$reservation = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$reservation.Start()
try { $port = $reservation.LocalEndpoint.Port } finally { $reservation.Stop() }
@"
schema_version = 3
mixed_listen_addr = "127.0.0.1:$port"
default_action = "Block"
"@ | Set-Content -LiteralPath (Join-Path $dir 'config.toml') -Encoding ascii
$run = Start-Process -FilePath $exe -ArgumentList "--headless --data-dir `"$dir`" --run-for 3" -Wait -PassThru
if ($run.ExitCode -ne 0) { throw "启动或退出失败，退出码为 $($run.ExitCode)" }
```

桌面构建用 `--headless` 跳过窗口。`--run-for` 只适用于无窗口模式，接受 1–86400 整秒。正常退出后可用同一目录做桌面验收。不要让多个实例同时写入同一目录。

```powershell
$app = Start-Process -FilePath $exe -ArgumentList "--data-dir `"$dir`"" -PassThru
# 窗口显示后，按需读取当前工作集与文件字节数
(Get-Process -Id $app.Id).WorkingSet64
(Get-Item -LiteralPath $exe).Length
```

## 验收记录

| 需求 | 重点及判定 |
| --- | --- |
| R1、R3、R4 | 检查端口冲突、重复启停、分帧与合帧、上游拒绝、自连、重复 DNS、UDP 控制连接断开。被拒绝时目标不得收到被拦截的有效负载 |
| R2、R9 | 核对优先级、进程路径、域名标签边界与 CIDR。用新请求确认更新，不以旧连接或纯预览代替真实命中 |
| R5 | Windows 先验证本地 PID/路径和回环套接字。双物理网卡的出口、断网与恢复需授权的独立测试环境 |
| R6、R7 | 核对已知字节数与重启后账本。分别用旧版本、损坏文件、未知字段和冲突端口复测。检查失败启动和空闲退出不改写用量账本或备份。PPX 和 YAML 既测等价往返，也测拒绝不支持的语义 |
| R8 | 检查窗口、浅深色、小尺寸、表单和错误提示，确认未启多个后台服务。记录系统版本、分辨率、显示缩放、负载和测量时点。工作集不是私有内存 |
| R10 | 区分本地静态检查与手动远程结果。仅在有授权的 `build` 运行后核对下载内容 |
| R11 | 在同一回环端口依次测试 Mixed、手动 PAC、Mixed。只有手动 PAC 返回脚本，普通代理转发在两个模式都可用。未授权旧配置和从备份恢复的 PAC 配置均须重新确认 |

### 本机 PAC 检查

在以上隔离窗口中，按[手动 PAC 步骤](ENGINES_AND_ROUTING.md)启用，保留示例的回环地址与端口。相关[回环测试](../crates/proxyfiter-engine/tests/mixed_tcp/manual_pac.rs)也覆盖默认模式与手动模式的区别。在同一 PowerShell 7 窗口用以下命令读取该实例的脚本，不修改系统代理。

```powershell
$pac = Invoke-WebRequest -Uri "http://127.0.0.1:$port/proxy.pac" -TimeoutSec 5 -MaximumRedirection 0
$pac.StatusCode
$pac.Headers['Content-Type']
$pac.Headers['Cache-Control']
[Text.Encoding]::UTF8.GetString($pac.RawContentStream.ToArray())
```

期望状态 `200`，类型为 `application/x-ns-proxy-autoconfig`、缓存策略为 `no-store`。脚本只返回当前本机 SOCKS5 地址，不含 `DIRECT` 或上游凭据。切回 Mixed 后重复请求应失败。测试只证明 URL 提供脚本，客户端读取、缓存与实际采用需要另外验证。

每次记录提交号、系统与工具链、命令或手工场景、预期、实际结果，以及失败或未测原因。测试日志和截图需脱敏。

## 规则页与配置档案改版验证记录

基线：`81d569b`（main）+ 已并入的 `d240e80`（来自分支 `desktop-redesign-phase2`，规则页「列表筛选/原规则不在本页」）+ 工作区未提交改动；HEAD `d8b99be556cf81fe9aa2fdb84a1078a50f439e68`（Cascade snapshot，与 `81d569b` 内容一致）。

环境：Windows 11 Pro 10.0.26300（与第二阶段起点补测同机）；rustc 1.99.0 (b940084d7 2026-09-28) x86_64-pc-windows-msvc，LLVM 23.1.1；cargo 1.99.0。以下命令均加 `--locked --offline`。

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo check --workspace --all-targets` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 警告 |
| `cargo test --workspace` | 345 通过 / 0 失败（proxyfiter 182、core 85、engine lib 48、mixed_tcp 17、udp_associate 9、udp_limits 4） |
| `cargo test --workspace --no-default-features` | 204 通过 / 0 失败（proxyfiter 41、core 85、engine 48 + 17 + 9 + 4） |
| `cargo check -p proxyfiter-engine --no-default-features` | 通过 |
| `cargo check -p proxyfiter-engine --all-targets --all-features` | 通过 |
| `cargo test -p proxyfiter-engine --all-features` | 78 通过 / 0 失败 |
| `cargo build -p proxyfiter`（debug） | 通过，**未运行产物** |
| `cargo run -p proxyfiter-core --example rule_preview` | 输出 `hits=unchanged` |

`rule_bench --check`（release，单线程，先更新后查询，查询命中率 80%，单位 µs；不计磁盘、界面与网络；样本 action、rebuild 各 100 次、lookup 2,000 次）：

| 规则数 | 项 | p50 | p95 | p99 | 最大值 | p99 ≤ 100 ms |
| --- | --- | --- | --- | --- | --- | --- |
| 100 | action | 15.100 | 18.600 | 26.500 | 178.400 | 是 |
| 100 | rebuild | 46.300 | 80.900 | 127.400 | 155.900 | 是 |
| 100 | lookup | 0.500 | 0.700 | 0.800 | 0.900 | 是 |
| 1000 | action | 172.400 | 296.400 | 389.900 | 413.200 | 是 |
| 1000 | rebuild | 569.100 | 932.300 | 1006.100 | 1200.700 | 是 |
| 1000 | lookup | 2.100 | 4.700 | 5.700 | 20.100 | 是 |
| 10000 | action | 2701.400 | 3602.000 | 3802.800 | 3839.100 | 是 |
| 10000 | rebuild | 10770.300 | 18366.300 | 25058.100 | 30741.500 | 是 |
| 10000 | lookup | 29.400 | 65.300 | 145.300 | 298.600 | 是 |

9 组 p99 均低于 100 ms。与既有基线（1 万条规则 p99：动作更新 21.37 ms、端口重建 42.88 ms、查询 1.80 ms）相比本次更低；两者为不同次运行、不同提交，只作量级参照，不代表确定的提升比例。

### 未执行项

- **没有启动桌面程序做任何实窗验证**（用户明确要求不要启动）。四种排版样式、快捷栏下拉、编辑器、三种选择器、模板菜单、档案页、行点击/双击/键盘交互、浅深主题与两种窗口尺寸全部**未实窗验证**，须按[规则页与配置档案验收清单](RULES_PAGE.md#验收清单)人工确认。
- 未验证：真实双网卡出口、第三方客户端互操作、高 DPI、多屏。

启动独立实例（不要使用个人配置目录）：

```powershell
cargo run -p proxyfiter -- --data-dir <独立临时目录>
```
