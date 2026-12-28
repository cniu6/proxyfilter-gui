//! Typed validation causes survive anyhow context without exposing user data.
//! Display is for library diagnostics; desktop and CLI must use the presentation catalog.
use thiserror::Error;

/// Secret-safe structural diagnostic (field path, schema version, or sanitized parse reason)
/// attached beneath an [`Issue`] so recovery UIs can tell the user exactly which field failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct ConfigDiagnostic(pub String);

/// A one-based position, never a user-supplied name, address, selector or path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Position {
    #[error("第 {0} 个节点")]
    Node(usize),
    #[error("第 {0} 个代理组")]
    Group(usize),
    #[error("第 {0} 条规则")]
    Rule(usize),
    #[error("默认动作无效")]
    Default,
    #[error("第 {0} 条代理链")]
    Chain(usize),
}

/// Stable reason for rejecting a profile, selector, route or format conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Issue {
    #[error("最多添加 32 个代理端口。请检查名称和唯一编号。")]
    PortIdentity,
    #[error("请选择具体的本机单播 IP 和 1 至 65535 的端口。")]
    PortBind,
    #[error("回环地址无需网卡和来源列表。其他地址须选监听网卡并填写同族来源 IP 或规范 CIDR，IPv4 至少 /16，IPv6 至少 /48。")]
    PortClients,
    #[error("端口密码需要同时填写用户名和密码，各不超过 255 字节，用户名不能含冒号。")]
    PortAuth,
    #[error("监听地址和端口重复，请选择其他组合。")]
    PortDuplicate,
    #[error("独立端口和 Mixed 引擎用了同一个监听地址。请改掉其中一个的端口，或换用其他引擎。")]
    PortMixed,
    #[error("端口引用的节点或代理组无效。请先修改端口的路由。")]
    PortProxy,
    #[error("接管 IPv6 需要至少 1280 的 MTU。")]
    Ipv6Mtu,
    #[error("监听地址不属于所选的在线网卡，请刷新网卡并重新选择。")]
    PortAdapter,
    #[error("请先停用此端口，再更改监听网卡或允许的来源。")]
    PortStopFirst,
    #[error("请先停止 TUN，再更改 IPv6、网卡名称或 MTU。")]
    TunStopFirst,
    #[error("另一个虚拟网卡正在接管全部流量，两个不能同时开。请先在那个程序里关掉虚拟网卡（Clash 关闭 TUN 模式、保留代理端口），再启动 TUN。")]
    TunRival,
    #[error("指定网卡出站不创建虚拟网卡，当前没有可用的接管组件，这些规则无法执行。Windows 需要 WinDivert（ARM64 不可用；Windows 11 24H2 起开着内存完整性时可能被系统拦截），Linux 需要 eBPF 或 nftables，macOS 需要 pf。请到“代理分流引擎”页查看原因，或换一个引擎。")]
    NicCapture,
    #[error("部分代理端口未能启动。请检查地址占用和网卡状态，再停用并重新启用。")]
    PortStartup,
    #[error("文件来自更新版本，无法降级或覆盖")]
    FutureVersion,
    #[error("配置字段类型、名称或必填项有误")]
    InvalidFields,
    #[error("配置含未支持字段，为避免丢失数据已拒绝导入或覆盖")]
    UnknownFields,
    #[error("文件版本号无效，请填写非负整数")]
    InvalidVersion,
    #[error("本地监听端口无效")]
    ListenerPort,
    #[error("本地监听地址需要包含回环 IP 和端口")]
    ListenerAddress,
    #[error("仅允许回环地址，端口范围为 1 至 65535")]
    LoopbackOnly,
    #[error("配置版本不兼容，无法应用或覆盖")]
    IncompatibleProfile,
    #[error("请检查 TUN 名称和 MTU，MTU 不能小于 576")]
    InvalidTun,
    #[error("测速地址需为 http:// 或 https:// 网址，且不能包含账号密码")]
    InvalidLatencyUrl,
    #[error("循环检测窗口需要在 1 至 86400 秒内且阈值大于零")]
    LoopThreshold,
    #[error("UDP 会话超时需要在 1 至 86400 秒内")]
    DatagramTimeout,
    #[error("并发连接上限需要在 256 至 65536 之间")]
    FlowLimit,
    #[error("代理凭据无效：用户名和密码需非空、不超过 255 字节、不含控制字符，且协议须支持")]
    Credentials,
    #[error(
        "Shadowsocks 节点需要受支持的 AEAD 加密方式和密码且不填用户名，其他协议不能设置加密方式"
    )]
    ProxyCipher,
    #[error("仅 HTTPS 节点可设置 TLS 证书校验选项")]
    ProxyTls,
    #[error("代理节点的名称、地址或端口无效")]
    ProxyEndpoint,
    #[error("节点协议不支持 UDP")]
    ProxyUdp,
    #[error("节点的网卡 ID 无效")]
    ProxyInterface,
    #[error("代理节点指向本地监听端口，请更换地址或端口")]
    ProxyLoop,
    #[error("网卡 ID 无效")]
    InterfaceId,
    #[error("引用的代理节点不存在，请检查规则和默认动作")]
    MissingProxy,
    #[error("自适应组缺少候选节点")]
    NoCandidates,
    #[error("延迟上限必须大于 0")]
    LatencyLimit,
    #[error("自适应组引用的代理节点不存在")]
    MissingCandidate,
    #[error("自适应组的候选节点重复")]
    DuplicateCandidate,
    #[error("代理节点的 ID 无效或重复")]
    ProxyId,
    #[error("代理组的 ID 无效、重复或与节点冲突")]
    GroupId,
    #[error("代理组名称不能为空或包含控制字符")]
    GroupName,
    #[error("代理组至少需要包含一个成员节点")]
    EmptyGroup,
    #[error("代理组引用的成员不存在或存在循环引用")]
    GroupMember,
    #[error("代理组当前选中的成员不在成员列表中")]
    GroupSelection,
    #[error("规则的 ID 无效或重复")]
    RuleId,
    #[error("端口需要数字")]
    PortDigits,
    #[error("端口必须在 1 到 65535 之间")]
    PortRange,
    #[error("端口不能为 0")]
    ZeroPort,
    #[error("端口范围起点大于终点")]
    ReversedPorts,
    #[error("域名后缀无效")]
    DomainSuffix,
    #[error("域名关键字无效")]
    DomainKeyword,
    #[error("域名无效，支持精确域名、.后缀、*.后缀或 *关键字*")]
    Domain,
    #[error("进程名或路径无效")]
    ProcessPattern,
    #[error("CIDR 无效")]
    Network,
    #[error("地址范围无效，或展开的网段过多")]
    NetworkRange,
    #[error("出口网卡 ID 无效")]
    ViaNicId,
    #[error("出口网卡仅适用于代理或自适应动作；直连请使用指定网卡直连")]
    ViaNicAction,
    #[error("TCP/UDP 分别处理仅适用于同时匹配 TCP 与 UDP 的规则")]
    UdpActionProtocol,
    #[error("任一匹配需同时填写域名与地址")]
    AnyHostFields,
    #[error("配置无法导出为 TOML")]
    TomlExport,
    #[error("配置无法导出为 JSON")]
    JsonExport,
    #[error("配置超过 8 MiB")]
    ProfileSize,
    #[error("外部格式无法表示指定网卡，请使用原生格式")]
    InterfaceExport,
    #[error("外部格式无法表示网卡、分协议动作、任一匹配或扩展地址，请使用原生格式")]
    ExtendedExport,
    #[error("无法识别导入节点")]
    ProxyIdentity,
    #[error("导入包含同名同地址的重复节点，无法区分用量")]
    DuplicateProxy,
    #[error("导入的代理编号重复")]
    DuplicateNumber,
    #[error("导入的代理引用无效")]
    ImportReference,
    #[error("转换后的代理引用超过 8 MiB")]
    ReferenceSize,
    #[error("PPX 代理编号必须是正整数")]
    PpxNumber,
    #[error("PPX 节点编号重复")]
    PpxDuplicate,
    #[error("仅支持 PPX SOCKS5、SOCKS4 与 HTTPS（HTTP CONNECT）节点")]
    PpxProxy,
    #[error("无法转换 PPX 节点选项")]
    PpxOptions,
    #[error("PPX 节点缺少地址")]
    PpxHost,
    #[error("PPX 节点缺少有效端口")]
    PpxPort,
    #[error("PPX 动作需要唯一类型")]
    PpxType,
    #[error("PPX 规则引用不存在的节点")]
    PpxReference,
    #[error("无法转换 PPX 动作或代理链")]
    PpxChain,
    #[error("PPX 条件为空或含不支持的分隔符、排除项或引号")]
    PpxTerms,
    #[error("PPX 不支持地址范围、非标准数字地址或纯数字域名，请明确使用 IP 或 CIDR")]
    PpxAddress,
    #[error("PPX 通配域名必须同时列出根域名，否则无法无损转换")]
    PpxApex,
    #[error("不支持此 PPX 域名通配方式")]
    PpxWildcard,
    #[error("同一 PPX 条件中混用域名和 IP 会改变匹配逻辑")]
    PpxAlternatives,
    #[error("PPX 规则需要明确 enabled=true 或 false")]
    PpxEnabled,
    #[error("PPX XML 无效、过大或含 DTD")]
    PpxXml,
    #[error("缺少 PPX 根元素")]
    PpxRoot,
    #[error("仅支持 PPX v102 路由子集")]
    PpxVersion,
    #[error("PPX 默认规则必须位于末尾")]
    PpxOrder,
    #[error("PPX 必须以启用且没有筛选条件的默认规则结束，无法推断默认动作")]
    PpxDefault,
    #[error("PPX 含不支持的属性或命名空间")]
    PpxAttribute,
    #[error("PPX 含未支持的字段、选项或认证信息")]
    PpxFields,
    #[error("PPX 字段重复")]
    PpxDuplicateField,
    #[error("PPX 缺少必填字段")]
    PpxRequired,
    #[error("PPX 值包含嵌套元素或截断文本")]
    PpxValue,
    #[error("PPX 字段含未知属性")]
    PpxUnknown,
    #[error("PPX 必填字段不能为空")]
    PpxEmpty,
    #[error("PPX 代理引用无效")]
    PpxTarget,
    #[error("PPX 无法表示自适应组或指定网卡")]
    PpxRoute,
    #[error("PPX 条件包含分隔符、排除项、引号或多余空格")]
    PpxSeparators,
    #[error("PPX 子集无法保留传输协议限制")]
    PpxProtocol,
    #[error("PPX 无法保留域名和 CIDR 同时满足的条件")]
    PpxCombined,
    #[error("请使用默认动作表示 PPX 无条件规则")]
    PpxUnconditional,
    #[error("PPX 规则名称无效")]
    PpxName,
    #[error("PPX 子集无法表示域名关键字")]
    PpxKeyword,
    #[error("仅支持导出 SOCKS5、SOCKS4 与 HTTP CONNECT 节点到 PPX")]
    PpxExport,
    #[error("PPX 子集不支持 UDP 节点，请使用原生格式")]
    PpxUdp,
    #[error("Clash 节点名为空或含特殊字符")]
    ClashName,
    #[error("Clash 节点名重复或使用保留字")]
    ClashReserved,
    #[error("Clash 规则引用未知节点或策略组")]
    ClashReference,
    #[error("Clash 子集不接受 YAML 锚点、别名、标签或通配符")]
    ClashSyntax,
    #[error("Clash YAML 格式有误或含不支持的字段，仅支持受支持类型的节点和规则列表")]
    ClashFormat,
    #[error("仅支持本机 Clash 规则模式")]
    ClashMode,
    #[error("仅支持 Clash socks5、socks4、http（可带 tls）和 ss（AEAD 加密）节点及对应的凭据字段")]
    ClashProtocol,
    #[error("MATCH 必须为 Clash 最后一条规则")]
    ClashOrder,
    #[error("Clash 规则不能包含控制字符")]
    ClashControl,
    #[error("Clash 规则缺少条件或动作")]
    ClashCondition,
    #[error("Clash 规则必须明确指定末尾 MATCH 动作")]
    ClashDefault,
    #[error("Clash 代理引用无效")]
    ClashTarget,
    #[error("Clash 子集不支持自适应组或指定网卡")]
    ClashRoute,
    #[error("Clash 子集仅支持 SOCKS5、SOCKS4、HTTP、HTTPS 与 Shadowsocks 节点")]
    ClashExport,
    #[error("Clash 规则展开超过 8 MiB")]
    ClashExpansion,
    #[error("Clash YAML 生成失败")]
    ClashYaml,
    #[error("Clash 条件为空或含歧义字符")]
    ClashTerm,
    #[error("PROCESS-NAME 不支持路径")]
    ClashProcess,
    #[error("Clash DST-PORT 子集只支持单个端口")]
    ClashPort,
    #[error("Clash CIDR 必须使用对应地址族及 no-resolve")]
    ClashCidr,
    #[error("Clash 规则附加选项不受支持")]
    ClashOptions,
    #[error("Clash 域名条件不能以点号开始")]
    ClashDomain,
    #[error("NETWORK 只支持 TCP 或 UDP")]
    ClashNetwork,
    #[error("Clash 规则类型不受支持")]
    ClashRule,
    #[error("Clash 无法保留已禁用规则")]
    ClashDisabled,
    #[error("Clash 子集仅支持单一条件类型，无法拆分组合条件或无条件规则")]
    ClashCombination,
    #[error("Clash 子集无法表示 QUIC 或 ICMP 限制")]
    ClashTransport,
    #[error("代理链的 ID 无效、重复或与节点、代理组冲突")]
    ChainId,
    #[error("代理链名称不能为空，名称和备注不能含控制字符")]
    ChainName,
    #[error("代理链需要 2 至 8 跳")]
    ChainLength,
    #[error("代理链的某一跳不存在，或引用了另一条代理链")]
    ChainHop,
    #[error("代理链中同一节点或代理组重复出现")]
    ChainDuplicateHop,
    #[error("代理链的某一跳是包含代理链的代理组")]
    ChainNestedGroup,
}

impl Issue {
    pub(crate) fn at(self, position: Position) -> anyhow::Error {
        anyhow::Error::new(self).context(position)
    }
}
