// Installs the system extension and drives the NETransparentProxyManager.

import Foundation
import NetworkExtension
import SystemExtensions

final class ProxyControl: NSObject, OSSystemExtensionRequestDelegate {
    /// The extension's bundle identifier, written into Info.plist by build.sh.
    static let extensionID: String = Bundle.main.object(forInfoDictionaryKey: "PFExtensionIdentifier") as? String
        ?? "\(Bundle.main.bundleIdentifier ?? "com.proxyfilter.gui").proxy"

    private var afterActivation: (() -> Void)?

    static func fail(_ message: String, code: Int32 = 1) -> Never {
        FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
        exit(code)
    }

    static func done(_ output: String? = nil) -> Never {
        if let output { print(output) }
        exit(0)
    }

    // MARK: commands

    func start() {
        let input = FileHandle.standardInput.readDataToEndOfFile()
        guard let json = try? JSONSerialization.jsonObject(with: input) as? [String: Any],
              let port = json["port"] as? NSNumber, let token = json["token"] as? String,
              let pid = json["pid"] as? NSNumber
        else { Self.fail("启动参数不完整", code: 64) }
        let options: [String: NSObject] = ["port": port, "token": token as NSString, "pid": pid]
        activate { [self] in
            withManager(create: true) { manager in
                manager.isEnabled = true
                manager.saveToPreferences { error in
                    if let error { Self.fail("保存代理配置失败（可能被拒绝）：\(error.localizedDescription)") }
                    manager.loadFromPreferences { _ in
                        do {
                            try manager.connection.startVPNTunnel(options: options)
                        } catch {
                            Self.fail("无法启动透明代理：\(error.localizedDescription)")
                        }
                        self.wait(for: manager, until: .connected, seconds: 20)
                    }
                }
            }
        }
    }

    func stop() {
        withManager(create: false) { [self] manager in
            manager.connection.stopVPNTunnel()
            wait(for: manager, until: .disconnected, seconds: 10)
        }
    }

    func status() {
        withManager(create: false) { manager in
            switch manager.connection.status {
            case .connected: Self.done("connected")
            case .connecting, .reasserting: Self.done("connecting")
            default: Self.done("disconnected")
            }
        }
    }

    func uninstall() {
        withManager(create: false) { [self] manager in
            manager.connection.stopVPNTunnel()
            manager.removeFromPreferences { _ in
                let request = OSSystemExtensionRequest.deactivationRequest(
                    forExtensionWithIdentifier: Self.extensionID, queue: .main)
                request.delegate = self
                self.afterActivation = { Self.done("uninstalled") }
                OSSystemExtensionManager.shared.submitRequest(request)
            }
        }
    }

    // MARK: helpers

    private func activate(then next: @escaping () -> Void) {
        afterActivation = next
        let request = OSSystemExtensionRequest.activationRequest(
            forExtensionWithIdentifier: Self.extensionID, queue: .main)
        request.delegate = self
        OSSystemExtensionManager.shared.submitRequest(request)
        // The user may need a while to approve it in System Settings.
        DispatchQueue.main.asyncAfter(deadline: .now() + 180) {
            Self.fail("等待系统扩展获批超时。请在“系统设置 → 隐私与安全性”里允许 ProxyFilter 的系统扩展后再启动", code: 3)
        }
    }

    private func withManager(create: Bool, _ body: @escaping (NETransparentProxyManager) -> Void) {
        NETransparentProxyManager.loadAllFromPreferences { managers, error in
            if let error { Self.fail("读取代理配置失败：\(error.localizedDescription)") }
            let ours = managers?.first {
                ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == Self.extensionID
            }
            if let ours { return body(ours) }
            guard create else { Self.done("not-configured") }
            let manager = NETransparentProxyManager()
            let proto = NETunnelProviderProtocol()
            proto.providerBundleIdentifier = Self.extensionID
            proto.serverAddress = "127.0.0.1"
            manager.protocolConfiguration = proto
            manager.localizedDescription = "ProxyFilter"
            body(manager)
        }
    }

    private func wait(for manager: NETransparentProxyManager, until wanted: NEVPNStatus, seconds: Double) {
        let started = Date()
        let deadline = started.addingTimeInterval(seconds)
        func check() {
            let status = manager.connection.status
            if status == wanted { Self.done(wanted == .connected ? "connected" : "disconnected") }
            // Disconnected again after it had time to start: the provider refused.
            if wanted == .connected && status == .disconnected && Date().timeIntervalSince(started) > 2 {
                Self.fail("透明代理启动后立即断开，请在“控制台”里查看 proxyfilter.ne 的日志")
            }
            if Date() > deadline { Self.fail("等待透明代理状态变为 \(wanted.rawValue) 超时") }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: check)
        }
        check()
    }

    // MARK: OSSystemExtensionRequestDelegate

    func request(_ request: OSSystemExtensionRequest,
                 actionForReplacingExtension existing: OSSystemExtensionProperties,
                 withExtension ext: OSSystemExtensionProperties) -> OSSystemExtensionRequest.ReplacementAction {
        .replace
    }

    func requestNeedsUserApproval(_ request: OSSystemExtensionRequest) {
        FileHandle.standardError.write(
            "请在“系统设置 → 隐私与安全性”里允许 ProxyFilter 的系统扩展，批准后会自动继续\n".data(using: .utf8)!)
    }

    func request(_ request: OSSystemExtensionRequest,
                 didFinishWithResult result: OSSystemExtensionRequest.Result) {
        if result == .willCompleteAfterReboot {
            Self.fail("系统扩展要重启电脑后才能生效", code: 3)
        }
        afterActivation?()
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        Self.fail("安装系统扩展失败：\(error.localizedDescription)", code: 3)
    }
}
