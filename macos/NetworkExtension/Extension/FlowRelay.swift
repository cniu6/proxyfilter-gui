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

protocol ManagedRelay: AnyObject {
    func cancel()
}

final class TCPRelay: ManagedRelay {
    private let flow: NEAppProxyTCPFlow
    private let conn: NWConnection
    private let relayQueue = DispatchQueue(label: "proxyfilter.ne.flow", target: queue)
    private let header: Data?
    private let onBridgeConnectFailure: (() -> Void)?
    private var closed = false
    private var ready = false
    private var appEOF = false
    private var bridgeEOF = false
    private var waitTimer: DispatchWorkItem?
    private var onClose: (() -> Void)?
    private let lock = NSLock()

    init(
        flow: NEAppProxyTCPFlow,
        bridge: BridgeConfig,
        app: AppIdentity,
        onBridgeConnectFailure: (() -> Void)? = nil
    ) {
        self.flow = flow
        self.onBridgeConnectFailure = onBridgeConnectFailure
        conn = bridge.connect()
        // A TCP flow reports no local endpoint before it is opened.
        header = Wire.header(token: bridge.token, kind: Wire.kindTCP, pid: app.pid, path: app.path,
                             src: nil, dst: flow.remoteEndpoint as? NWHostEndpoint)
    }

    deinit {
        lock.lock()
        let alreadyClosed = closed
        closed = true
        let timer = waitTimer
        waitTimer = nil
        onClose = nil
        lock.unlock()
        if !alreadyClosed {
            timer?.cancel()
            conn.stateUpdateHandler = nil
            conn.cancel()
        }
    }

    func start(onClose: (() -> Void)? = nil) {
        lock.lock()
        self.onClose = onClose
        lock.unlock()
        guard let header else { return close(WireError.badFrame) }
        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                guard self.markReady() else { return }
                let flow = self.flow
                flow.open(withLocalEndpoint: nil) { [weak self, flow] error in
                    guard let self else {
                        flow.closeReadWithError(error)
                        flow.closeWriteWithError(error)
                        return
                    }
                    self.lock.lock()
                    let isClosed = self.closed
                    self.lock.unlock()
                    if isClosed {
                        flow.closeReadWithError(error)
                        flow.closeWriteWithError(error)
                        return
                    }
                    if error != nil { return self.close(error) }
                    self.conn.send(content: header, completion: .contentProcessed { [weak self] e in
                        guard let self else { return }
                        if e != nil { return self.close(e) }
                        self.lock.lock()
                        let closedNow = self.closed
                        self.lock.unlock()
                        guard !closedNow else { return }
                        self.appToBridge()
                        self.bridgeToApp()
                    })
                }
            case .waiting(let error):
                self.handleWaiting(error)
            case .failed(let error):
                self.notifyConnectFailureIfNotReady()
                self.close(error)
            case .cancelled:
                self.close(nil)
            default:
                break
            }
        }
        conn.start(queue: relayQueue)
    }

    func cancel() {
        close(nil)
    }

    private func notifyConnectFailureIfNotReady() {
        lock.lock()
        let shouldNotify = !closed && !ready
        lock.unlock()
        if shouldNotify {
            onBridgeConnectFailure?()
        }
    }

    private func markReady() -> Bool {
        lock.lock()
        if closed || ready {
            lock.unlock()
            return false
        }
        ready = true
        let timer = waitTimer
        waitTimer = nil
        lock.unlock()
        timer?.cancel()
        return true
    }

    private func handleWaiting(_ error: NWError) {
        if case .posix(.ECONNREFUSED) = error {
            notifyConnectFailureIfNotReady()
            close(error)
            return
        }
        lock.lock()
        if closed || ready || waitTimer != nil {
            lock.unlock()
            return
        }
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let shouldClose = !self.closed && !self.ready
            self.waitTimer = nil
            self.lock.unlock()
            if shouldClose {
                self.onBridgeConnectFailure?()
                self.close(error)
            }
        }
        waitTimer = work
        lock.unlock()
        relayQueue.asyncAfter(deadline: .now() + 3, execute: work)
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
                // Treat an empty, incomplete read with no error as EOF rather
                // than spinning forever during teardown.
                close(nil)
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
        let timer = waitTimer
        waitTimer = nil
        let cleanup = onClose
        onClose = nil
        lock.unlock()
        guard !alreadyClosed else { return }
        timer?.cancel()
        conn.stateUpdateHandler = nil
        if error != nil { os_log("TCP flow closed with an error", log: log, type: .debug) }
        flow.closeReadWithError(error)
        flow.closeWriteWithError(error)
        conn.cancel()
        cleanup?()
    }
}

