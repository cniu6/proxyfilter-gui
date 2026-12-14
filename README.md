# ProxyFiterGUI

用一个 Rust 桌面程序管理本机代理、应用分流和用量。Windows 的 `proxyfiter.exe` 集成中文 GPUI 窗口与 Tokio 转发服务，也支持无窗口运行。

**首次启动默认监听 `127.0.0.1:17890`，没有预设节点或规则，未匹配的请求直连。** 只有主动接入该端口的客户端才受规则管理。需要限制未匹配流量时，先将默认动作改为阻断。程序不会自动更改系统代理、DNS、路由或启动项。

运行前可先查看[已验基线与复现方法](docs/TESTING.md)和[未完成事项与验收计划](docs/ROADMAP_AND_ISSUES.md)，了解真实网卡、客户端兼容性及系统功能的边界。

## 快速开始

Windows 需要 Rust stable（MSVC 工具链）、Visual Studio C++ 构建工具和 Windows SDK。进入仓库根目录后即可构建并启动桌面应用。

```powershell
cargo build --locked --release -p proxyfiter --bin proxyfiter
.\target\release\proxyfiter.exe
```

1. 在 **监听引擎** 确认状态和端口。换址时填写回环 IP 或 `localhost` 和非零端口，点 **检查变更 → 确认执行**。检查格式不代表端口可用，处理结束后以实际监听状态为准。入站不要求口令，本机其他进程也能访问。请在可信环境使用。
2. 在 **代理节点** 添加无认证 SOCKS5 或 HTTP CONNECT 上游。**探测** 只测试到节点的 TCP 可达性。没有上游时也可使用直连或阻断规则。
3. 在 **分流规则 → 新建规则** 中填写条件、优先级和动作，点 **保存并应用**。**返回列表** 会保留草稿，点 **继续编辑** 可恢复。使用 **规则试算 → 试算匹配** 检查已保存策略，了解[试算与实际接入的差异](docs/ENGINES_AND_ROUTING.md)。Windows 下可通过 **网卡出口** 为本程序的新出站连接指定接口。
4. 在目标应用中手动填写实际监听地址，选择 SOCKS5 或支持 CONNECT 的 HTTP 代理。普通明文 HTTP 转发不受支持。UDP 需要客户端使用 SOCKS5 UDP ASSOCIATE，并满足[防护策略](docs/ADVANCED_PROTECTION.md)。
5. 在 **连接记录** 核对命中与出口，在 **流量总览** 查看实时和累计用量。停止监听或退出程序会结束中继连接。

## 使用 PAC 或交换配置

若客户端支持 SOCKS5 PAC，可在 Mixed 运行时从 **配置管理** 复制静态脚本。需要本机 URL 时，进入 **监听引擎 → 启用手动 PAC → 确认执行**，在监听运行后点击 **复制 PAC 地址**，手动填入客户端。默认 Mixed 不提供该 URL。[启停步骤和旧配置说明](docs/ENGINES_AND_ROUTING.md)列出了两种接入方式的限制。

在 **配置管理** 选择格式，复制配置文本后点击 **读取剪贴板并预览**，核对摘要再确认。TOML、JSON 替换完整配置，PPX、Clash YAML 只交换[可转换的路由子集](docs/ARCHITECTURE.md)。导出内容可能含节点地址和进程路径，请妥善保存。

Windows 默认数据目录为 `%LOCALAPPDATA%\ProxyFiterGUI`。同一目录只允许一个活动实例。`--data-dir` 指定独立目录，`--headless` 跳过窗口，`--run-for` 让无窗口实例在指定秒数后退出。示例及端口隔离方法见[构建与验收](docs/TESTING.md)。

## 测试与手动打包

```powershell
cargo test --locked --workspace --no-default-features
cargo test --locked --workspace
cargo run --locked -p proxyfiter-core --example rule_preview
```

[GitHub Actions](.github/workflows/ci.yml) 仅手动运行。进入 **Actions → ProxyFiterGUI → Run workflow**，选择 `test`（默认，仅检查测试）或 `build`（全部检查通过后打包）。后者可在该次运行的 **Artifacts** 下载 `proxyfiter-windows-x64-release`，其中只有 `proxyfiter.exe`。推送、PR、标签均不触发，也不自动发布。

## 文档

- [文档索引](docs/INDEX.md) · [需求与分工](docs/REQUIREMENTS.md) · [第二阶段执行计划与桌面改版](docs/NEXT_PHASE_PLAN.md)
- [界面语言、错误码与本地诊断](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [主题与原生窗口](docs/APPEARANCE_AND_THEME.md) · [R12/R13 实窗验收记录](docs/R12_WINDOW_ACCEPTANCE.md)
- [引擎与规则](docs/ENGINES_AND_ROUTING.md) · [规则页与配置档案](docs/RULES_PAGE.md) · [防护与 DNS 排查](docs/ADVANCED_PROTECTION.md) · [代理工具资料与用户反馈](docs/REFERENCES.md)
- [单进程架构](docs/ARCHITECTURE.md) · [开发规范](CLAUDE.md) · [界面复用](docs/UI_DESIGN_SYSTEM.md) · [测试与性能目标](docs/TESTING.md)
