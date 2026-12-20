// ProxyFilter's transparent proxy: every outbound TCP and UDP flow of other
// apps goes to the ProxyFilter app's loopback bridge, tagged with the app that
// opened it. Flows of the ProxyFilter app itself, and loopback traffic, are
// left to the system so nothing loops.

import Foundation
import NetworkExtension
import Security
import os.log

private let log = OSLog(subsystem: "proxyfilter.ne", category: "provider")

/// Registered under this plain name in Info.plist's NEProviderClasses.
@objc(TransparentProxyProvider)
final class TransparentProxyProvider: NETransparentProxyProvider {
    private var bridge: BridgeConfig?
    // Retain active relays until they close so `[weak self]` handlers stay alive.
    private var relays: [ObjectIdentifier: ManagedRelay] = [:]
    private let relaysLock = NSLock()

    override func startProxy(options: [String: Any]?, completionHandler: @escaping (Error?) -> Void) {
        guard let config = BridgeConfig(options: options) else {
            os_log("missing bridge options", log: log, type: .error)
            return completionHandler(NSError(domain: "proxyfilter.ne", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "桥接配置无效，请从应用重新启动 / Invalid bridge configuration. Restart the proxy from the app.",
            ]))
        }
        relaysLock.lock()
        bridge = config
        relaysLock.unlock()
        let settings = NETransparentProxyNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
        settings.includedNetworkRules = [
            NENetworkRule(remoteNetwork: nil, remotePrefix: 0, localNetwork: nil, localPrefix: 0,
                          protocol: .TCP, direction: .outbound),
            NENetworkRule(remoteNetwork: nil, remotePrefix: 0, localNetwork: nil, localPrefix: 0,
                          protocol: .UDP, direction: .outbound),
        ]
        settings.excludedNetworkRules = [
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "0.0.0.0", port: "0"),
                          prefix: 8, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "127.0.0.0", port: "0"),
                          prefix: 8, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "169.254.0.0", port: "0"),
                          prefix: 16, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "224.0.0.0", port: "0"),
                          prefix: 4, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "255.255.255.255", port: "0"),
                          prefix: 32, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "::", port: "0"),
                          prefix: 128, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "::1", port: "0"),
                          prefix: 128, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "fe80::", port: "0"),
                          prefix: 10, protocol: .any),
            NENetworkRule(destinationNetwork: NWHostEndpoint(hostname: "ff00::", port: "0"),
                          prefix: 8, protocol: .any),
        ]
        setTunnelNetworkSettings(settings) { error in completionHandler(error) }
    }

    override func stopProxy(with reason: NEProviderStopReason, completionHandler: @escaping () -> Void) {
        relaysLock.lock()
        bridge = nil
        let active = Array(relays.values)
        relays.removeAll()
        relaysLock.unlock()
        for relay in active {
            relay.cancel()
        }
        completionHandler()
    }

    override func handleNewFlow(_ flow: NEAppProxyFlow) -> Bool {
        relaysLock.lock()
        let currentBridge = bridge
        relaysLock.unlock()
        guard let bridge = currentBridge, let app = identity(of: flow) else { return false }
        // The ProxyFilter app's own upstream connections go straight out.
        if app.pid == bridge.ownerPid { return false }
        if let tcp = flow as? NEAppProxyTCPFlow {
            let r = TCPRelay(flow: tcp, bridge: bridge, app: app)
            let id = ObjectIdentifier(r)
            registerRelay(r, id: id)
            r.start { [weak self] in self?.removeRelay(id) }
            return true
        }
        if let udp = flow as? NEAppProxyUDPFlow {
            let r = UDPRelay(flow: udp, bridge: bridge, app: app)
            let id = ObjectIdentifier(r)
            registerRelay(r, id: id)
            r.start { [weak self] in self?.removeRelay(id) }
            return true
        }
        return false
    }

    private func registerRelay(_ relay: ManagedRelay, id: ObjectIdentifier) {
        relaysLock.lock()
        relays[id] = relay
        relaysLock.unlock()
    }

    private func removeRelay(_ id: ObjectIdentifier) {
        relaysLock.lock()
        relays.removeValue(forKey: id)
        relaysLock.unlock()
    }

    /// PID and executable path from the flow's audit token.
    private func identity(of flow: NEAppProxyFlow) -> AppIdentity? {
        guard let token = flow.metaData.sourceAppAuditToken,
              token.count == MemoryLayout<audit_token_t>.size else { return nil }
        var audit = audit_token_t()
        _ = withUnsafeMutableBytes(of: &audit) { token.copyBytes(to: $0) }
        let pid = audit.val.5
        var code: SecCode?
        let attrs = [kSecGuestAttributeAudit as String: token as CFData] as CFDictionary
        var path = ""
        if SecCodeCopyGuestWithAttributes(nil, attrs, [], &code) == errSecSuccess, let code {
            var staticCode: SecStaticCode?
            var url: CFURL?
            if SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode,
               SecCodeCopyPath(staticCode, [], &url) == errSecSuccess, let url {
                path = executablePath(of: url as URL)
            }
        }
        return AppIdentity(pid: pid, path: path)
    }

    /// For a bundle, the main executable inside it; otherwise the file itself.
    private func executablePath(of url: URL) -> String {
        if let bundle = Bundle(url: url), let exe = bundle.executableURL { return exe.path }
        return url.path
    }
}
