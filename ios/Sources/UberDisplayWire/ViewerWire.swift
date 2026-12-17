import Foundation

/// Portable per-connection controller. It does not open a socket or accept
/// a peer. Callers must serialize receive and decoder completion on one queue.
public final class ViewerWire {
    public struct Receipt: Equatable {
        fileprivate let owner: UUID
        fileprivate let generation: UInt64
        fileprivate let frameNumber: UInt64
        fileprivate let encoderID: Int32
    }

    public enum Event: Equatable {
        case configured(HostWire.Packet.VideoConfig)
        case video(H264Session.Sample, Receipt)
    }

    private let owner = UUID()
    private var wire = HostWire()
    private var video = H264Session()
    private var generation: UInt64 = 0
    private var emitted: UInt64 = 0
    private var acknowledged: UInt64 = 0
    private var failed = false

    public init() {}

    public func receive(_ chunk: [UInt8]) throws -> [Event] {
        guard !failed else { throw HostWire.Failure.packet }
        do {
            var events: [Event] = []
            for packet in try wire.receive(chunk) {
                switch packet.kind {
                case 1:
                    let config = try packet.videoConfig()
                    try video.configure(config)
                    guard generation < UInt64.max else { throw HostWire.Failure.packet }
                    generation += 1
                    emitted = 0
                    acknowledged = 0
                    events.append(.configured(config))
                case 3:
                    guard let sample = try video.consume(packet.videoFrame()) else { continue }
                    guard emitted < UInt64.max else { throw HostWire.Failure.packet }
                    emitted += 1
                    events.append(.video(sample, Receipt(owner: owner, generation: generation,
                                                         frameNumber: emitted, encoderID: sample.encoderID)))
                default:
                    // Other host messages are not part of this video prototype.
                    continue
                }
            }
            return events
        } catch {
            failed = true
            throw error
        }
    }

    /// Build a session-local FrameDone after the chosen decoder queue accepts
    /// a sample. This is a receipt, not a physical display acknowledgment.
    public func admittedToDecoder(_ receipt: Receipt) -> [UInt8]? {
        guard !failed, receipt.owner == owner, receipt.generation == generation,
              receipt.frameNumber > acknowledged, receipt.frameNumber <= emitted else { return nil }
        acknowledged = receipt.frameNumber
        let bits = UInt32(bitPattern: receipt.encoderID)
        // stream 0, u16 chunk size 9, u32 body size 5, kind 4, signed ID LE.
        return [0, 9, 0, 5, 0, 0, 0, 4]
            + [0, 8, 16, 24].map { UInt8(truncatingIfNeeded: bits >> $0) }
    }
}
