# Unix 桌面打包指南

[`installer/build-unix.sh`](../installer/build-unix.sh) 用**已构建好的** `proxyfilter` 二进制生成 Linux 与 macOS 发行资产。脚本不调用 `cargo`、不启动程序、不安装依赖、不改系统代理/DNS/路由/启动项、不上传。macOS 自带的 bash 3.2 可用（无关联数组、`mapfile`）。

## 本机用法

先在目标系统执行 `cargo build --locked --release -p proxyfilter --bin proxyfilter`。以下命令以 Linux x64 为例，macOS 或 arm64 按下表更换目标名。

```bash
mkdir -p bin/linux-x64
cp target/release/proxyfilter bin/linux-x64/
```

每个目标使用 `bin/<target>/proxyfilter` 或 `bin/<triple>/proxyfilter`。

| `--target` | triple | 系统包 |
| --- | --- | --- |
| `linux-x64` | `x86_64-unknown-linux-gnu` | `.deb`（amd64） |
| `linux-arm64` | `aarch64-unknown-linux-gnu` | `.deb`（arm64） |
| `macos-x64` | `x86_64-apple-darwin` | `.pkg` |
| `macos-arm64` | `aarch64-apple-darwin` | `.pkg` |

```bash
# 仅便携资产（任意 Unix，需 tar、file）：
installer/build-unix.sh --target linux-x64 --binary-dir bin --out dist --build-only

# Debian/Ubuntu 本机生成 .deb（需 dpkg-deb 和 binutils 的 readelf）
installer/build-unix.sh --target linux-x64 --binary-dir bin --out dist

# macOS 本机生成 .pkg（需 Xcode 命令行工具 pkgbuild）：
installer/build-unix.sh --target macos-arm64 --binary-dir bin --out dist
```

默认从 `Cargo.toml` 读取版本，`--version` 可覆盖。只接受不带 `v` 前缀的三段数字版本。二进制用 `file -b` 检查架构，不匹配直接失败。`--out` 是输出目录，脚本只写目标文件名；所有中间目录由 `mktemp` 创建并在退出时清理，不对用户目录做递归删除。

## 输出

每个目标生成：

- `ProxyFilterGUI-<version>-<linux|macos>-<x64|arm64>-portable.tar.gz`：包含 `proxyfilter`、`agent-readme.md`、`LICENSE`。
- `ProxyFilterGUI-<version>-<linux|macos>-<x64|arm64>-portable`：**无扩展名原始更新资产**，即二进制字节。
- Linux 另有 `ProxyFilterGUI-<version>-linux-<x64|arm64>.deb`；macOS 另有 `ProxyFilterGUI-<version>-macos-<x64|arm64>.pkg`。

解压后的目录名不带 `-portable` 后缀，可以和单文件更新资产存放在同一目录。

Linux 的 `.deb` 根据实际 ELF 的版本符号写入 `libc6` 最低版本要求。便携程序也使用系统动态库。面向多个发行版时，建议在要支持的最旧发行版上构建，并在目标系统验证依赖。

## 安装位置与边界

| | Linux | macOS |
| --- | --- | --- |
| 二进制 | `/opt/proxyfiltergui/proxyfilter` | `/Applications/ProxyFilterGUI.app/Contents/MacOS/proxyfilter` |
| Agent 指南 | 同目录 `agent-readme.md` | 同目录 `agent-readme.md` |
| 许可 | 同目录 `LICENSE` | 同目录 `LICENSE` |
| 应用入口 | `/usr/share/applications/proxyfiltergui.desktop` | `/Applications/ProxyFilterGUI.app` |

包内不含 maintainer、postinstall 或 `chown -R` 脚本；macOS 直接用 `pkgbuild --root ... --install-location /Applications`。安装不启动程序、不创建服务、不登录自启、不改网络设置。系统代理、TUN、Network Extension 等必须由用户在界面明确授权，签名公证与系统扩展限制见 [`macos/NetworkExtension/README.md`](../macos/NetworkExtension/README.md)。

## 验证

`installer/unix/smoke-test.sh` 在隔离 `mktemp` 目录用小型合成 ELF/Mach-O 二进制验证四个目标的便携资产、架构拒绝、非法版本拒绝，并调用真实 `dpkg-deb` 检查 Linux `.deb` 结构与元数据。它不安装软件包、不启动引擎、不改系统配置。macOS `.pkg` 的真实构建、签名公证、Gatekeeper 与实窗安装需在 macOS 实机完成，当前未执行。
