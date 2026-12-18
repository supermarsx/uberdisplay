/// H.264 playback state for exactly one host connection. The caller must
/// serialize calls and create a fresh session on reconnect.
public struct H264Session {
    public enum Failure: Error, Equatable { case unsupportedCodec, unconfigured, timestamp }

    public struct Format: Equatable {
        public let width: Int
        public let height: Int
        public let sequenceParameterSets: [[UInt8]]
        public let pictureParameterSets: [[UInt8]]
    }

    public struct Sample: Equatable {
        public let format: Format
        public let encoderID: Int32
        public let presentationTicks100ns: Int64?
        public let sync: Bool
        public let avcc: [UInt8]
    }

    private var config: HostWire.Packet.VideoConfig?
    private var sps: [[UInt8]] = [], pps: [[UInt8]] = []
    private var started = false

    public init() {}

    public mutating func configure(_ next: HostWire.Packet.VideoConfig) throws {
        self = Self()
        guard next.codec == 1 else { throw Failure.unsupportedCodec }
        config = next
    }

    /// Returns nil for headers-only or for pictures before a usable IDR.
    /// A configuration change always invalidates the previously decoded state.
    public mutating func consume(_ frame: HostWire.Packet.VideoFrame) throws -> Sample? {
        guard let config else { throw Failure.unconfigured }
        let ticks: Int64?
        if let raw = frame.presentationTicks100ns {
            guard let checked = Int64(exactly: raw) else { throw Failure.timestamp }
            ticks = checked
        } else {
            ticks = nil
        }
        let unit = try AVC.convert(frame.annexB)
        let nextSPS = unit.sequenceParameterSets
        let nextPPS = unit.pictureParameterSets
        if (!sps.isEmpty && !nextSPS.isEmpty && sps != nextSPS)
            || (!pps.isEmpty && !nextPPS.isEmpty && pps != nextPPS) {
            // Do not mix parameter sets cached for different stream layouts.
            sps = []
            pps = []
            started = false
        }
        if !nextSPS.isEmpty { sps = nextSPS }
        if !nextPPS.isEmpty { pps = nextPPS }
        guard unit.containsPicture, !sps.isEmpty, !pps.isEmpty,
              started || unit.containsIDR else { return nil }
        started = true
        let format = Format(width: config.width, height: config.height,
                            sequenceParameterSets: sps, pictureParameterSets: pps)
        return Sample(format: format, encoderID: config.encoderID,
                      presentationTicks100ns: ticks, sync: unit.containsIDR, avcc: unit.sample)
    }
}
