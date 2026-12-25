# Windows WFP 内核重定向驱动（proxyfilter_redirect.sys）

这是“WFP 内核重定向”引擎用的内核驱动。它在 Windows 自带的 WFP（Windows 筛选平台）里挂一个
连接重定向 callout，把普通程序发出的 TCP 连接改送到 ProxyFilter 的回环监听，ProxyFilter 再按
连接所属的程序执行规则。不注入任何程序，不建虚拟网卡，不改系统代理。

> 状态：源码、INF、工程和打包脚本已写好，但还没有在真机上编译和运行过。正式发给别人用之前，
> 必须先按下面的步骤在测试机上编译、加载、跑通。

## 工作方式

1. 应用启动引擎时，用户态（`crates/proxyfilter-engine/src/redirect/wfp_redirect/`）先在回环地址
   `127.0.0.1` 和 `::1` 上各开一个随机端口，然后：
   - 用服务管理器注册并启动按需启动的内核服务 `ProxyFilterRedirect`（驱动文件从程序目录的
     `drivers\amd64\proxyfilter_redirect.sys` 或 `drivers\arm64\...` 找）；
   - 打开设备 `\\.\ProxyFilterRedirect`（只有 SYSTEM 和管理员能打开），发 `IOCTL_START`
     告诉驱动两个端口。驱动把发起请求的进程记为“代理进程”。
2. 驱动在 `FWPM_LAYER_ALE_CONNECT_REDIRECT_V4/V6` 上为 TCP 注册 callout 和过滤器，
   这些对象都放在一个**动态 WFP 会话**里：会话一关，过滤器就由系统自动删除。
3. 每个新 TCP 连接到达时，驱动跳过以下连接，其余的改送到回环端口：
   - 代理进程自己发出的连接（防止回环）；
   - PID 小于等于 4 的系统连接；
   - 已经被本驱动或别的驱动重定向过的连接；
   - 目标是本机、回环、链路本地或组播地址的连接。
4. 重定向时驱动附上一段 32 字节的上下文（原目标地址、端口和发起进程 PID，格式见
   `driver/shared.h`）。ProxyFilter 接受连接后用
   `WSAIoctl(SIO_QUERY_WFP_CONNECTION_REDIRECT_CONTEXT)` 取回这段上下文，按 PID 找到程序，
   再按规则直连、走代理或拦截。
5. 停止引擎时发 `IOCTL_STOP` 并关闭设备句柄。应用即使崩溃，句柄被系统关闭时驱动也会停掉
   重定向并关闭 WFP 会话，不会留下断网的规则。

## 限制

- 只管 TCP。UDP（包括 QUIC 和 DNS）照常直连，不经过本引擎。
- 驱动启用了 `POOL_ZERO_DOWN_LEVEL_SUPPORT`、`ExInitializeDriverRuntime(DrvRtPoolNxOptIn)` 与 `ExAllocatePoolZero(NonPagedPoolNx, ...)`，以兼容早于 Windows 10 2004 的系统；实际运行仍需在目标系统版本上验证。
- 需要管理员权限运行 ProxyFilter。
- 驱动必须有微软签名才能在正常开机的电脑上加载（见下文）。在开了“内存完整性”（HVCI）
  的电脑上，驱动还必须通过 HVCI 兼容检查；本驱动没有用可执行的非分页内存，按设计是兼容的，
  但仍需在开启 HVCI 的真机上确认。
- 部分反作弊软件不允许别的驱动重定向游戏连接；遇到这种情况请把游戏设为直连或停用本引擎。

## 编译

需要：

- Visual Studio 2022，安装“使用 C++ 的桌面开发”；
- 与之匹配的 Windows SDK 和 Windows Driver Kit（WDK）。

在“Developer PowerShell for VS 2022”里：

```powershell
cd windows\wfp-redirect
.\build.ps1
```

