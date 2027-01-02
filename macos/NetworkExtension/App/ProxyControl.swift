// Installs the system extension and drives the NETransparentProxyManager.

import Darwin
import Foundation
import NetworkExtension
import Security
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
              let port = Self.strictNumber(json["port"]), let token = json["token"] as? String,
              let pid = Self.strictNumber(json["pid"]),
              let portNumber = UInt16(port.stringValue), portNumber > 0,
              let process = UInt32(pid.stringValue), process > 0, process <= UInt32(pid_t.max),
              token.utf8.count == 64, token.allSatisfy({ $0.isASCII && $0.isHexDigit })
        else { Self.fail("启动参数无效 / Invalid startup options", code: 64) }
        let targetPid = pid_t(bitPattern: process)
        let parentPid = getppid()
        guard Self.verifyAuthorizedProcess(parentPid),
              (targetPid == parentPid || Self.verifyAuthorizedProcess(targetPid))
        else { Self.fail("调用方身份校验失败 / Caller verification failed", code: 77) }
        let options: [String: NSObject] = [
            "port": NSNumber(value: portNumber),
            "token": token as NSString,
            "pid": NSNumber(value: process),
        ]
        activate { [self] in
            withManager(create: true) { manager in
                manager.isEnabled = true
                manager.saveToPreferences { error in
                    guard error == nil else { Self.fail("无法保存代理配置，请检查授权 / Could not save the proxy configuration. Check permissions.") }
                    manager.loadFromPreferences { error in
                        guard error == nil else { Self.fail("无法重新读取代理配置 / Could not reload the proxy configuration") }
                        let launch = {
                            do {
                                try manager.connection.startVPNTunnel(options: options)
                            } catch {
                                Self.fail("无法启动透明代理，请检查系统授权 / Could not start the proxy. Check system approval.")
                            }
                            self.wait(for: manager, until: .connected, seconds: 20)
                        }
                        let currentStatus = manager.connection.status
                        if currentStatus != .disconnected && currentStatus != .invalid {
                            manager.connection.stopVPNTunnel()
                            self.waitForDisconnect(of: manager, seconds: 5) { disconnected in
                                guard disconnected else {
                                    Self.fail("旧代理会话未能及时停止，请重试 / Previous proxy session did not disconnect in time.")
                                }
                                launch()
                            }
                        } else {
                            launch()
                        }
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
                if wanted == .connected {
                    manager.connection.stopVPNTunnel()
                    self.waitForDisconnect(of: manager, seconds: 1.5) { _ in
                        Self.fail("等待代理状态超时 / Timed out waiting for the proxy")
                    }
                    return
                }
                Self.fail("等待代理状态超时 / Timed out waiting for the proxy")
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: check)
        }
        check()
    }

    private func waitForDisconnect(
        of manager: NETransparentProxyManager,
        seconds: Double,
        completion: @escaping (Bool) -> Void
    ) {
        let deadline = Date().addingTimeInterval(seconds)
        func check() {
            if manager.connection.status == .disconnected {
                completion(true)
                return
            }
            if Date() >= deadline {
                completion(false)
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(100), execute: check)
        }
        check()
    }

    private static func strictNumber(_ value: Any?) -> NSNumber? {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID()
        else { return nil }
        return number
    }

    private static func processPath(for pid: pid_t) -> String? {
        guard pid > 0 else { return nil }
        var buffer = [UInt8](repeating: 0, count: 4096)
        let length = proc_pidpath(pid, &buffer, UInt32(buffer.count))
        guard length > 0, Int(length) <= buffer.count,
              let raw = String(bytes: buffer[..<Int(length)], encoding: .utf8),
              !raw.isEmpty, !raw.contains("\0")
        else { return nil }
        return URL(fileURLWithPath: raw).resolvingSymlinksInPath().path
    }

    private static func allowedCallerPaths() -> Set<String> {
        var allowed = Set<String>()
        if let exeURL = Bundle.main.executableURL?.resolvingSymlinksInPath() {
            allowed.insert(
                exeURL.deletingLastPathComponent()
                    .appendingPathComponent("proxyfilter")
                    .resolvingSymlinksInPath().path
            )
        }
        allowed.insert(
            Bundle.main.bundleURL.resolvingSymlinksInPath()
                .appendingPathComponent("Contents/MacOS/proxyfilter")
                .resolvingSymlinksInPath().path
        )
        return allowed
    }

    private static func teamIdentifier(of code: SecCode) -> String? {
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess,
              let staticCode else { return nil }
        var info: CFDictionary?
        let flags = SecCSFlags(rawValue: UInt32(kSecCSSigningInformation))
        guard SecCodeCopySigningInformation(staticCode, flags, &info) == errSecSuccess,
              let dict = info as? [String: Any],
              let team = dict[kSecCodeInfoTeamIdentifier as String] as? String,
              !team.isEmpty
        else { return nil }
        return team
    }

    private static func selfTeamIdentifier() -> String? {
        var selfCode: SecCode?
        guard SecCodeCopySelf([], &selfCode) == errSecSuccess,
              let selfCode,
              SecCodeCheckValidity(selfCode, [], nil) == errSecSuccess
        else { return nil }
        return teamIdentifier(of: selfCode)
    }

    private static func verifyAuthorizedProcess(_ pid: pid_t) -> Bool {
        guard pid > 0 else { return false }
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0,
              size == MemoryLayout<kinfo_proc>.stride,
              info.kp_proc.p_pid == pid,
              info.kp_proc.p_stat != SZOMB,
              info.kp_eproc.e_ucred.cr_uid == geteuid(),
              info.kp_eproc.e_pcred.p_ruid == getuid()
        else { return false }

        guard let resolvedPath = processPath(for: pid),
              allowedCallerPaths().contains(resolvedPath)
        else { return false }

        guard let myTeam = selfTeamIdentifier() else {
            // Unsigned development build: UID and host-bundle/executable-dir path
            // checks above already ran.
            return true
        }

        var guestCode: SecCode?
        let attrs = [kSecGuestAttributePid as String: NSNumber(value: pid)] as CFDictionary
        guard SecCodeCopyGuestWithAttributes(nil, attrs, [], &guestCode) == errSecSuccess,
              let guestCode,
              SecCodeCheckValidity(guestCode, [], nil) == errSecSuccess,
              teamIdentifier(of: guestCode) == myTeam
        else { return false }

        var staticCode: SecStaticCode?
        var url: CFURL?
        guard SecCodeCopyStaticCode(guestCode, [], &staticCode) == errSecSuccess,
              let staticCode,
              SecCodeCopyPath(staticCode, [], &url) == errSecSuccess,
              let url
        else { return false }
        let codePath = (url as URL).resolvingSymlinksInPath().path
        return codePath == resolvedPath || resolvedPath.hasPrefix(codePath + "/")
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
