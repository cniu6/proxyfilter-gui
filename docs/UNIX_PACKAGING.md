# Unix 桌面打包指南

[`installer/build-unix.sh`](../installer/build-unix.sh) 用**已构建好的** `proxyfilter` 二进制生成 Linux 与 macOS 发行资产。脚本不调用 `cargo`、不启动程序、不安装依赖、不改系统代理/DNS/路由/启动项、不上传。macOS 自带的 bash 3.2 可用（无关联数组、`mapfile`）。

## 只检查，不打包

使用 Rust stable、锁定的依赖和 Python 3。根目录的[桌面验证脚本](../scripts/check-unix-desktop.sh)支持下列入口。需要保留旧构建时，给 `CARGO_TARGET_DIR` 指定独立目录。

| 命令 | 范围 |
| --- | --- |
| `bash installer/unix/check.sh` | 脚本语法、版本合法性、四种目标命名、Apple 配置和扩展协议常量。已安装 `desktop-file-validate` 时也检查桌面入口 |
| `bash installer/build-unix.sh --check --target linux-x64` | 预览目标和版本。加 `--binary-dir` 还会核验输入，不能与 `--out` 或 `--build-only` 同用 |
| `bash scripts/check-unix-desktop.sh --preflight` | 检查本机工具链和平台依赖。macOS 同时检查 Swift 两个目标和本机协议样本 |
| `bash scripts/check-unix-desktop.sh` | 工作区测试、引擎特性、桌面调试编译、版本与帮助、架构和双栈回环验证。Linux 另跑严格 Clippy |
| `bash scripts/check-unix-desktop.sh --release` | 相同验证，最后编译和运行优化版。使用 Cargo 报告的桌面可执行文件路径，防止误拿旧文件或无窗口版本 |

Linux 需要 C/C++ 工具链、`pkg-config`、`binutils`、`file`、Fontconfig、XKB、X11/XCB、Wayland、Vulkan 等开发库。Debian/Ubuntu 的安装清单见[原生检查动作](../.github/actions/check-unix-desktop/action.yml)。桌面启动还要图形会话、字体和可用的 Vulkan 驱动。macOS 使用带 SDK、Swift 和 Metal 工具链的 Xcode。扩展检查不涉及签名、安装或授权。

### Linux 兼容性

`PF_MAX_GLIBC=2.35 bash scripts/check-unix-desktop.sh --release` 将拒绝依赖更高 glibc 的二进制。也可单独执行 `python3 -I scripts/check-elf.py <程序> --maximum 2.35`。脚本按整数比较 ELF 版本符号。仅改变版本声明不会降低程序的实际要求。

优先在支持的最旧发行版上构建。如果宿主系统较新，可以同时设置 `PF_LINUX_SYSROOT` 为同架构、来源可信的 Debian 系布局根目录。脚本在最终链接时使用该目录的启动对象、链接脚本和动态库。`lib/<多架构名>` 需要加载器和 libc，`usr/lib/<多架构名>` 需要 libc 开发文件、libm、libstdc++、libxcb、libxkbcommon 和 libxkbcommon-x11 的链接名。还需提供相应运行库及其间接依赖。当前支持 `x86_64-linux-gnu` 和 `aarch64-linux-gnu`。

设置后会再次用指定目录的加载器核对库来源，在该运行库下复验版本、HTTP CONNECT、SOCKS5 UDP 和端口冲突。不会设置全局 `LD_LIBRARY_PATH`。这种检查不覆盖目标发行版的窗口系统、图形驱动和桌面会话服务。

## 本机用法

先在目标系统执行 `cargo build --locked --release -p proxyfilter --bin proxyfilter`。以下命令以 Linux x64 为例，macOS 或 arm64 按下表更换目标名。

```bash
mkdir -p bin/linux-x64
cp target/release/proxyfilter bin/linux-x64/
```

每个目标使用 `bin/<target>/proxyfilter` 或 `bin/<triple>/proxyfilter`。

