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
    private let header: Data?
    private var closed = false
    private var appEOF = false
    private var bridgeEOF = false
    private let lock = NSLock()

    init(flow: NEAppProxyTCPFlow, bridge: BridgeConfig, app: AppIdentity) {
        self.flow = flow
        conn = bridge.connect()
        // A TCP flow reports no local endpoint before it is opened.
        header = Wire.header(token: bridge.token, kind: Wire.kindTCP, pid: app.pid, path: app.path,
                             src: nil, dst: flow.remoteEndpoint as? NWHostEndpoint)
    }

    func start() {
        guard let header else { return close(WireError.badFrame) }
        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                self.flow.open(withLocalEndpoint: nil) { [weak self] error in
                    guard let self else { return }
                    if error != nil { return self.close(error) }
                    self.conn.send(content: header, completion: .contentProcessed { [weak self] e in
                        guard let self else { return }
                        if e != nil { return self.close(e) }
                        self.appToBridge()
                        self.bridgeToApp()
                    })
                }
            case .waiting(let error), .failed(let error):
                self.close(error)
            case .cancelled:
                self.close(nil)
            default:
                break
            }
        }
        conn.start(queue: queue)
    }

    private func appToBridge() {
        flow.readData { [self] data, error in
            if let error { return close(error) }
            guard let data, !data.isEmpty else {
                // The app finished sending: half-close toward the bridge without aborting downloads.
                flow.closeReadWithError(nil)
                conn.send(content: nil, contentContext: .finalMessage, isComplete: true,
                          completion: .contentProcessed { [self] e in
                              if let e { return close(e) }
                              finishHalf(fromApp: true)
                          })
                return
            }
            conn.send(content: data, completion: .contentProcessed { [self] e in
                e == nil ? appToBridge() : close(e)
            })
        }
    }

    private func bridgeToApp() {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [self] data, _, done, error in
            if let error { return close(error) }
            if let data, !data.isEmpty {
                flow.write(data) { [self] e in
                    if e != nil { return close(e) }
                    if done {
                        flow.closeWriteWithError(nil)
                        finishHalf(fromApp: false)
                    } else {
                        bridgeToApp()
                    }
                }
            } else if done {
                flow.closeWriteWithError(nil)
                finishHalf(fromApp: false)
            } else {
                bridgeToApp()
            }
        }
    }

    private func finishHalf(fromApp: Bool) {
        lock.lock()
        if fromApp { appEOF = true } else { bridgeEOF = true }
        let bothDone = appEOF && bridgeEOF
        lock.unlock()
        if bothDone {
            close(nil)
        }
    }

    private func close(_ error: Error?) {
        lock.lock()
        let alreadyClosed = closed
        closed = true
        lock.unlock()
        guard !alreadyClosed else { return }
        conn.stateUpdateHandler = nil
        if error != nil { os_log("TCP flow closed with an error", log: log, type: .debug) }
        flow.closeReadWithError(error)
        flow.closeWriteWithError(error)
        conn.cancel()
    }
}

final class UDPRelay {
    private let flow: NEAppProxyUDPFlow
    private let conn: NWConnection
    private let header: Data?
    private var buffer = Data()
    private var closed = false
    private let lock = NSLock()

    init(flow: NEAppProxyUDPFlow, bridge: BridgeConfig, app: AppIdentity) {
        self.flow = flow
        conn = bridge.connect()
        header = Wire.header(token: bridge.token, kind: Wire.kindUDP, pid: app.pid, path: app.path,
                             src: flow.localEndpoint as? NWHostEndpoint, dst: nil)
    }

    func start() {
        guard let header else { return close(WireError.badFrame) }
        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                self.flow.open(withLocalEndpoint: nil) { [weak self] error in
                    guard let self else { return }
                    if error != nil { return self.close(error) }
                    self.conn.send(content: header, completion: .contentProcessed { [weak self] e in
                        guard let self else { return }
                        if e != nil { return self.close(e) }
                        self.appToBridge()
                        self.bridgeToApp()
                    })
                }
            case .waiting(let error), .failed(let error):
                self.close(error)
            case .cancelled:
                self.close(nil)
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
            guard datagrams.count == endpoints.count else { return close(WireError.badFrame) }
            var batches: [Data] = []
            var current = Data()
            for (payload, endpoint) in zip(datagrams, endpoints) {
                // Skip multicast, broadcast, or scoped link-local datagrams on shared
                // unconnected UDP sockets instead of killing active unicast sessions.
                guard let hostEndpoint = endpoint as? NWHostEndpoint,
                      let frame = Wire.frame(hostEndpoint, payload)
                else { continue }
                if !current.isEmpty && current.count + frame.count > 1_048_576 {
                    batches.append(current)
                    current = Data()
                }
                current.append(frame)
            }
            if !current.isEmpty {
                batches.append(current)
            }
            guard !batches.isEmpty else {
                appToBridge()
                return
            }
            sendBatches(batches, index: 0)
        }
    }

    private func sendBatches(_ batches: [Data], index: Int) {
        guard index < batches.count else {
            appToBridge()
            return
        }
        conn.send(content: batches[index], completion: .contentProcessed { [self] e in
            e == nil ? sendBatches(batches, index: index + 1) : close(e)
        })
    }

    private func bridgeToApp() {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [self] data, _, done, error in
            guard let data, !data.isEmpty, error == nil else { return close(error) }
            buffer.append(data)
            var payloads: [Data] = []
            var sources: [NWHostEndpoint] = []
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
        let alreadyClosed = closed
        closed = true
        lock.unlock()
        guard !alreadyClosed else { return }
        conn.stateUpdateHandler = nil
        flow.closeReadWithError(error)
        flow.closeWriteWithError(error)
        conn.cancel()
    }
}
