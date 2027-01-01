# 下载与安装 / Download and install

[中文](#中文) · [English](#english)

## 中文

版本发布在 [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases)。当前正式版是 [`v0.02`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.02)。每个版本都有 `SHA256SUMS.txt`，下载后请核对校验值。目前所有安装包都**没有签名**，第一次打开时系统会拦一下，下面写了每个系统怎么放行。

### 直接下载

<!-- dl:direct:zh-CN -->

| 系统 | 一般下载这个 | 其他格式（免安装等） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64），Win7–8.1 自动装网页版 | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.exe) |
| Windows 7 64 位（安装版自带浏览器） | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.exe) |
| Windows 7 32 位（安装版自带浏览器） | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.exe) |
| macOS Apple 芯片 | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable.zip) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable.zip) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable.tar.gz) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable.tar.gz) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable) |

校验文件：[SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/SHA256SUMS.txt)。全部文件也在 [v0.02 发布页](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.02)。Windows 7 便携版仍需要本机有 Chrome 或 Edge。

<!-- dl:end -->

### 中国大陆 GitHub 代理镜像下载

<!-- dl:mirror:zh-CN -->

直连 GitHub 较慢或打不开时用这张表，点链接直接下载。默认走 `gh-proxy.com`；主安装包打不开就点下面的备用 2（`gh-proxy.org`）、3（`ghproxy.net`）、4（`ghfast.top`），其他格式打不开就把链接开头的域名换成这几个之一。这些是第三方代理，下载后请务必对照 GitHub 的 [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/SHA256SUMS.txt) 核对校验值。

| 系统 | 一般下载这个 | 其他格式（免安装等） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64），Win7–8.1 自动装网页版 | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.exe) |
| Windows 7 64 位（安装版自带浏览器） | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.exe) |
| Windows 7 32 位（安装版自带浏览器） | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.exe) |
| macOS Apple 芯片 | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable.zip) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable.zip) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable.tar.gz) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable.tar.gz) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable) |

<!-- dl:end -->

通用安装包 `windows-setup.exe` 支持 Windows 7 及以后，32 位系统也用它或带浏览器的 `windows7-x86-setup.exe`。

### 先选对架构

| 系统 | 怎么看 | 选哪个 |
| --- | --- | --- |
| macOS | 左上角苹果菜单 → 关于本机。写“芯片 Apple M…”是 Apple Silicon；写“处理器 Intel…”是 Intel | Apple Silicon 选 `macos-arm64`，Intel 选 `macos-x64` |
| Windows | 安装版不用看；便携版看“设置 → 系统 → 关于 → 系统类型” | 安装版 `windows-setup.exe` 会自己识别；便携版选 `windows-x64` 或 `windows-arm64`，Windows 7/8/8.1 和 32 位选 `windows7-x64` 或 `windows7-x86` |
| Linux | 终端执行 `uname -m` | `x86_64` 选 `linux-x64`，`aarch64` 选 `linux-arm64` |

### 系统要求与旧电脑

同一个 `windows-setup.exe` 装在任何 Windows 7 及以后的电脑上，按系统自动决定装什么：

| 电脑 | 装上的是 |
| --- | --- |
| Windows 10 1803 及以后、Windows 11（x64 或 ARM64） | 图形界面版 |
| Windows 7 SP1、8、8.1、更早的 Windows 10、32 位 Windows | 网页界面版：同一套界面，在 Chrome 或 Edge 的独立窗口里打开 |
| Windows XP、Vista | 装不了，会提示 |

原生窗口依赖 Windows 10 1803 才有的系统组件（`IDXGIFactory6`），更早的系统自动改用网页界面版。需要先装 Chrome 或 Edge（Windows 7、8.1 最高到 109 版）。说明见安装目录里的 `README-windows7.txt`。它检查过导入表，并在 Wine 的 Windows 7 模式下用 Chromium 109 试过界面；**还没有在真实的 Windows 7、8.1 电脑上验证过**。Windows 7 需要 SP1 和 SHA-2 签名更新（KB4474419），否则驱动可能无法加载。