| `--target` | triple | 安装版 | 便携版 |
| --- | --- | --- | --- |
| `linux-x64` | `x86_64-unknown-linux-gnu` | `.deb`（amd64）、`.rpm`（x86_64） | `.tar.gz`、`.AppImage` |
| `linux-arm64` | `aarch64-unknown-linux-gnu` | `.deb`（arm64）、`.rpm`（aarch64） | `.tar.gz`、`.AppImage` |
| `macos-x64` | `x86_64-apple-darwin` | `.pkg`、`.dmg` | `.zip`（内含 `ProxyFilterGUI.app`） |
| `macos-arm64` | `aarch64-apple-darwin` | `.pkg`、`.dmg` | `.zip`（内含 `ProxyFilterGUI.app`） |

```bash
# 仅便携资产（任意 Unix，需 tar、file；macOS 目标还需 zip 或 ditto）：
installer/build-unix.sh --target linux-x64 --binary-dir bin --out dist --build-only

# Linux 本机生成 .deb 和 .rpm（需 dpkg-deb、binutils 的 readelf 和 rpmbuild，
# Debian/Ubuntu 上 rpmbuild 来自 rpm 包）
installer/build-unix.sh --target linux-x64 --binary-dir bin --out dist

# 另加 AppImage：先下载并校验固定版本的 appimagetool 与运行时
# （appimagetool 1.9.1、type2-runtime 20251108），再把两个路径交给打包脚本
eval "$(installer/unix/fetch-appimage-tools.sh --arch x64 --dir tools)"
installer/build-unix.sh --target linux-x64 --binary-dir bin --out dist \
  --appimage-tool "$PF_APPIMAGETOOL" --appimage-runtime "$PF_APPIMAGE_RUNTIME"

# macOS 本机生成 .pkg、.dmg 和便携 .zip（需 Xcode 命令行工具的 pkgbuild、hdiutil）：
installer/build-unix.sh --target macos-arm64 --binary-dir bin --out dist
```

默认从 `Cargo.toml` 读取产品版本 `0.01` 和数字版本 `0.0.1`。`--version` 可显式覆盖，接受不带 `v` 前缀的 `0.NN` 或三段稳定版本。`--build-only` 仍会生成便携压缩档和原始更新文件。只验证时使用 `--check`。脚本先用 `file -b` 核对每个输入的架构与可执行类型，再创建输出目录。重复目标、空目录参数、符号链接输入、普通目标文件及共享库会被拒绝。输入类型检查不保证签名有效或程序可运行。各架构独立暂存，macOS 图标由 `sips` / `iconutil` 生成并用 `plutil` 检查 plist。

## 输出

每个目标生成：

- Linux 便携版 `ProxyFilterGUI-<version>-linux-<x64|arm64>-portable.tar.gz`：包含 `proxyfilter`、`agent-readme.md`、`LICENSE`、`THIRD-PARTY-NOTICES.txt`。解压后的目录名不带 `-portable` 后缀，可以和单文件更新资产存放在同一目录。
- macOS 便携版 `ProxyFilterGUI-<version>-macos-<x64|arm64>-portable.zip`：内含完整的 `ProxyFilterGUI.app`，解压后放在任意位置双击即可运行。
- `ProxyFilterGUI-<version>-<linux|macos>-<x64|arm64>-portable`：**无扩展名原始更新资产**，即二进制字节，供便携版应用内更新替换。
- Linux 安装版 `ProxyFilterGUI-<version>-linux-<x64|arm64>.deb` 和 `.rpm`，两者装同样的文件。
- Linux 单文件便携版 `ProxyFilterGUI-<version>-linux-<x64|arm64>.AppImage`（给了 `--appimage-tool` 和 `--appimage-runtime` 时生成）：内含程序、指南、许可、桌面入口和图标，和 `.tar.gz` 一样使用系统动态库，不打包其他库。appimagetool 以 extract-and-run 方式运行，构建机不需要 FUSE。从 AppImage 运行时，应用内更新下载新的 `.AppImage` 替换原文件，而不是替换镜像里只读的程序。
- macOS 安装版 `ProxyFilterGUI-<version>-macos-<x64|arm64>.pkg`，以及把同一个 `.app` 拖进“应用程序”的 `.dmg`。

**便携版不在程序旁边写配置。** 安装版和便携版都把配置、日志和档案写到当前用户的系统数据目录：Linux 为 `$XDG_DATA_HOME/proxyfiltergui`（默认 `~/.local/share/proxyfiltergui`），macOS 为 `~/Library/Application Support/ProxyFilterGUI`。旧版本留在 `~/ProxyFilterGUI` 的数据会在首次启动时整目录移过去；新目录已存在或旧目录正被另一个实例使用时保持不动。需要把数据放在 U 盘等位置时，用 `--data-dir <目录>` 显式指定。