产物在 `build\x64\proxyfilter_redirect\` 和 `build\ARM64\proxyfilter_redirect\`，每个目录里有
`proxyfilter_redirect.sys`、`proxyfilter_redirect.inf` 和 WDK 生成的测试签名。

把对应架构的 `.sys` 复制到 ProxyFilter 程序目录的 `drivers\amd64\` 或 `drivers\arm64\` 里，
引擎页就会显示这个引擎可用。

## 在测试机上试用（测试签名）

只在专门的测试机或虚拟机上这样做，不要在日常使用的电脑上开测试签名。

1. 以管理员身份打开命令提示符，执行 `bcdedit /set testsigning on`，然后重启。
   开了安全启动（Secure Boot）的电脑需要先在固件设置里关掉安全启动才能开测试签名。
2. 按上一节把测试签名的 `.sys` 放进 `drivers\amd64\`。
3. 以管理员身份运行 ProxyFilter，在引擎页选“WFP 内核重定向”并启动。
4. 测试完以后：
   ```bat
   sc stop ProxyFilterRedirect
   sc delete ProxyFilterRedirect
   bcdedit /set testsigning off
   ```
   然后重启。

建议在测试机上至少确认这些情况：

- 浏览器访问 HTTP 和 HTTPS 网站正常，规则里设为代理的程序确实走代理；
- 规则里设为拦截的程序连不上；
- IPv6 网站（如果网络支持 IPv6）正常；
- 停止引擎后所有程序立即恢复直连；
- 在引擎运行时强制结束 ProxyFilter，网络能马上恢复；
- 开启“内存完整性”后驱动仍能加载；
- 用 Driver Verifier（`verifier /standard /driver proxyfilter_redirect.sys`）跑一段时间没有蓝屏。

## 正式签名（发给别人用）

Windows 10 1607 以后，正常开机的电脑只加载由微软签过名的内核驱动。做法是“认证签名”
（attestation signing）：

1. 准备一张 **EV 代码签名证书**（向 DigiCert、Sectigo 等证书机构购买，需要公司或个体工商户
   主体，证书放在硬件令牌里）。
2. 用这张证书注册 **Microsoft Partner Center 的硬件开发者计划**（Windows Hardware Dev Center）。
3. 打包并用 EV 证书签名 CAB：
   ```powershell
   .\build.ps1 -Cab -EvThumbprint <证书的 SHA1 指纹>
   ```
4. 在 Partner Center 的“硬件 → 提交新硬件”里上传 `build\proxyfilter_redirect.cab`，
   选择要签名的架构（x64、ARM64），提交。
5. 审核通过后下载微软签过名的包，把里面的 `.sys` 放进 ProxyFilter 发布包的
   `drivers\amd64\` 和 `drivers\arm64\`。

认证签名的驱动可以在 Windows 10 和 11 的正常电脑上加载，但不能在 Windows Server 上用；
要支持 Server 需要走 HLK 测试后的 WHQL 签名。

注意：2026 年 4 月起的 [Windows 驱动策略](https://support.microsoft.com/en-us/windows/hardware/drivers/the-windows-driver-policy)
默认只信任经 WHCP 认证签名的驱动（以及名单内的旧交叉签名驱动），官方说明没有写认证签名以后是否照常可用。
要长期发给别人用，按 WHCP（HLK 测试）签名更稳妥。

### 现成的开源驱动能不能直接用（2026-12 调查）

没有找到可以直接替换本驱动、已签名、许可又和本项目 MIT 相容的现成驱动：

| 项目 | 情况 |
|---|---|
| [Mullvad win-split-tunnel](https://github.com/mullvad/win-split-tunnel) | GPL-3.0；只把指定程序移出 VPN 网卡，不会把连接转给代理 |
| [Portmaster 内核驱动](https://github.com/safing/portmaster) | GPL-3.0；和它自己的用户态协议绑定 |
| [OpenFlowGate](https://github.com/potafree/openflowgate) | GPL-3.0；还没有签名好的发布文件，只能在测试签名模式下跑 |
| [Windows Packet Filter](https://www.ntkernel.com/windows-packet-filter/licensing/) | 驱动已签名，随产品分发需要购买商业授权 |

现在想要按程序透明代理，用 WinDivert 引擎（驱动带微软签名）。

## 卸载

ProxyFilter 停止引擎时只停止重定向，不删除服务。完全卸载：

```bat
sc stop ProxyFilterRedirect
sc delete ProxyFilterRedirect
```

然后删除程序目录里的 `drivers\amd64\proxyfilter_redirect.sys` 或 `drivers\arm64\...`。

## 文件说明

| 文件 | 作用 |
| --- | --- |
| `driver/driver.c` | 驱动入口、设备对象、IOCTL 和句柄清理 |
| `driver/callout.c` | WFP 动态会话、callout 和过滤器的注册，重定向逻辑 |
| `driver/shared.h` | 与 Rust 用户态共用的 IOCTL 和上下文格式 |
| `proxyfilter_redirect.inf` | 安装信息（x64、ARM64） |
| `proxyfilter_redirect.vcxproj` | WDK 工程 |
| `build.ps1` | 编译、打 CAB 包和可选的 EV 签名 |