**Windows 7 带浏览器的安装包：** 不想另装 Chrome 就下 `windows7-x64-setup.exe`（64 位系统）或 `windows7-x86-setup.exe`（32 位系统），比通用安装包大（约 120–140 MB）。里面的浏览器是 [Supermium](https://github.com/win32ss/supermium) 150.0.7871.323（开源 Chromium，支持 XP/Win7），按固定 SHA-256 打包，只用来显示本程序界面，只能访问本机（界面里的外部链接打不开），不会自动更新，换版本要装新的安装包。没有可用显卡时用处理器画界面；浏览器沙箱是关掉的（开着时页面在新版 Windows 上打不开；它只打开本程序自己的页面）。两个安装包在构建机（不是 Windows 7）上实装检查过；**没有在真实的 Windows 7 上验证过**。

显卡需要 Direct3D 10.1 或更高；Windows 10 上没有合适显卡时系统一般会改用软件渲染（按代码判断，未实机验证）。

安装程序启动时会校验自身，下载不完整或文件损坏会弹出 `Installer integrity check has failed`（NSIS 内置提示，只有英文），请重新下载。这只能发现意外损坏，不能防篡改；要确认来源请核对 `SHA256SUMS.txt`。

### macOS

三种文件任选一种，装的都是同一个 `ProxyFilterGUI.app`：

| 文件 | 适合 | 安装方法 |
| --- | --- | --- |
| `ProxyFilterGUI-<版本>-macos-<架构>.dmg` | 大多数人 | 双击打开，把 ProxyFilterGUI 拖到旁边的“应用程序”文件夹，然后推出磁盘映像 |
| `ProxyFilterGUI-<版本>-macos-<架构>.pkg` | 想用安装向导 | 双击，按向导点“继续”，装到“应用程序”文件夹，需要输入一次电脑密码 |
| `ProxyFilterGUI-<版本>-macos-<架构>-portable.zip` | 免安装、放U盘或任意文件夹 | 双击解压，得到 `ProxyFilterGUI.app`，放到任意位置双击运行 |

**第一次打开被拦怎么办（未签名）：**

1. 先正常双击一次 ProxyFilterGUI。系统提示“无法打开”或“无法验证开发者”时点“完成”或“好”。
2. 打开“系统设置 → 隐私与安全性”，往下翻到“已阻止使用 ProxyFilterGUI”，点“仍要打开”，输入电脑密码确认。
3. 再双击一次，在弹窗里点“打开”。以后就不会再问。

macOS 14 及更早版本也可以在“访达”里按住 Control 点 ProxyFilterGUI，选“打开”，再点“打开”。

如果提示“ProxyFilterGUI 已损坏，无法打开”，这是系统给下载来的未签名应用加的隔离标记，不是文件坏了。确认文件来自本项目的 Releases 页面后，在“终端”执行一次（路径按实际位置改）：

```bash
xattr -dr com.apple.quarantine /Applications/ProxyFilterGUI.app
```

`.pkg` 安装包本身被拦时，同样到“隐私与安全性”点“仍要打开”，或者按住 Control 点 `.pkg` 选“打开”。

**覆盖安装：** 直接装新版即可，配置、档案和日志保留。`.pkg` 会先退出正在运行的旧版、删掉旧应用包再写入新的（装较旧的版本也可以，用于回退），已开启的开机服务换成新程序。用 `.dmg` 拖拽覆盖时请先退出程序，在访达里选“替换”；开机服务需要在设置里重新应用一次。

**更新和卸载：** “设置 → 关于”检查更新。放在“应用程序”里的版本下载新 `.pkg` 交给系统向导安装；其他位置的免安装版直接替换程序，下次启动生效。卸载前先在设置里关闭“开机自动启动”，否则开机服务会继续在后台运行；再把 `ProxyFilterGUI.app` 拖到废纸篓；用 `.pkg` 装的还可以在终端执行 `pkgutil --forget com.proxyfiltergui.desktop` 清掉安装记录。配置在 `~/Library/Application Support/ProxyFilterGUI`，需要彻底清除时手动删掉这个文件夹。

### Windows

- **安装版** `windows-setup.exe`：双击安装，按当前用户安装，不需要管理员。首次安装会弹出语言选择框（14 种，含简体和繁体中文），默认选中系统语言，可以改；升级时沿用上次的选择。
- **覆盖安装**：直接运行新版安装包。发现已经装过时只问一件事：升级（沿用原来的安装位置和快捷方式选择，不再走欢迎、许可、组件和目录页）或卸载。升级时它先关闭正在运行的旧版（并还原代理设置），删掉旧版的程序文件，再装新版；`%LOCALAPPDATA%\ProxyFilterGUI` 里的配置、档案和日志不动。换了安装目录时，旧目录里的程序文件、快捷方式和开机启动项一并处理，你自己放进去的文件保留。开了开机服务的话会请求一次管理员权限，把服务换成新程序。卸载页上有一个“同时删除设置和诊断日志”的勾选框，默认不勾，勾上才删除。
- **便携版** `-portable.zip`（Windows 7 版为 `-web-portable.zip`）：解压后运行 `proxyfilter.exe`，不用安装。
- **单文件版** `-portable.exe` / `-web-portable.exe`：下载后直接运行。只有 x64 单文件版内置了驱动；ARM64 和 Windows 7 单文件版不带驱动文件，要用 TUN 或 WinDivert 请用 ZIP 版或安装版。
- 未签名时 SmartScreen 会提示“Windows 已保护你的电脑”，点“更多信息 → 仍要运行”。

### Linux

| 文件 | 安装方法 |
| --- | --- |
| `.deb`（Debian、Ubuntu、Deepin 等） | `sudo apt install ./ProxyFilterGUI-<版本>-linux-<架构>.deb` |
| `.rpm`（Fedora、openSUSE、RHEL 等） | `sudo dnf install ./ProxyFilterGUI-<版本>-linux-<架构>.rpm`，openSUSE 用 `sudo zypper install` |
| `.AppImage`（单文件，免安装） | `chmod +x ProxyFilterGUI-<版本>-linux-<架构>.AppImage` 后双击或在终端运行。系统没有 FUSE 时加 `--appimage-extract-and-run` |
| `-portable.tar.gz`（免安装） | `tar -xzf` 解压后运行目录里的 `./proxyfilter` |

`.deb` 和 `.rpm` 装到 `/opt/proxyfiltergui`，在应用菜单里出现，并在 `/usr/bin/proxyfilter` 放一个链接，命令行可以直接输入 `proxyfilter`。AppImage 和 `.tar.gz` 使用系统自带的图形和字体库，需要 glibc 2.35 或更新（Ubuntu 22.04、Debian 12、Fedora 36 及以后）。Alpine 等 musl 系统不能直接运行这些包，需要从源码构建。

**覆盖安装**：用同样的命令装新版即可，用户目录里的配置和日志保留。安装时会让正在运行的已装版本正常退出（还原它改过的系统设置），重新打开就是新版；已开启的开机服务换成新程序，原来停着的仍然停着。卸载 `.deb` / `.rpm` 会同时移除运行它的开机服务，配置仍保留。

缺 `iproute2`、`nftables` 时，引擎页点“安装”即可，支持 apt、dnf、yum、pacman、zypper、apk、xbps、emerge、eopkg。过程显示在框里的终端中，可整段复制。BusyBox 自带的 `ip` 功能不够，会按缺少 `iproute2` 处理。系统没有 pkexec 且软件不是 root 时，框里给出一行可复制的命令。

卸载或删除程序前先在设置里关闭“开机自动启动”，否则 AppImage 和 `.tar.gz` 版装的开机服务会继续在后台运行。

## English

Releases are on [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases). The current release is [`v0.02`](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.02). Every release includes a `SHA256SUMS.txt` to check your download. The packages are currently **unsigned**, so each system asks once before the first launch; the steps to allow it are below.

### Direct downloads

<!-- dl:direct:en -->

| System | Most people take this | Other formats (portable and more) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); Win7–8.1 get the web version | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.exe) |
| Windows 7 64-bit (installer includes a browser) | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.exe) |
| Windows 7 32-bit (installer includes a browser) | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable.zip) · [single binary](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable.zip) · [single binary](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable.tar.gz) · [single binary](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable.tar.gz) · [single binary](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable) |

