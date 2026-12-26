// Standalone wire checks. Do not register or activate an extension.
import Foundation
import NetworkExtension

// An optimised build drops precondition's message, so say which line failed.
func precondition(_ ok: @autoclosure () -> Bool, line: UInt = #line) {
    if !ok() {
        FileHandle.standardError.write(Data("FAIL Tests/main.swift:\(line)\n".utf8))
        exit(1)
    }
}

let peer = NWHostEndpoint(hostname: "127.0.0.1", port: "443")
let body = Data([0x61, 0x62])
let expected = Data([4, 127, 0, 0, 1, 1, 187, 0, 2, 0x61, 0x62])
precondition(Wire.frame(peer, body) == expected)
precondition(Wire.frame(peer, Data(count: 65536)) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "::1", port: "0"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "0.0.0.0", port: "53"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "224.0.0.251", port: "5353"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "255.255.255.255", port: "67"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "::", port: "53"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "ff02::fb", port: "5353"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "fe80::1%en0", port: "5353"), body) == nil)
precondition(Wire.frame(NWHostEndpoint(hostname: "2001:db8::1%en0", port: "443"), body)
             == Wire.frame(NWHostEndpoint(hostname: "2001:db8::1", port: "443"), body))
// NWHostEndpoint may drop an empty zone before Wire sees it. The frame must then
// be the plain address's, never some other destination.
let emptyZone = Wire.frame(NWHostEndpoint(hostname: "2001:db8::1%", port: "443"), body)
precondition(emptyZone == nil
             || emptyZone == Wire.frame(NWHostEndpoint(hostname: "2001:db8::1", port: "443"), body))
precondition(Wire.frame(NWHostEndpoint(hostname: String(repeating: "x", count: 256), port: "1"), body) == nil)
let token = Data(repeating: 7, count: 32)
let scopedSrc = NWHostEndpoint(hostname: "fe80::1%en0", port: "50123")
precondition(Wire.header(token: token, kind: Wire.kindUDP, pid: 42, path: "app", src: scopedSrc, dst: nil) != nil)
precondition(Wire.header(token: token, kind: Wire.kindTCP, pid: 42, path: "app", src: nil,
                         dst: NWHostEndpoint(hostname: "2001:db8::1%en0", port: "443")) != nil)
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
let hostPeer = NWHostEndpoint(hostname: "dns.example", port: "53")
let hostFrame = Wire.frame(hostPeer, body)!
var hostStream = Data(hostFrame.prefix(1))
// precondition takes a non-throwing autoclosure, so parse before checking.
let noLength = try Wire.takeFrame(&hostStream)
precondition(noLength == nil)
hostStream.append(contentsOf: hostFrame[1..<4])
let partialHost = try Wire.takeFrame(&hostStream)
precondition(partialHost == nil)
hostStream.append(contentsOf: hostFrame[4...])
let hostReply = try Wire.takeFrame(&hostStream)
precondition(hostReply?.0.hostname == "dns.example" && hostReply?.0.port == "53" && hostReply?.1 == body)
precondition(hostStream.isEmpty)
var badEmptyHost = Data([3, 0, 0, 53, 0, 1, 0x41])
do {
    _ = try Wire.takeFrame(&badEmptyHost)
    preconditionFailure("empty host frame must throw")
} catch WireError.badFrame {}
let key = String(repeating: "00", count: 32)
for invalid in [0, -1, 65536, 65537] {
    precondition(BridgeConfig(options: ["token": key, "port": invalid, "pid": 42]) == nil)
}
precondition(BridgeConfig(options: ["token": key, "port": 1234, "pid": 42]) != nil)
precondition(BridgeConfig(options: ["token": key, "port": 1234, "pid": 0]) == nil)
// The owner check: this process is alive, a pid with no process is not.
let me = OwnerProcess.current(getpid())
precondition(me != nil && me!.alive)
precondition(OwnerProcess.current(0) == nil)
precondition(OwnerProcess(pid: getpid(), seconds: 1, micros: 0).alive == false)
print("PASS Network Extension wire format")
