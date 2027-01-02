# macOS Network Extension 透明代理

这一目录是“Network Extension 透明代理”引擎在 macOS 上需要的系统扩展和启动器源码，以及打包、签名、公证脚本。Rust 一侧在 `crates/proxyfilter-engine/src/redirect/ne*`。

## 工作方式

```
App 的 TCP / UDP 连接
   │  （系统把连接交给扩展，并附上发起它的 App 的身份）
   ▼
ProxyFilterProxy 系统扩展（NETransparentProxyProvider，本目录 Extension/）
   │  每条连接开一条到 127.0.0.1:<桥接端口> 的 TCP，先发一个带口令、PID、程序路径和原目的地的头
   ▼
ProxyFilter 桥接（Rust，redirect/ne/bridge.rs）
   │  按规则决定直连、走代理还是拦截，和其它重定向引擎共用同一套规则代码
   ▼
目的服务器 / 代理节点
```

- 不注入任何 App，不改防火墙、路由表和系统代理。
- 程序归属由系统直接给出（审计令牌），比按端口反查更准。
- ProxyFilter 自己的连接（按 PID 识别）和回环地址不经过扩展，所以不会绕圈。
- 桥接口令每次启动随机生成，经标准输入交给启动器，不出现在命令行里。
- `ProxyFilterApp ne start` 只接受本 App 里的 `proxyfilter` 调用（签名版本还要求同一开发者团队），扩展启动时对发起方再核对一次，别的本机程序不能借它把流量接走。这两项核对没有在签名环境里实测过。
- 停止引擎时只停止代理配置，扩展保留，下次启动不用再批准；`ProxyFilterApp ne uninstall` 会连扩展一起卸载。

协议格式写在 `Extension/Wire.swift` 和 `redirect/ne/wire.rs` 的开头，两边必须一致。

## App 包结构

```
ProxyFilterGUI.app/Contents/
  Info.plist                      CFBundleExecutable = ProxyFilterApp
  embedded.provisionprofile
  MacOS/ProxyFilterApp            Swift 启动器（App/）：不带参数时启动 GUI，带 ne 子命令时管理扩展
  MacOS/proxyfilter               Rust GUI
  Library/SystemExtensions/<App ID>.proxy.systemextension
```

激活系统扩展和保存代理配置都必须由 App 的主程序发起，所以 Rust GUI 通过调用同目录的 `ProxyFilterApp ne start|stop|status` 来完成。启动器名字不能叫 `ProxyFilter`，因为 macOS 默认不区分大小写，会和 `proxyfilter` 冲突。

## 需要准备的东西（只能由你本人完成）

1. **Apple Developer Program 会员**（个人或公司账号）。
2. 在开发者网站给两个 Bundle ID 开通能力：
   - App：`com.proxyfiltergui.desktop`（定义在 `installer/unix/identifiers.sh`，要换成你自己的就用 `PF_APP_ID` 指定），勾选 **System Extension** 和 **Network Extensions**。
   - 扩展：`<App ID>.proxy`，勾选 **Network Extensions**。
3. 两个 **Developer ID** 类型的描述文件（provisioning profile），一个给 App，一个给扩展，Network Extension 选 `app-proxy-provider-systemextension`。
4. 钥匙串里的 **Developer ID Application** 证书。
5. 公证用的 notarytool 钥匙串配置：`xcrun notarytool store-credentials <名字> --apple-id ... --team-id ...`。

在 Mac App Store 外分发带 Network Extension 的 App，苹果要求用 Developer ID 签名并公证；这些操作要用你的开发者账号，涉及接受苹果的协议，所以只能由你来做。

## 构建

完整构建需要 macOS、带 macOS SDK 和 Metal 工具链的 Xcode、Rust 的 `aarch64-apple-darwin` 和 `x86_64-apple-darwin` 目标。产品版本 `0.01` 与构建号 `0.0.1` 默认来自工作区。启动器和扩展都需要 `com.apple.developer.networking.networkextension`，值包含 `app-proxy-provider-systemextension`。普通桌面包不包含该扩展。

在仓库根目录运行 `bash scripts/check-macos-ne.sh` 可以离线核对权限、版本、协议常量和超时预算。Mac 上另运行 `bash macos/NetworkExtension/build.sh --check`，用两个架构分别检查启动器、扩展的 Swift 类型，并在临时目录编译运行当前架构的协议测试。两条命令都不生成应用包，不激活系统扩展。`--check` 不能与签名或公证参数合用。

控制端启动上限为 210 秒，状态查询上限 4 秒，停止上限 15 秒。桥接线程约每 5 秒检查一次状态，短暂查询失败时显示降级并保留回环桥，后续探测成功可以恢复。帧长度、端点、程序路径按原始字节校验，越界时拒绝，避免截短后指向其他目标。

```bash
# 仅验证两种目标和本机协议样本，不生成应用包
bash macos/NetworkExtension/build.sh --check

# 显式构建未签名的应用包，扩展不能加载
macos/NetworkExtension/build.sh

# 签名
export PF_TEAM_ID=ABCDE12345
export PF_SIGN_IDENTITY="Developer ID Application: Your Name (ABCDE12345)"
export PF_APP_PROFILE=~/profiles/ProxyFilter_App.provisionprofile
export PF_EXT_PROFILE=~/profiles/ProxyFilter_Proxy.provisionprofile
macos/NetworkExtension/build.sh --sign

# 签名并公证
export PF_NOTARY_PROFILE=proxyfilter-notary
macos/NetworkExtension/build.sh --sign --notarize
```

产物在 `target/macos/ProxyFilterGUI.app`。

## 第一次使用

1. 把 `ProxyFilterGUI.app` 拷到 `/应用程序`（系统扩展只能从这里安装）。
2. 打开 App，在引擎页选“Network Extension 透明代理”并启动。
3. 系统提示“系统扩展已阻止”时，打开“系统设置 → 隐私与安全性”，点允许。批准后启动会自动继续（最多等 3 分钟）。
4. 系统询问“ProxyFilter 想添加代理配置”时点允许。

之后可以在“系统设置 → 网络 → 过滤器与代理”（或 VPN 与过滤器）里看到 ProxyFilter，也可以在那里手动关掉。

## 排查

- 扩展日志：打开“控制台”，搜索子系统 `proxyfilter.ne`。
- `systemextensionsctl list` 查看扩展状态；开发时可以 `systemextensionsctl developer on` 后从任意位置加载未公证的扩展（需要先关闭 SIP 的相应部分，仅限测试机）。
- `"/Applications/ProxyFilterGUI.app/Contents/MacOS/ProxyFilterApp" ne status` 查看代理是否连接。
- 卸载：`"/Applications/ProxyFilterGUI.app/Contents/MacOS/ProxyFilterApp" ne uninstall`。

## 已知限制

- 应用按域名连接时（例如用 `NWConnection` 连主机名），扩展拿到的是主机名，由 ProxyFilter 解析后再按 IP 规则判断。
- TCP 连接会先在 App 一侧建立，再由桥接决定；被规则拦截的连接表现为连上后立即被重置，而不是连接被拒绝。
- 这部分代码还没有在真机上跑过（构建环境没有 Mac），所以引擎标为“实验”。Rust 桥接的协议、口令校验、TCP/UDP 转发和拦截都有自动测试。