Checksums: [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/SHA256SUMS.txt). Every file is also on the [v0.02 release page](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.02). The Windows 7 portable files still need Chrome or Edge on the computer.

<!-- dl:end -->

### Mirrors for mainland China

<!-- dl:mirror:en -->

If GitHub is slow or unreachable, download from this table. Links go through `gh-proxy.com`; if a main installer fails, try backup 2 (`gh-proxy.org`), 3 (`ghproxy.net`) or 4 (`ghfast.top`). For other formats, swap the domain at the start of the link for one of these. They are third-party proxies, so always check the file against [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/SHA256SUMS.txt) from GitHub.

| System | Most people take this | Other formats (portable and more) |
| --- | --- | --- |
| Windows 10 / 11 (x64, ARM64); Win7–8.1 get the web version | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows-arm64-portable.exe) |
| Windows 7 64-bit (installer includes a browser) | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x64-web-portable.exe) |
| Windows 7 32-bit (installer includes a browser) | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-windows7-x86-web-portable.exe) |
| macOS Apple Silicon | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable.zip) · [single binary](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable.zip) · [single binary](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable.tar.gz) · [single binary](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb)<br>backup [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable.tar.gz) · [single binary](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.02/ProxyFilterGUI-0.02-linux-arm64-portable) |

