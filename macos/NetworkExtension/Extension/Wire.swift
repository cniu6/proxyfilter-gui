// The loopback protocol to ProxyFilter's bridge. Must match
// crates/proxyfilter-engine/src/redirect/ne/wire.rs byte for byte.
//
// header   = "PFNE" version:u8=1 token:[32] kind:u8(1 tcp, 2 udp)
//            pid:u32 path_len:u16 path:utf8 src:endpoint dst:endpoint
// endpoint = 0 | 4 ip[4] port:u16 | 6 ip[16] port:u16 | 3 len:u8 host port:u16
// udp      : dst:endpoint len:u16 payload (both directions; replies carry the source)

import Darwin
import Foundation
import Network
import NetworkExtension
import Security

enum Wire {
    static let kindTCP: UInt8 = 1
    static let kindUDP: UInt8 = 2

    static func u16(_ v: UInt16) -> Data { Data([UInt8(v >> 8), UInt8(v & 0xff)]) }

    static func u32(_ v: UInt32) -> Data {
        Data([UInt8(v >> 24), UInt8((v >> 16) & 0xff), UInt8((v >> 8) & 0xff), UInt8(v & 0xff)])
    }

    private static func validDestinationV4(_ raw: Data) -> Bool {
        guard raw.count == 4 else { return false }
        let b0 = raw[raw.startIndex]
        let isBroadcast = b0 == 255 && raw[raw.startIndex + 1] == 255
            && raw[raw.startIndex + 2] == 255 && raw[raw.startIndex + 3] == 255
        return b0 != 0 && (b0 & 0xf0) != 224 && !isBroadcast
    }

    private static func validDestinationV6(_ raw: Data) -> Bool {
        guard raw.count == 16 else { return false }
        if raw.allSatisfy({ $0 == 0 }) || raw[raw.startIndex] == 0xff {
            return false
        }
        let mappedPrefix = Data([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff])
        if raw.prefix(12) == mappedPrefix {
            return validDestinationV4(Data(raw.suffix(4)))
        }
        return true
    }

    private static func isLinkLocalV6(_ raw: Data) -> Bool {
        guard raw.count == 16 else { return false }
        return raw[raw.startIndex] == 0xfe && (raw[raw.startIndex + 1] & 0xc0) == 0x80
    }

    private static func validHostName(_ host: String) -> Bool {
        !host.isEmpty && host.utf8.count <= 255 && !host.contains("%")
            && host.rangeOfCharacter(from: .whitespacesAndNewlines) == nil
            && host.rangeOfCharacter(from: .controlCharacters) == nil
    }

    private static func stripBrackets(_ host: String) -> String {
        (host.hasPrefix("[") && host.hasSuffix("]"))
            ? String(host.dropFirst().dropLast())
            : host
    }

    /// Never truncate an identity, host, or payload into a different valid value.
    /// `NWHostEndpoint` is used throughout: plain `NWEndpoint` is ambiguous once
    /// both the Network and NetworkExtension modules are imported.
    static func endpoint(_ ep: NWHostEndpoint?, destination: Bool) -> Data? {
        guard let ep else { return destination ? nil : Data([0]) }
        guard let port = UInt16(ep.port),
              !destination || port != 0 else { return destination ? nil : Data([0]) }
        let rawName = stripBrackets(ep.hostname)
        let name: String
        if let zone = rawName.firstIndex(of: "%") {
            let candidate = stripBrackets(String(rawName[..<zone]))
            if !destination {
                name = candidate
            } else if rawName.index(after: zone) < rawName.endIndex,
                      let v6 = IPv6Address(candidate),
                      !isLinkLocalV6(v6.rawValue) {
                // Scoped global/ULA IPv6 destinations drop the interface zone on the wire,
                // whereas scoped link-local fe80::/10 destinations cannot be routed by host
                // bridge sockets without their scope ID and remain rejected.
                name = candidate
            } else {
                return nil
            }
        } else {
            name = rawName
        }
        guard validHostName(name) else { return destination ? nil : Data([0]) }
        if let v4 = IPv4Address(name) {
            if destination && !validDestinationV4(v4.rawValue) { return nil }
            return Data([4]) + v4.rawValue + u16(port)
        }
        if let v6 = IPv6Address(name) {
            if destination && !validDestinationV6(v6.rawValue) { return nil }
            return Data([6]) + v6.rawValue + u16(port)
        }
        if !destination { return Data([0]) }
        let bytes = Data(name.utf8)
        return Data([3, UInt8(bytes.count)]) + bytes + u16(port)
    }

