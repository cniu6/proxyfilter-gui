// Pipes one app flow to ProxyFilter's bridge and back. The bridge decides
// (direct, proxy or block); a block shows up here as the bridge closing.

import Foundation
import Network
import NetworkExtension
import os.log

private let log = OSLog(subsystem: "proxyfilter.ne", category: "flow")
private let queue = DispatchQueue(label: "proxyfilter.ne.flows", attributes: .concurrent)

/// Identity of the app behind a flow, as the system reports it.
struct AppIdentity {
    let pid: UInt32
    let path: String
}

final class TCPRelay {
    private let flow: NEAppProxyTCPFlow
    private let conn: NWConnection
    private let header: Data
    private var closed = false
    private let lock = NSLock()

    init(flow: NEAppProxyTCPFlow, bridge: BridgeConfig, app: AppIdentity) {
        self.flow = flow
        conn = bridge.connect()
        // A TCP flow reports no local endpoint before it is opened.
        header = Wire.header(token: bridge.token, kind: Wire.kindTCP, pid: app.pid, path: app.path,
                             src: nil, dst: flow.remoteEndpoint)
    }

    func start() {
        conn.stateUpdateHandler = { [self] state in
            switch state {
            case .ready:
                flow.open(withLocalEndpoint: nil) { [self] error in
                    if error != nil { return close(error) }
                    conn.send(content: header, completion: .contentProcessed { [self] e in
                        if e != nil { return close(e) }
                        appToBridge()
                        bridgeToApp()
                    })
                }
            case .failed(let error):
                close(error)
            case .cancelled:
                close(nil)
            default:
                break
            }
        }
        conn.start(queue: queue)
    }

    private func appToBridge() {
        flow.readData { [self] data, error in
            guard error == nil, let data, !data.isEmpty else {
                // The app finished sending: half-close toward the bridge.
                conn.send(content: nil, contentContext: .finalMessage, isComplete: true,
                          completion: .contentProcessed { _ in })
                return
            }
            conn.send(content: data, completion: .contentProcessed { [self] e in
                e == nil ? appToBridge() : close(e)
            })
        }
    }

    private func bridgeToApp() {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [self] data, _, done, error in
            if let data, !data.isEmpty {
                flow.write(data) { [self] e in
                    if e != nil { return close(e) }
                    done ? close(nil) : bridgeToApp()
                }
            } else {
                close(error)
            }
        }
    }

    private func close(_ error: Error?) {
        lock.lock()
        defer { lock.unlock() }
        guard !closed else { return }
        closed = true
        if let error { os_log("tcp flow closed: %{public}@", log: log, type: .debug, "\(error)") }
        flow.closeReadWithError(error)
        flow.closeWriteWithError(error)
        conn.cancel()
    }
}

final class UDPRelay {
    private let flow: NEAppProxyUDPFlow
    private let conn: NWConnection
    private let header: Data
    private var buffer = Data()
    private var closed = false
    private let lock = NSLock()

    init(flow: NEAppProxyUDPFlow, bridge: BridgeConfig, app: AppIdentity) {
        self.flow = flow
        conn = bridge.connect()
        header = Wire.header(token: bridge.token, kind: Wire.kindUDP, pid: app.pid, path: app.path,
                             src: flow.localEndpoint, dst: nil)
    }

    func start() {
        conn.stateUpdateHandler = { [self] state in
            switch state {
            case .ready:
                flow.open(withLocalEndpoint: nil) { [self] error in
                    if error != nil { return close(error) }
                    conn.send(content: header, completion: .contentProcessed { [self] e in
                        if e != nil { return close(e) }
                        appToBridge()
                        bridgeToApp()
                    })
                }
            case .failed(let error):
                close(error)
            case .cancelled:
                close(nil)
            default:
                break
            }
        }
        conn.start(queue: queue)
    }

    private func appToBridge() {
        flow.readDatagrams { [self] datagrams, endpoints, error in
            guard error == nil, let datagrams, let endpoints, !datagrams.isEmpty else {
                return close(error)
            }
            var batch = Data()
            for (payload, endpoint) in zip(datagrams, endpoints) {
                batch.append(Wire.frame(endpoint, payload))
            }
            conn.send(content: batch, completion: .contentProcessed { [self] e in
                e == nil ? appToBridge() : close(e)
            })
        }
    }

    private func bridgeToApp() {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [self] data, _, done, error in
            guard let data, !data.isEmpty, error == nil else { return close(error) }
            buffer.append(data)
            var payloads: [Data] = []
            var sources: [NWEndpoint] = []
            do {
                while let (source, payload) = try Wire.takeFrame(&buffer) {
                    payloads.append(payload)
                    sources.append(source)
                }
            } catch {
                return close(error)
            }
            let next = { [self] in done ? close(nil) : bridgeToApp() }
            guard !payloads.isEmpty else { return next() }
            flow.writeDatagrams(payloads, sentBy: sources) { [self] e in
                e == nil ? next() : close(e)
            }
        }
    }

    private func close(_ error: Error?) {
        lock.lock()
        defer { lock.unlock() }
        guard !closed else { return }
        closed = true
        flow.closeReadWithError(error)
        flow.closeWriteWithError(error)
        conn.cancel()
    }
}