final class UDPRelay: ManagedRelay {
    private let flow: NEAppProxyUDPFlow
    private let conn: NWConnection
    private let relayQueue = DispatchQueue(label: "proxyfilter.ne.flow", target: queue)
    private let header: Data?
    private let onBridgeConnectFailure: (() -> Void)?
    private var buffer = Data()
    private var closed = false
    private var ready = false
    private var waitTimer: DispatchWorkItem?
    private var onClose: (() -> Void)?
    private let lock = NSLock()

    init(
        flow: NEAppProxyUDPFlow,
        bridge: BridgeConfig,
        app: AppIdentity,
        onBridgeConnectFailure: (() -> Void)? = nil
    ) {
        self.flow = flow
        self.onBridgeConnectFailure = onBridgeConnectFailure
        conn = bridge.connect()
        header = Wire.header(token: bridge.token, kind: Wire.kindUDP, pid: app.pid, path: app.path,
                             src: flow.localEndpoint as? NWHostEndpoint, dst: nil)
    }

    deinit {
        lock.lock()
        let alreadyClosed = closed
        closed = true
        let timer = waitTimer
        waitTimer = nil
        onClose = nil
        lock.unlock()
        if !alreadyClosed {
            timer?.cancel()
            conn.stateUpdateHandler = nil
            conn.cancel()
        }
    }

    func start(onClose: (() -> Void)? = nil) {
        lock.lock()
        self.onClose = onClose
        lock.unlock()
        guard let header else { return close(WireError.badFrame) }
        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                guard self.markReady() else { return }
                let flow = self.flow
                flow.open(withLocalEndpoint: nil) { [weak self, flow] error in
                    guard let self else {
                        flow.closeReadWithError(error)
                        flow.closeWriteWithError(error)
                        return
                    }
                    self.lock.lock()
                    let isClosed = self.closed
                    self.lock.unlock()
                    if isClosed {
                        flow.closeReadWithError(error)
                        flow.closeWriteWithError(error)
                        return
                    }
                    if error != nil { return self.close(error) }
                    self.conn.send(content: header, completion: .contentProcessed { [weak self] e in
                        guard let self else { return }
                        if e != nil { return self.close(e) }
                        self.lock.lock()
                        let closedNow = self.closed
                        self.lock.unlock()
                        guard !closedNow else { return }
                        self.appToBridge()
                        self.bridgeToApp()
                    })
                }
            case .waiting(let error):
                self.handleWaiting(error)
            case .failed(let error):
                self.notifyConnectFailureIfNotReady()
                self.close(error)
            case .cancelled:
                self.close(nil)
            default:
                break
            }
        }
        conn.start(queue: relayQueue)
    }

    func cancel() {
        close(nil)
    }

    private func notifyConnectFailureIfNotReady() {
        lock.lock()
        let shouldNotify = !closed && !ready
        lock.unlock()
        if shouldNotify {
            onBridgeConnectFailure?()
        }
    }

    private func markReady() -> Bool {
        lock.lock()
        if closed || ready {
            lock.unlock()
            return false
        }
        ready = true
        let timer = waitTimer
        waitTimer = nil
        lock.unlock()
        timer?.cancel()
        return true
    }

    private func handleWaiting(_ error: NWError) {
        if case .posix(.ECONNREFUSED) = error {
            notifyConnectFailureIfNotReady()
            close(error)
            return
        }
        lock.lock()
        if closed || ready || waitTimer != nil {
            lock.unlock()
            return
        }
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let shouldClose = !self.closed && !self.ready
            self.waitTimer = nil
            self.lock.unlock()
            if shouldClose {
                self.onBridgeConnectFailure?()
                self.close(error)
            }
        }
        waitTimer = work
        lock.unlock()
        relayQueue.asyncAfter(deadline: .now() + 3, execute: work)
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
            let frames: ([NWHostEndpoint], [Data])
            do {
                frames = try Wire.takeFrames(&buffer)
            } catch {
                return close(error)
            }
            let (sources, payloads) = frames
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
        let timer = waitTimer
        waitTimer = nil
        let cleanup = onClose
        onClose = nil
        lock.unlock()
        guard !alreadyClosed else { return }
        timer?.cancel()
        conn.stateUpdateHandler = nil
        flow.closeReadWithError(error)
        flow.closeWriteWithError(error)
        conn.cancel()
        cleanup?()
    }
}