Linux 的 `.deb` 根据实际 ELF 的版本符号写入 `libc6` 最低版本要求，`.rpm` 同样写入 `glibc` 最低版本，其余共享库依赖由 `rpmbuild` 自动生成。Debian 包版本使用产品标识 `0.01`。Debian 会按数字比较版本，较早的本地开发包 `0.1.0` 会被视作更高版本。便携程序也使用系统动态库。面向多个发行版时，建议在要支持的最旧发行版上构建，并在目标系统验证依赖。

## 图标、标识符与签名

**图标只有一份矢量源**：[`logo.svg`](../crates/proxyfilter/resources/logo.svg)。`scripts/render-icons.py`（需要 `resvg` 或 `rsvg-convert`）把它渲染成 `resources/icons/logo-1024.png` 和 Linux 图标主题尺寸 `resources/icons/hicolor/{16,24,32,48,64,128,256,512}x*/apps/proxyfiltergui.png`，`--check` 只核对文件与尺寸，已接入 `scripts/check-build-metadata.py`。`.deb`、`.rpm` 和 AppImage 都安装全部尺寸再加上 `scalable/apps/proxyfiltergui.svg`（就是 `logo.svg` 本身）。macOS 的 `.icns` 从同一份矢量生成：构建机装有 `rsvg-convert` 或 `resvg` 就现场渲染 1024 px 母版，否则用提交在仓库里的 `logo-1024.png`，再由 `sips`、`iconutil` 缩放打包。

**macOS 标识符只定义一次**：[`installer/unix/identifiers.sh`](../installer/unix/identifiers.sh)。Bundle ID `com.proxyfiltergui.desktop`、系统扩展 `com.proxyfiltergui.desktop.proxy`、登录项标签（与 Bundle ID 相同）、应用包名 `ProxyFilterGUI.app` 由安装脚本、Network Extension 构建脚本、`Info.plist` 模板、`scripts/check-build-metadata.py` 和应用里的一条单测共同使用，任何一处改动而其他地方没跟上都会在检查里失败。

**macOS 签名与公证默认关闭，需要你自己的苹果开发者账号，在 Mac 上运行**：

```bash
installer/build-unix.sh --target macos-arm64 --binary-dir bin --out dist \
  --sign-identity "Developer ID Application: Your Name (ABCDE12345)" \
  --installer-identity "Developer ID Installer: Your Name (ABCDE12345)" \
  --notary-profile proxyfilter-notary
```

`--sign-identity` 用硬化运行时签 `.app` 和 `.dmg`；`--installer-identity` 签 `.pkg`（需要同时给 `--sign-identity`，不能与 `--build-only` 合用）；`--notary-profile` 调用 `notarytool` 提交 `.pkg` 和 `.dmg`、等待结果并贴上票据（需要前两个身份）。三项也可用环境变量 `PF_SIGN_IDENTITY`、`PF_INSTALLER_IDENTITY`、`PF_NOTARY_PROFILE`。只给 Linux 目标时这些选项被拒绝。带 Network Extension 的完整签名流程见 [`macos/NetworkExtension/README.md`](../macos/NetworkExtension/README.md)。这些步骤需要真实证书，目前只经过参数校验，未在实机上签名公证过。

## 安装位置与边界

| | Linux | macOS |
| --- | --- | --- |
| 二进制 | `/opt/proxyfiltergui/proxyfilter` | `/Applications/ProxyFilterGUI.app/Contents/MacOS/proxyfilter` |
| 命令 | `/usr/bin/proxyfilter`（指向上面的相对链接） | 无 |
| Agent 指南 | 同目录 `agent-readme.md` | `Contents/Resources/agent-readme.md` |
| 许可 | 同目录 `LICENSE` | `Contents/Resources/LICENSE` |
| 第三方许可 | 同目录 `THIRD-PARTY-NOTICES.txt` | `Contents/Resources/THIRD-PARTY-NOTICES.txt` |
| 应用入口 | `/usr/share/applications/proxyfiltergui.desktop` | `/Applications/ProxyFilterGUI.app` |

