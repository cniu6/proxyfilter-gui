// The loopback protocol to ProxyFilter's bridge. Must match
// crates/proxyfilter-engine/src/redirect/ne/wire.rs byte for byte.
//
// header   = "PFNE" version:u8=1 token:[32] kind:u8(1 tcp, 2 udp)
//            pid:u32 path_len:u16 path:utf8 src:endpoint dst:endpoint
// endpoint = 0 | 4 ip[4] port:u16 | 6 ip[16] port:u16 | 3 len:u8 host port:u16
// udp      : dst:endpoint len:u16 payload (both directions; replies carry the source)

import Foundation
import Network
import NetworkExtension

enum Wire {
    static let kindTCP: UInt8 = 1
    static let kindUDP: UInt8 = 2

    static func u16(_ v: UInt16) -> Data { Data([UInt8(v >> 8), UInt8(v & 0xff)]) }

    static func u32(_ v: UInt32) -> Data {
        Data([UInt8(v >> 24), UInt8((v >> 16) & 0xff), UInt8((v >> 8) & 0xff), UInt8(v & 0xff)])
    }

    /// Encode an NWHostEndpoint (numeric or by name); nil encodes as "none".
    static func endpoint(_ ep: NWEndpoint?) -> Data {
        guard let host = ep as? NWHostEndpoint, let port = UInt16(host.port) else { return Data([0]) }
        let name = host.hostname.split(separator: "%").first.map(String.init) ?? host.hostname
        if let v4 = IPv4Address(name) { return Data([4]) + v4.rawValue + u16(port) }
        if let v6 = IPv6Address(name) { return Data([6]) + v6.rawValue + u16(port) }
        let bytes = Data(name.utf8.prefix(255))
        return Data([3, UInt8(bytes.count)]) + bytes + u16(port)
    }

    static func header(token: Data, kind: UInt8, pid: UInt32, path: String,
                       src: NWEndpoint?, dst: NWEndpoint?) -> Data {
        let pathBytes = Data(path.utf8.prefix(4096))
        var out = Data("PFNE".utf8)
        out.append(1)
        out.append(token)
        out.append(kind)
        out.append(u32(pid))
        out.append(u16(UInt16(pathBytes.count)))
        out.append(pathBytes)
        out.append(endpoint(src))
        out.append(endpoint(dst))
        return out
    }

    static func frame(_ ep: NWEndpoint, _ payload: Data) -> Data {
        let body = payload.prefix(Int(UInt16.max))
        return endpoint(ep) + u16(UInt16(body.count)) + body
    }

    /// Take one complete reply frame off the front of `buffer`, if present.
    /// Returns nil when more bytes are needed; throws on garbage.
    static func takeFrame(_ buffer: inout Data) throws -> (NWHostEndpoint, Data)? {
        let bytes = [UInt8](buffer)
        guard let family = bytes.first else { return nil }
        let ipLen: Int
        switch family {
        case 4: ipLen = 4
        case 6: ipLen = 16
        default: throw WireError.badFrame
        }
        let need = 1 + ipLen + 2 + 2
        guard bytes.count >= need else { return nil }
        let ipBytes = Data(bytes[1..<(1 + ipLen)])
        let port = UInt16(bytes[1 + ipLen]) << 8 | UInt16(bytes[2 + ipLen])
        let len = Int(UInt16(bytes[3 + ipLen]) << 8 | UInt16(bytes[4 + ipLen]))
        guard bytes.count >= need + len else { return nil }
        let payload = Data(bytes[need..<(need + len)])
        buffer = Data(bytes[(need + len)...])
        let host = family == 4 ? "\(IPv4Address(ipBytes)!)" : "\(IPv6Address(ipBytes)!)"
        return (NWHostEndpoint(hostname: host, port: String(port)), payload)
    }
}

enum WireError: Error { case badFrame }

/// Where the bridge is and who we must leave alone, from the start options.
struct BridgeConfig {
    let port: NWEndpoint.Port
    let token: Data
    let ownerPid: UInt32

    init?(options: [String: Any]?) {
        guard let options,
              let port = (options["port"] as? NSNumber)?.uint16Value,
              let hex = options["token"] as? String, hex.count == 64,
              let pid = (options["pid"] as? NSNumber)?.uint32Value,
              let nwPort = NWEndpoint.Port(rawValue: port)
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