<!-- dl:end -->

On Windows 7/8/8.1 and 32-bit systems, use the universal `ProxyFilterGUI-0.02-windows-setup.exe` or one of the `windows7-*-setup.exe` installers with a browser.

### Pick the right architecture

| System | How to check | Download |
| --- | --- | --- |
| macOS | Apple menu → About This Mac. "Chip Apple M…" is Apple Silicon; "Processor Intel…" is Intel | `macos-arm64` for Apple Silicon, `macos-x64` for Intel |
| Windows | Installer: no need. Portable: Settings → System → About → System type | `windows-setup.exe` detects the system; for a portable copy take `windows-x64` or `windows-arm64`, and `windows7-x64` or `windows7-x86` on Windows 7/8/8.1 and 32-bit systems |
| Linux | Run `uname -m` | `linux-x64` for `x86_64`, `linux-arm64` for `aarch64` |

### System requirements and old computers

The same `windows-setup.exe` runs on any Windows 7 or later computer and picks what to install:

| Computer | What is installed |
| --- | --- |
| Windows 10 1803 or later, Windows 11 (x64 or ARM64) | The graphical app |
| Windows 7 SP1, 8, 8.1, older Windows 10, 32-bit Windows | The web interface: the same screens, opened in a Chrome or Edge window of their own |
| Windows XP, Vista | Nothing; the installer says why |

The native window depends on a system component that arrived in Windows 10 1803 (`IDXGIFactory6`), so older systems get the web interface instead. It needs Chrome or Edge (109 is the last for Windows 7 and 8.1). See `README-windows7.txt` in the install folder. It has passed an import-table check, and the interface has been tried with Chromium 109 under Wine in Windows 7 mode; **it has not been verified on a real Windows 7 or 8.1 computer**. Windows 7 needs SP1 and the SHA-2 signing update (KB4474419), or the drivers may not load.