    static func header(token: Data, kind: UInt8, pid: UInt32, path: String,
                       src: NWHostEndpoint?, dst: NWHostEndpoint?) -> Data? {
        guard token.count == 32, kind == kindTCP || kind == kindUDP, path.utf8.count <= 4096,
              let source = endpoint(src, destination: false),
              let target = endpoint(dst, destination: kind == kindTCP) else { return nil }
        let pathBytes = Data(path.utf8)
        var out = Data("PFNE".utf8)
        out.append(1)
        out.append(token)
        out.append(kind)
        out.append(u32(pid))
        out.append(u16(UInt16(pathBytes.count)))
        out.append(pathBytes)
        out.append(source)
        out.append(target)
        return out
    }

    static func frame(_ ep: NWHostEndpoint, _ payload: Data) -> Data? {
        guard let size = UInt16(exactly: payload.count),
              let target = endpoint(ep, destination: true) else { return nil }
        return target + u16(size) + payload
    }

    /// Parse one complete reply frame starting at `offset` inside `buffer`
    /// without copying the whole buffer. Advances `offset` when a frame is parsed.
    private static func parseFrame(in buffer: Data, offset: inout Int) throws -> (NWHostEndpoint, Data)? {
        let base = buffer.startIndex
        let count = buffer.count
        guard offset < count else { return nil }
        let family = buffer[base + offset]
        if family == 3 {
            guard count - offset >= 2 else { return nil }
            let hostLen = Int(buffer[base + offset + 1])
            guard hostLen > 0 else { throw WireError.badFrame }
            let headerLen = 2 + hostLen + 2 + 2
            guard count - offset >= headerLen else { return nil }
            let hostStart = base + offset + 2
            let hostEnd = hostStart + hostLen
            guard let host = String(data: buffer[hostStart..<hostEnd], encoding: .utf8),
                  validHostName(host) else { throw WireError.badFrame }
            let bare = stripBrackets(host)
            if let v4 = IPv4Address(bare), !validDestinationV4(v4.rawValue) {
                throw WireError.badFrame
            }
            if let v6 = IPv6Address(bare), !validDestinationV6(v6.rawValue) {
                throw WireError.badFrame
            }
            let port = UInt16(buffer[hostEnd]) << 8 | UInt16(buffer[hostEnd + 1])
            guard port != 0 else { throw WireError.badFrame }
            let len = Int(UInt16(buffer[hostEnd + 2]) << 8 | UInt16(buffer[hostEnd + 3]))
            guard count - offset >= headerLen + len else { return nil }
            let payloadStart = base + offset + headerLen
            let payload = Data(buffer[payloadStart..<(payloadStart + len)])
            offset += headerLen + len
            return (NWHostEndpoint(hostname: bare, port: String(port)), payload)
        }
        let ipLen: Int
        switch family {
        case 4: ipLen = 4
        case 6: ipLen = 16
        default: throw WireError.badFrame
        }
        let headerLen = 1 + ipLen + 2 + 2
        guard count - offset >= headerLen else { return nil }
        let ipStart = base + offset + 1
        let ipEnd = ipStart + ipLen
        let ipBytes = Data(buffer[ipStart..<ipEnd])
        if family == 4 && !validDestinationV4(ipBytes) {
            throw WireError.badFrame
        }
        if family == 6 && !validDestinationV6(ipBytes) {
            throw WireError.badFrame
        }
        let port = UInt16(buffer[ipEnd]) << 8 | UInt16(buffer[ipEnd + 1])
        guard port != 0 else { throw WireError.badFrame }
        let len = Int(UInt16(buffer[ipEnd + 2]) << 8 | UInt16(buffer[ipEnd + 3]))
        guard count - offset >= headerLen + len else { return nil }
        let payloadStart = base + offset + headerLen
        let payload = Data(buffer[payloadStart..<(payloadStart + len)])
        offset += headerLen + len
        let host = family == 4 ? "\(IPv4Address(ipBytes)!)" : "\(IPv6Address(ipBytes)!)"
        return (NWHostEndpoint(hostname: host, port: String(port)), payload)
    }

    private static func trimFront(_ buffer: inout Data, consumed: Int) {
        if consumed == buffer.count {
            buffer.removeAll(keepingCapacity: true)
        } else if consumed > 0 {
            buffer.removeFirst(consumed)
        }
    }

    /// Take one complete reply frame off the front of `buffer`, if present.
    /// Returns nil when more bytes are needed; throws on garbage.
    static func takeFrame(_ buffer: inout Data) throws -> (NWHostEndpoint, Data)? {
        var consumed = 0
        guard let frame = try parseFrame(in: buffer, offset: &consumed) else { return nil }
        trimFront(&buffer, consumed: consumed)
        return frame
    }

