// Installs the system extension and drives the NETransparentProxyManager.

import Foundation
import NetworkExtension
import SystemExtensions

final class ProxyControl: NSObject, OSSystemExtensionRequestDelegate {
    /// The extension's bundle identifier, written into Info.plist by build.sh.
    static let extensionID: String = Bundle.main.object(forInfoDictionaryKey: "PFExtensionIdentifier") as? String
        ?? "\(Bundle.main.bundleIdentifier ?? "com.proxyfiltergui.desktop").proxy"

    private var afterActivation: (() -> Void)?
    private var uninstalling = false
    private var removedPreferences = false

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
        let input = FileHandle.standardInput.readData(ofLength: 4097)
        guard input.count <= 4096, let json = try? JSONSerialization.jsonObject(with: input) as? [String: Any],
              let port = json["port"] as? NSNumber, let token = json["token"] as? String,
              let pid = json["pid"] as? NSNumber,
              let portNumber = UInt16(port.stringValue), portNumber > 0,
              let process = UInt32(pid.stringValue), process > 0,
              token.utf8.count == 64, token.allSatisfy({ $0.isASCII && $0.isHexDigit })
        else { Self.fail("启动参数无效 / Invalid startup options", code: 64) }
        let options: [String: NSObject] = ["port": port, "token": token as NSString, "pid": pid]
        activate { [self] in
            withManager(create: true) { manager in
                manager.isEnabled = true
                manager.saveToPreferences { error in
                    guard error == nil else { Self.fail("无法保存代理配置，请检查授权 / Could not save the proxy configuration. Check permissions.") }
                    manager.loadFromPreferences { error in
                        guard error == nil else { Self.fail("无法重新读取代理配置 / Could not reload the proxy configuration") }
                        do {
                            try manager.connection.startVPNTunnel(options: options)
                        } catch {
                            Self.fail("无法启动透明代理，请检查系统授权 / Could not start the proxy. Check system approval.")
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
        uninstalling = true
        let deactivate = { [self] in
            let request = OSSystemExtensionRequest.deactivationRequest(
                forExtensionWithIdentifier: Self.extensionID, queue: .main)
            request.delegate = self
            self.afterActivation = { Self.done("uninstalled") }
            OSSystemExtensionManager.shared.submitRequest(request)
        }
        NETransparentProxyManager.loadAllFromPreferences { managers, error in
            guard error == nil else { Self.fail("无法读取代理配置 / Could not load the proxy configuration") }
            let ours = managers?.first {
                ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == Self.extensionID
            }
            guard let ours else {
                self.removedPreferences = false
                deactivate()
                return
            }
            ours.connection.stopVPNTunnel()
            ours.removeFromPreferences { error in
                guard error == nil else { Self.fail("无法移除代理配置 / Could not remove the proxy configuration") }
                self.removedPreferences = true
                deactivate()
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
        DispatchQueue.main.asyncAfter(deadline: .now() + 180) { [weak self] in
            guard self?.afterActivation != nil else { return }
            Self.fail("等待系统扩展获批超时，请在系统设置中允许该扩展 / Approval timed out. Allow the extension in System Settings.", code: 3)
        }
    }

    private func withManager(create: Bool, _ body: @escaping (NETransparentProxyManager) -> Void) {
        NETransparentProxyManager.loadAllFromPreferences { managers, error in
            guard error == nil else { Self.fail("无法读取代理配置 / Could not load the proxy configuration") }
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
                Self.fail("代理启动后断开，请检查系统扩展 / Proxy disconnected during startup. Check the system extension.")
            }
            if Date() > deadline {
                if wanted == .connected { manager.connection.stopVPNTunnel() }
                Self.fail("等待代理状态超时 / Timed out waiting for the proxy")
            }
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
            "请在“系统设置 → 隐私与安全性”里允许 ProxyFilter 的系统扩展，批准后会自动继续 / Allow the extension in System Settings to continue.\n".data(using: .utf8)!)
    }

    func request(_ request: OSSystemExtensionRequest,
                 didFinishWithResult result: OSSystemExtensionRequest.Result) {
        if result == .willCompleteAfterReboot {
            Self.fail("系统扩展要重启电脑后才能生效 / Restart your Mac to finish activation.", code: 3)
        }
        let next = afterActivation
        afterActivation = nil
        next?()
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        if uninstalling,
           let extError = error as? OSSystemExtensionError,
           extError.code == .extensionNotFound {
            Self.done(removedPreferences ? "uninstalled" : "not-configured")
        }
        Self.fail("系统扩展请求失败，请检查签名与授权 / Extension request failed. Check signing and approval.", code: 3)
    }
}
