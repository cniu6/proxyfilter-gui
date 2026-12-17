// Standalone wire checks. Do not register or activate an extension.
import Foundation
import NetworkExtension

let peer = NWHostEndpoint(hostname: "127.0.0.1", port: "443")
let body = Data([0x61, 0x62])
let expected = Data([4, 127, 0, 0, 1, 1, 187, 0, 2, 0x61, 0x62])
precondition(Wire.frame(peer, body) == expected)
precondition(Wire.frame(peer, Data(count: 65536)) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "::1", port: "0"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: String(repeating: "x", count: 256), port: "1"), body) == nil)
let token = Data(repeating: 7, count: 32)
let header = Wire.header(token: token, kind: Wire.kindTCP, pid: 42, path: "app", src: nil, dst: peer)
var prefix = Data("PFNE".utf8)
prefix.append(1)
prefix.append(token)
prefix.append(contentsOf: [1, 0, 0, 0, 42, 0, 3, 97, 112, 112, 0, 4, 127, 0, 0, 1, 1, 187])
precondition(header == prefix)
precondition(Wire.header(token: token, kind: Wire.kindTCP, pid: 42, path: "", src: nil, dst: nil) == nil)
precondition(Wire.header(token: token, kind: Wire.kindTCP, pid: 42,
                         path: String(repeating: "测", count: 1366), src: nil, dst: peer) == nil)
var stream = Data(expected.dropLast())
let incomplete = try Wire.takeFrame(&stream)
precondition(incomplete == nil)
stream.append(0x62)
stream.append(expected)
for _ in 0..<2 {
    let reply = try Wire.takeFrame(&stream)
    precondition(reply?.0.port == "443" && reply?.1 == body)
}
precondition(stream.isEmpty)
let key = String(repeating: "00", count: 32)
for invalid in [0, -1, 65536, 65537] {
    precondition(BridgeConfig(options: ["token": key, "port": invalid, "pid": 42]) == nil)
}
precondition(BridgeConfig(options: ["token": key, "port": 1234, "pid": 42]) != nil)
precondition(BridgeConfig(options: ["token": key, "port": 1234, "pid": 0]) == nil)
print("PASS Network Extension wire format")