    /// Parse all complete reply frames from the front of `buffer` using a single
    /// offset cursor and trimming consumed bytes once.
    static func takeFrames(_ buffer: inout Data) throws -> ([NWHostEndpoint], [Data]) {
        var sources: [NWHostEndpoint] = []
        var payloads: [Data] = []
        var consumed = 0
        while let (source, payload) = try parseFrame(in: buffer, offset: &consumed) {
            sources.append(source)
            payloads.append(payload)
        }
        trimFront(&buffer, consumed: consumed)
        return (sources, payloads)
    }
}

enum WireError: Error { case badFrame }

/// The app that started the proxy, known by pid and start time so a reused
/// pid never passes for it. When it is gone the bridge is gone with it.
struct OwnerProcess {
    let pid: pid_t
    let seconds: Int
    let micros: Int32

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

    private static func isHostAppExecutable(_ resolvedPath: String) -> Bool {
        let url = URL(fileURLWithPath: resolvedPath)
        guard url.lastPathComponent == "proxyfilter" else { return false }
        let macosDir = url.deletingLastPathComponent()
        let contentsDir = macosDir.deletingLastPathComponent()
        let bundleDir = contentsDir.deletingLastPathComponent()
        return macosDir.lastPathComponent == "MacOS"
            && contentsDir.lastPathComponent == "Contents"
            && bundleDir.pathExtension == "app"
    }

    private static func isSystemExtensionProcess() -> Bool {
        if Bundle.main.bundleURL.pathExtension == "systemextension" {
            return true
        }
        if let selfPath = processPath(for: getpid()) {
            return selfPath.contains(".systemextension/Contents/MacOS/")
        }
        return false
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

    private static func verifyCodeAndPath(for pid: pid_t) -> Bool {
        guard let resolvedPath = processPath(for: pid) else { return false }
        if let myTeam = selfTeamIdentifier() {
            guard isHostAppExecutable(resolvedPath) else { return false }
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
        // Unsigned builds: enforce host app executable path inside the system
        // extension; standalone wire tests may inspect their own process.
        if isHostAppExecutable(resolvedPath) {
            return true
        }
        return !isSystemExtensionProcess() && pid == getpid()
    }

    /// The running process `pid`, or nil when there is none or identity checks fail.
    static func current(_ pid: pid_t) -> OwnerProcess? {
        guard let found = running(pid), verifyCodeAndPath(for: pid) else { return nil }
        return found
    }

    /// The running process `pid` by its start time alone.
    private static func running(_ pid: pid_t) -> OwnerProcess? {
        guard pid > 0 else { return nil }
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0,
              size == MemoryLayout<kinfo_proc>.stride,
              info.kp_proc.p_pid == pid,
              info.kp_proc.p_stat != SZOMB else { return nil }
        let started = info.kp_proc.p_un.__p_starttime
        return OwnerProcess(pid: pid, seconds: Int(started.tv_sec), micros: Int32(started.tv_usec))
    }

    /// Whether that same process still runs.
    /// Asked for every flow of the app itself, so no code signature check here:
    /// the identity was verified at start, and the start time pins the process.
    var alive: Bool {
        guard let now = OwnerProcess.running(pid) else { return false }
        return now.seconds == seconds && now.micros == micros
    }
}

/// Where the bridge is and who we must leave alone, from the start options.
struct BridgeConfig {
    let port: Network.NWEndpoint.Port
    let token: Data
    let ownerPid: UInt32

    private static func strictNumber(_ value: Any?) -> NSNumber? {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID()
        else { return nil }
        return number
    }

    init?(options: [String: Any]?) {
        guard let options,
              let portValue = Self.strictNumber(options["port"]),
              let port = UInt16(portValue.stringValue), port > 0,
              let hex = options["token"] as? String, hex.utf8.count == 64,
              hex.allSatisfy({ $0.isHexDigit && $0.isASCII }),
              let pidValue = Self.strictNumber(options["pid"]),
              let pid = UInt32(pidValue.stringValue), pid > 0, pid <= UInt32(pid_t.max),
              let nwPort = Network.NWEndpoint.Port(rawValue: port)
        else { return nil }
        var token = Data()
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            guard let byte = UInt8(hex[index..<next], radix: 16) else { return nil }
            token.append(byte)
            index = next
        }
        self.port = nwPort
        self.token = token
        self.ownerPid = pid
    }

    func connect() -> NWConnection {
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        return NWConnection(host: "127.0.0.1", port: port, using: NWParameters(tls: nil, tcp: tcp))
    }
}