**Windows 7 installers with a browser:** to skip installing Chrome, take `windows7-x64-setup.exe` (64-bit Windows) or `windows7-x86-setup.exe` (32-bit). They are larger (about 120–140 MB). The browser inside is [Supermium](https://github.com/win32ss/supermium) 150.0.7871.323 (open-source Chromium that runs on XP and Windows 7), pinned by SHA-256. It only shows this program's window, can reach this computer only (links to other sites do not open), and does not update itself: a newer one comes with a newer installer. Without a usable graphics card it draws with the processor, and it runs with the browser sandbox off (with it on, pages did not load on newer Windows; the only page it opens is the program's own). Both installers are installed and checked on a build runner, which is not Windows 7; **neither has been verified on a real Windows 7 computer**.

The window needs a GPU with Direct3D 10.1 or later; on Windows 10 without one, the system should fall back to software rendering (read from the code, not tested on hardware).

The installer verifies itself when it starts. An incomplete or damaged download shows `Installer integrity check has failed` (built into NSIS, English only); download it again. This catches accidental damage, not tampering; compare `SHA256SUMS.txt` to check where a file came from.

### macOS

All three files install the same `ProxyFilterGUI.app`:

| File | For | How to install |
| --- | --- | --- |
| `ProxyFilterGUI-<version>-macos-<arch>.dmg` | Most people | Open it, drag ProxyFilterGUI onto the Applications folder beside it, then eject the disk image |
| `ProxyFilterGUI-<version>-macos-<arch>.pkg` | An installer wizard | Open it and click Continue through the wizard; it installs into Applications and asks for your password once |
| `ProxyFilterGUI-<version>-macos-<arch>-portable.zip` | No install, any folder or USB drive | Unzip it and open `ProxyFilterGUI.app` from wherever you keep it |

**If macOS blocks the first launch (unsigned app):**

1. Open ProxyFilterGUI once. When macOS says it cannot be opened or the developer cannot be verified, click Done or OK.
2. Open System Settings → Privacy & Security, scroll to "ProxyFilterGUI was blocked", click Open Anyway and enter your password.
3. Open it again and click Open. macOS will not ask again.

On macOS 14 and earlier you can also Control-click ProxyFilterGUI in Finder, choose Open, then click Open.

If macOS says "ProxyFilterGUI is damaged and can't be opened", that is the quarantine flag macOS adds to unsigned downloads, not a broken file. After making sure the file came from this project's Releases page, run this once in Terminal (adjust the path if needed):

```bash
xattr -dr com.apple.quarantine /Applications/ProxyFilterGUI.app
```

If the `.pkg` itself is blocked, use Open Anyway in Privacy & Security the same way, or Control-click the `.pkg` and choose Open.

**Installing over an earlier version:** just install the new one; settings, profiles and logs are kept. The `.pkg` closes the running app, removes the old bundle before writing the new one (an older version installs too, for rolling back), and moves an installed boot service to the new program. With the `.dmg`, quit the app first and choose Replace in Finder; apply the boot service again in Settings.

**Updates and removal:** Settings → About checks for updates. A copy in Applications hands the new `.pkg` to the macOS installer; a portable copy elsewhere replaces its program, which takes effect at the next launch. To remove it, drag `ProxyFilterGUI.app` to the Trash; after a `.pkg` install you can also run `pkgutil --forget com.proxyfiltergui.desktop`. Settings live in `~/Library/Application Support/ProxyFilterGUI`; delete that folder for a full clean-up.

### Windows

- **Installer** `windows-setup.exe`: installs for the current user, no administrator rights needed. The first run asks for a language (14, including Simplified and Traditional Chinese) with the system language preselected; upgrades keep your choice.
- **Installing over an earlier version**: run the new installer. It closes the running copy (restoring proxy settings), removes the old version's program files and installs the new ones; settings, profiles and logs in `%LOCALAPPDATA%\ProxyFilterGUI` are not touched. If you pick another folder, the old one's program files, shortcuts and sign-in entry are taken care of, and files you put there yourself stay. With the boot service on, it asks for administrator rights once to move the service to the new program. Uninstalling keeps your data unless you answer Yes to deleting it.
- **Portable ZIP** `-portable.zip` (`-web-portable.zip` for Windows 7): unzip and run `proxyfilter.exe`; nothing is installed.
- **Single file** `-portable.exe` / `-web-portable.exe`: download and run. Only the x64 one has the drivers built in; the ARM64 and Windows 7 ones ship without them, so use the ZIP or the installer for TUN or WinDivert.
- While unsigned, SmartScreen shows "Windows protected your PC"; click More info → Run anyway.

### Linux

| File | How to install |
| --- | --- |
| `.deb` (Debian, Ubuntu and derivatives) | `sudo apt install ./ProxyFilterGUI-<version>-linux-<arch>.deb` |
| `.rpm` (Fedora, openSUSE, RHEL and derivatives) | `sudo dnf install ./ProxyFilterGUI-<version>-linux-<arch>.rpm`, or `sudo zypper install` on openSUSE |
| `.AppImage` (single file, no install) | `chmod +x ProxyFilterGUI-<version>-linux-<arch>.AppImage`, then open it. Without FUSE, add `--appimage-extract-and-run` |
| `-portable.tar.gz` (no install) | Extract with `tar -xzf` and run `./proxyfilter` in the folder |

`.deb` and `.rpm` install into `/opt/proxyfiltergui`, add a menu entry and link `/usr/bin/proxyfilter`, so `proxyfilter` works from a terminal. The AppImage and `.tar.gz` use the system's graphics and font libraries and need glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 and later). They do not run as they are on musl systems such as Alpine; build from source there.

**Installing over an earlier version**: install the new package with the same command; settings and logs in your home folder are kept. A running installed copy is asked to quit (it restores the system settings it changed), so open it again to get the new version. An installed boot service moves to the new program, and a stopped one stays stopped. Removing the `.deb` or `.rpm` also removes a boot service that runs it; your settings stay.

When `iproute2` or `nftables` is missing, press Install on the engine page. apt, dnf, yum, pacman, zypper, apk, xbps, emerge and eopkg are supported, and the run is shown in a terminal inside the dialog that you can copy. BusyBox's `ip` lacks features the engines need, so it counts as missing `iproute2`. Without pkexec, and when the app is not root, the dialog gives one command to copy instead.

Turn off "Start at sign-in" in the settings before you uninstall or delete the program. Otherwise the boot service of an AppImage or `.tar.gz` copy keeps running in the background.
