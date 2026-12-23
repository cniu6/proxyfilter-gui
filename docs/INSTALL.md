# 下载与安装 / Download and install

[中文](#中文) · [English](#english)

## 中文

正式版发布在 [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases)。每个版本都有 `SHA256SUMS.txt`，下载后可以核对校验值。目前所有安装包都**没有签名**，第一次打开时系统会拦一下，下面写了每个系统怎么放行。

### 先选对架构

| 系统 | 怎么看 | 选哪个 |
| --- | --- | --- |
| macOS | 左上角苹果菜单 → 关于本机。写“芯片 Apple M…”是 Apple Silicon；写“处理器 Intel…”是 Intel | Apple Silicon 选 `macos-arm64`，Intel 选 `macos-x64` |
| Windows | 设置 → 系统 → 系统信息 → 系统类型 | “基于 x64”选 `windows-x64`，“基于 ARM”选 `windows-arm64` |
| Linux | 终端执行 `uname -m` | `x86_64` 选 `linux-x64`，`aarch64` 选 `linux-arm64` |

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

**更新和卸载：** “设置 → 关于”检查更新。放在“应用程序”里的版本下载新 `.pkg` 交给系统向导安装；其他位置的免安装版直接替换程序，下次启动生效。卸载时把 `ProxyFilterGUI.app` 拖到废纸篓；用 `.pkg` 装的还可以在终端执行 `pkgutil --forget com.proxyfiltergui.desktop` 清掉安装记录。配置在 `~/Library/Application Support/ProxyFilterGUI`，需要彻底清除时手动删掉这个文件夹。

### Windows

- **安装版** `-setup.exe`：双击安装，按当前用户安装，不需要管理员。
- **免安装版** `-portable.zip`：解压后运行 `proxyfilter.exe`。
- 未签名时 SmartScreen 会提示“Windows 已保护你的电脑”，点“更多信息 → 仍要运行”。

### Linux

| 文件 | 安装方法 |
| --- | --- |
| `.deb`（Debian、Ubuntu、Deepin 等） | `sudo apt install ./ProxyFilterGUI-<版本>-linux-<架构>.deb` |
| `.rpm`（Fedora、openSUSE、RHEL 等） | `sudo dnf install ./ProxyFilterGUI-<版本>-linux-<架构>.rpm`，openSUSE 用 `sudo zypper install` |
| `.AppImage`（单文件，免安装） | `chmod +x ProxyFilterGUI-<版本>-linux-<架构>.AppImage` 后双击或在终端运行。系统没有 FUSE 时加 `--appimage-extract-and-run` |
| `-portable.tar.gz`（免安装） | `tar -xzf` 解压后运行目录里的 `./proxyfilter` |

`.deb` 和 `.rpm` 装到 `/opt/proxyfiltergui`，在应用菜单里出现，并在 `/usr/bin/proxyfilter` 放一个链接，命令行可以直接输入 `proxyfilter`。AppImage 和 `.tar.gz` 使用系统自带的图形和字体库，需要 glibc 2.35 或更新（Ubuntu 22.04、Debian 12、Fedora 36 及以后）。

## English

Releases are on [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases), each with a `SHA256SUMS.txt` to check your download. The packages are currently **unsigned**, so each system asks once before the first launch; the steps to allow it are below.

### Pick the right architecture

| System | How to check | Download |
| --- | --- | --- |
| macOS | Apple menu → About This Mac. "Chip Apple M…" is Apple Silicon; "Processor Intel…" is Intel | `macos-arm64` for Apple Silicon, `macos-x64` for Intel |
| Windows | Settings → System → About → System type | `windows-x64` for "x64-based", `windows-arm64` for "ARM-based" |
| Linux | Run `uname -m` | `linux-x64` for `x86_64`, `linux-arm64` for `aarch64` |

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

**Updates and removal:** Settings → About checks for updates. A copy in Applications hands the new `.pkg` to the macOS installer; a portable copy elsewhere replaces its program, which takes effect at the next launch. To remove it, drag `ProxyFilterGUI.app` to the Trash; after a `.pkg` install you can also run `pkgutil --forget com.proxyfiltergui.desktop`. Settings live in `~/Library/Application Support/ProxyFilterGUI`; delete that folder for a full clean-up.

### Windows

- **Installer** `-setup.exe`: installs for the current user, no administrator rights needed.
- **Portable** `-portable.zip`: unzip and run `proxyfilter.exe`.
- While unsigned, SmartScreen shows "Windows protected your PC"; click More info → Run anyway.

### Linux

| File | How to install |
| --- | --- |
| `.deb` (Debian, Ubuntu and derivatives) | `sudo apt install ./ProxyFilterGUI-<version>-linux-<arch>.deb` |
| `.rpm` (Fedora, openSUSE, RHEL and derivatives) | `sudo dnf install ./ProxyFilterGUI-<version>-linux-<arch>.rpm`, or `sudo zypper install` on openSUSE |
| `.AppImage` (single file, no install) | `chmod +x ProxyFilterGUI-<version>-linux-<arch>.AppImage`, then open it. Without FUSE, add `--appimage-extract-and-run` |
| `-portable.tar.gz` (no install) | Extract with `tar -xzf` and run `./proxyfilter` in the folder |

`.deb` and `.rpm` install into `/opt/proxyfiltergui`, add a menu entry and link `/usr/bin/proxyfilter`, so `proxyfilter` works from a terminal. The AppImage and `.tar.gz` use the system's graphics and font libraries and need glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 and later).