覆盖安装和卸载时的脚本只做三件事：让正在运行的已装版本正常退出（SIGTERM，不强杀）、让已开启的开机服务改用新程序、卸载时移除运行该程序的服务。它们不读写任何用户目录。`.deb` 与 `.rpm` 共用 [`installer/unix/linux/package.sh`](../installer/unix/linux/package.sh)；macOS 的 `.pkg` 带 [`preinstall`](../installer/unix/macos/preinstall)（退出旧版、删除旧应用包）、[`postinstall`](../installer/unix/macos/postinstall)（更新开机服务）和 [`component.plist`](../installer/unix/macos/component.plist)（固定装到 `/Applications`、允许装回旧版本）。`.dmg` 只含应用和指向 `/Applications` 的快捷方式。安装不启动程序、不创建服务、不登录自启、不改网络设置。系统代理、TUN、Network Extension 等必须由用户在界面明确授权，签名公证与系统扩展限制见 [`macos/NetworkExtension/README.md`](../macos/NetworkExtension/README.md)。

## 验证

`installer/unix/smoke-test.sh` 在隔离 `mktemp` 目录用小型合成 ELF/Mach-O 二进制验证四个目标的便携资产（Linux `.tar.gz`、macOS `.zip` 内的 `.app` 与 `Info.plist` 版本）、架构拒绝、非法版本拒绝，并调用真实 `dpkg-deb` 和 `rpmbuild` 检查 `.deb`、`.rpm` 的结构、架构与元数据。它不安装软件包、不启动引擎、不改系统配置。覆盖升级由 [`installer/check-upgrade.sh`](../installer/check-upgrade.sh) 和 [`check-upgrade.ps1`](../installer/check-upgrade.ps1) 检查：先装已发布的旧版，再装新包，核对旧程序已关闭、开机服务换成新程序、用户数据不变。[Upgrade check](../.github/workflows/upgrade-check.yml) 工作流在一次性的 Linux、macOS 和 Windows 机器上运行它们。签名公证、Gatekeeper 与实窗安装仍需实机完成。

## 六个目标一起打包

[GitHub Actions 工作流](../.github/workflows/ci.yml)手动选 `build` 时，打包六个目标和各项检查同时进行，各自产出安装版和便携版；检查与打包全部通过后才汇总 `SHA256SUMS.txt`。打包任务会对要发布的程序做架构（Linux 为 glibc 上限 2.35）、版本与回环转发验证。这是测试打包：不创建 Release、不打标签；运行页的制品每个文件单独一项，下载即文件本身，不套 zip：

| 目标 | 运行环境 | 安装版 | 便携版 |
| --- | --- | --- | --- |
| Windows（x64、ARM64、Windows 7） | `windows-latest`、`windows-11-arm`、`ubuntu-24.04` | `-windows-setup.exe`（所有 Windows 共用一个） | `.zip`、单文件 `.exe`（x64、ARM64、Windows 7 x64/x86） |
| Linux x64 | `ubuntu-22.04` | `.deb`、`.rpm` | `.AppImage`、`.tar.gz`、原始文件 |
| Linux ARM64 | `ubuntu-22.04-arm` | `.deb`、`.rpm` | `.AppImage`、`.tar.gz`、原始文件 |
| macOS Intel | `macos-15-intel` | `.pkg`、`.dmg` | `.zip`、原始文件 |
| macOS Apple Silicon | `macos-15` | `.pkg`、`.dmg` | `.zip`、原始文件 |

Linux 两个目标另有 `.AppImage`；Windows 有一个通用安装包（含 [Windows 7 网页界面版](INSTALL.md#系统要求与旧电脑)，由 `installer/build-setup.sh` 把四个便携包合成），四个便携包的 ZIP 和单文件 `.exe` 也原样发布，另有两个 Windows 7 带浏览器的安装包，所以共 29 个文件。汇总步骤会核对文件清单，多一个或少一个都失败。

推送 `v*` 版本标签（例如 `v0.01`，必须等于 `Cargo.toml` 的产品版本）也会触发同样的检查和打包，之后 `draft-release` 任务把 29 个文件、`SHA256SUMS.txt` 和 `agent-readme.md` 上传到同名的**草稿** Release。草稿不公开，应用内更新也看不到，维护者核对后在 GitHub 上手动点发布。写权限只给这一个任务。工作流不签名、不公证。Linux 选 Ubuntu 22.04 构建，使包只要求 glibc 2.35。
