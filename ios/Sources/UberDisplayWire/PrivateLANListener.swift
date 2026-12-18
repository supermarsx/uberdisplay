#if canImport(Network)
import Foundation
import Network

/// Prototype for the existing Windows-to-viewer TCP direction. The caller
/// must stop this listener when the user ends a session or leaves foreground.
/// IP restriction narrows admission; it is not cryptographic authentication.
/// Do not use the unpaired legacy protocol on an untrusted network.
public final class PrivateLANListener {
    public enum Failure: Error { case unapprovedNetwork, invalidEndpoint }

    private let queue = DispatchQueue(label: "org.uberdisplay.viewer.lan")
    private let listener: NWListener
    private let expectedHost: IPv4Address
    private let deliver: (ViewerWire.Event) -> Bool
    private var active: NWConnection?
    private var reading = false
    private var started = false
    private var stopped = false

    /// The caller must pass the selected local IPv4, a single expected host,
    /// and explicit, informed LAN approval for the current foreground session.
    public init(local: String, host: String, port: UInt16,
                userConfirmedTrustedLAN: Bool, allowLoopbackFixture: Bool = false,
                deliver: @escaping (ViewerWire.Event) -> Bool) throws {
        guard userConfirmedTrustedLAN else { throw Failure.unapprovedNetwork }
        guard let localAddress = IPv4Address(local), let hostAddress = IPv4Address(host),
              port != 0, let endpointPort = NWEndpoint.Port(rawValue: port) else {
            throw Failure.invalidEndpoint
        }
        let addresses = [localAddress, hostAddress]
        let privateLAN = addresses.allSatisfy(Self.isPrivateLAN)
        let fixture = allowLoopbackFixture && addresses.allSatisfy { $0.rawValue.first == 127 }
        guard privateLAN || fixture else { throw Failure.invalidEndpoint }

        let tcp = NWParameters.tcp
        tcp.requiredLocalEndpoint = .hostPort(host: .ipv4(localAddress), port: endpointPort)
        self.listener = try NWListener(using: tcp, on: endpointPort)
        self.expectedHost = hostAddress
        self.deliver = deliver
        listener.newConnectionHandler = { [weak self] connection in
            guard let self else { connection.cancel(); return }
            self.admit(connection)
        }
    }

    /// The object is single-use; start/stop transitions are serialized.
    public func start() {
        queue.async { [weak self] in
            guard let self, !self.started, !self.stopped else { return }
            self.started = true
            self.listener.start(queue: self.queue)
        }
    }

    public func stop() {
        queue.async { [weak self] in
            guard let self else { return }
            self.stopped = true
            self.active?.cancel()
            self.active = nil
            self.reading = false
            self.listener.cancel()
        }
    }

    deinit {
        active?.cancel()
        listener.cancel()
    }

    private func admit(_ connection: NWConnection) {
        guard !stopped, active == nil,
              case let .hostPort(.ipv4(peer), _) = connection.endpoint,
              peer == expectedHost else {
            connection.cancel()
            return
        }
        active = connection
        let wire = ViewerWire()
        connection.stateUpdateHandler = { [weak self, weak connection] state in
            guard let self, let connection, self.active === connection else { return }
            switch state {
            case .ready:
                if !self.reading {
                    self.reading = true
                    self.receive(connection, wire: wire)
                }
            case .failed, .cancelled: self.close(connection)
            default: break
            }
        }
        connection.start(queue: queue)
    }

    private func receive(_ connection: NWConnection, wire: ViewerWire) {
        guard active === connection else { return }
        connection.receive(minimumIncompleteLength: 1, maximumLength: 64 * 1024) {
            [weak self, weak connection] data, _, done, error in
            guard let self, let connection, self.active === connection else { return }
            guard error == nil else { self.close(connection); return }
            do {
                var acks = Data()
                if let data, !data.isEmpty {
                    for event in try wire.receive(Array(data)) {
                        guard self.deliver(event) else { self.close(connection); return }
                        if case let .video(_, receipt) = event,
                           let ack = wire.admittedToDecoder(receipt) {
                            acks.append(contentsOf: ack)
                        }
                    }
                }
                if acks.isEmpty {
                    if done { self.close(connection) }
                    else { self.receive(connection, wire: wire) }
                } else {
                    connection.send(content: acks, completion: .contentProcessed {
                        [weak self, weak connection] sendError in
                        guard let self, let connection, self.active === connection else { return }
                        if done || sendError != nil { self.close(connection) }
                        else { self.receive(connection, wire: wire) }
                    })
                }
            } catch {
                self.close(connection)
            }
        }
    }

    private func close(_ connection: NWConnection) {
        guard active === connection else { return }
        active = nil
        reading = false
        connection.cancel()
    }

    private static func isPrivateLAN(_ address: IPv4Address) -> Bool {
        let bytes = Array(address.rawValue)
        guard bytes.count == 4 else { return false }
        return bytes[0] == 10 || (bytes[0] == 172 && (16...31).contains(bytes[1]))
            || (bytes[0] == 192 && bytes[1] == 168)
    }
}
#endif
