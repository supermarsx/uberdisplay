/// A per-connection decoder for UberDisplay's version 004 host stream.
/// Feed at most 64 KiB per receive call. Discard this instance on errors.
public struct HostWire {
    public enum Failure: Error, Equatable { case oversizedRead, handshake, chunk, packet }
    public struct Packet: Equatable {
        public let kind: UInt8
        public let payload: [UInt8]
    }

    private static let hello = Array("KELOCUBE_MIRR_004".utf8) + [0]
    private static let maxRead = 65_536
    private static let maxPacket = 8 * 1024 * 1024
    private var greeted = false
    private var network: [UInt8] = []
    private var stream: [UInt8] = []
    private var streamHead = 0

    public init() {}

    public mutating func receive(_ input: [UInt8]) throws -> [Packet] {
        guard input.count <= Self.maxRead else { throw Failure.oversizedRead }
        network.append(contentsOf: input)
        var head = 0
        if !greeted {
            let count = min(network.count, Self.hello.count)
            guard network.prefix(count).elementsEqual(Self.hello.prefix(count)) else {
                throw Failure.handshake
            }
            guard count == Self.hello.count else { return [] }
            greeted = true
            head = count
        }
        var packets: [Packet] = []
        while network.count - head >= 3 {
            let tag = network[head]
            let size = Int(network[head + 1]) | (Int(network[head + 2]) << 8)
            guard tag == 0, size > 0 else { throw Failure.chunk }
            guard network.count - head - 3 >= size else { break }
            let start = head + 3
            stream.append(contentsOf: network[start..<(start + size)])
            head = start + size
            while stream.count - streamHead >= 4 {
                let p = streamHead
                let length = Int(stream[p]) | (Int(stream[p + 1]) << 8)
                    | (Int(stream[p + 2]) << 16) | (Int(stream[p + 3]) << 24)
                guard length > 0, length <= Self.maxPacket else { throw Failure.packet }
                guard stream.count - p - 4 >= length else { break }
                let end = p + 4 + length
                packets.append(Packet(kind: stream[p + 4], payload: Array(stream[(p + 5)..<end])))
                streamHead = end
            }
            if streamHead == stream.count {
                stream.removeAll(keepingCapacity: true)
                streamHead = 0
            } else if streamHead >= 65_536 {
                stream.removeFirst(streamHead)
                streamHead = 0
            }
        }
        if head > 0 { network.removeFirst(head) }
        return packets
    }
}
