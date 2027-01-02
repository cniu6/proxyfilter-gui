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
    private var owner: OwnerProcess?
    private var ownerAlive = false
    private var ownerCheckInFlight = false
    private var watchdog: DispatchSourceTimer?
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
        // Options saved by an app that is no longer running would send every
        // flow to a closed port; refuse them so the system stays direct.
        guard let running = OwnerProcess.current(pid_t(bitPattern: config.ownerPid)) else {
            os_log("bridge owner is not running", log: log, type: .error)
            return completionHandler(NSError(domain: "proxyfilter.ne", code: 2, userInfo: [
                NSLocalizedDescriptionKey: "ProxyFilter 未在运行，请从应用重新启动 / ProxyFilter is not running. Start the proxy from the app.",
            ]))
        }
        relaysLock.lock()
        bridge = config
        owner = running
        ownerAlive = true
        relaysLock.unlock()
        startWatchdog()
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
        setTunnelNetworkSettings(settings) { [weak self] error in
            if error != nil {
                self?.detach()
            }
            completionHandler(error)
        }
    }

    override func stopProxy(with reason: NEProviderStopReason, completionHandler: @escaping () -> Void) {
        detach()
        completionHandler()
    }

    /// Forget the bridge and close every relay; new flows then go direct.
    private func detach() {
        relaysLock.lock()
        let (timer, active) = clearStateLocked()
        relaysLock.unlock()
        timer?.cancel()
        for relay in active {
            relay.cancel()
        }
    }

    private func clearStateLocked() -> (DispatchSourceTimer?, [ManagedRelay]) {
        bridge = nil
        owner = nil
        ownerAlive = false
        let timer = watchdog
        watchdog = nil
        let active = Array(relays.values)
        relays.removeAll()
        return (timer, active)
    }

    /// Verify that `current` is still running; detach and cancel the proxy
    /// immediately if the owner process has exited or been replaced.
    @discardableResult
    private func verifyOwnerAlive(_ current: OwnerProcess) -> Bool {
        let alive = current.alive
        relaysLock.lock()
        let sameOwner = owner.map {
            $0.pid == current.pid && $0.seconds == current.seconds && $0.micros == current.micros
        } ?? false
        guard sameOwner else {
            relaysLock.unlock()
            return false
        }
        if alive {
            ownerAlive = true
            relaysLock.unlock()
            return true
        }
        let (staleTimer, active) = clearStateLocked()
        relaysLock.unlock()
        staleTimer?.cancel()
        for relay in active {
            relay.cancel()
        }
        os_log("bridge owner exited; stopping the proxy", log: log, type: .error)
        cancelProxyWithError(nil)
        return false
    }

    private func scheduleOwnerRecheck() {
        relaysLock.lock()
        guard let current = owner, !ownerCheckInFlight else {
            relaysLock.unlock()
            return
        }
        ownerCheckInFlight = true
        relaysLock.unlock()
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self else { return }
            self.verifyOwnerAlive(current)
            self.relaysLock.lock()
            self.ownerCheckInFlight = false
            self.relaysLock.unlock()
        }
    }

    /// When the app is killed, logged out or crashes it cannot stop us, so we
    /// stop ourselves instead of holding every app's traffic.
    private func startWatchdog() {
        let timer = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .utility))
        timer.schedule(deadline: .now() + 2, repeating: 2)
        timer.setEventHandler { [weak self] in
            guard let self = self else { return }
            self.relaysLock.lock()
            guard let current = self.owner else {
                self.relaysLock.unlock()
                return
            }
            self.relaysLock.unlock()
            self.verifyOwnerAlive(current)
        }
        relaysLock.lock()
        guard owner != nil else {
            relaysLock.unlock()
            timer.cancel()
            timer.resume()
            return
        }
        let old = watchdog
        watchdog = timer
        relaysLock.unlock()
        old?.cancel()
        timer.resume()
    }

    override func handleNewFlow(_ flow: NEAppProxyFlow) -> Bool {
        relaysLock.lock()
        let currentBridge = bridge
        let currentOwner = owner
        let alive = ownerAlive
        relaysLock.unlock()
        // Between the app's exit and the watchdog, flows still go direct.
        guard alive, let bridge = currentBridge, let currentOwner, let app = identity(of: flow) else {
            return false
        }
        // The ProxyFilter app's own upstream connections go straight out.
        // Recheck owner liveness immediately so a crashed owner cannot leave
        // a 2-second stale window or let a reused PID bypass the proxy.
        if app.pid == bridge.ownerPid {
            verifyOwnerAlive(currentOwner)
            return false
        }
        let onConnectFailure: () -> Void = { [weak self] in
            self?.scheduleOwnerRecheck()
        }
        if let tcp = flow as? NEAppProxyTCPFlow {
            let r = TCPRelay(flow: tcp, bridge: bridge, app: app, onBridgeConnectFailure: onConnectFailure)
            let id = ObjectIdentifier(r)
            guard registerRelay(r, id: id) else { return false }
            r.start { [weak self] in self?.removeRelay(id) }
            return true
        }
        if let udp = flow as? NEAppProxyUDPFlow {
            let r = UDPRelay(flow: udp, bridge: bridge, app: app, onBridgeConnectFailure: onConnectFailure)
            let id = ObjectIdentifier(r)
            guard registerRelay(r, id: id) else { return false }
            r.start { [weak self] in self?.removeRelay(id) }
            return true
        }
        return false
    }

    private func registerRelay(_ relay: ManagedRelay, id: ObjectIdentifier) -> Bool {
        relaysLock.lock()
        guard ownerAlive, bridge != nil else {
            relaysLock.unlock()
            return false
        }
        relays[id] = relay
        relaysLock.unlock()
        return true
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
