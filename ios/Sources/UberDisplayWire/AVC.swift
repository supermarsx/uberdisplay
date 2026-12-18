/// Converts one complete H.264 Annex B access unit into four-byte
/// big-endian length-prefixed NALs. Format configuration is per session.
public enum AVC {
    public enum Failure: Error, Equatable { case invalidAccessUnit }

    public struct AccessUnit: Equatable {
        public let sample: [UInt8]
        public let sequenceParameterSets: [[UInt8]]
        public let pictureParameterSets: [[UInt8]]
        public let containsIDR: Bool
        public let containsPicture: Bool
    }

    public static func convert(_ bytes: [UInt8]) throws -> AccessUnit {
        guard bytes.count <= 8 * 1024 * 1024 else { throw Failure.invalidAccessUnit }
        var sample: [UInt8] = []
        sample.reserveCapacity(bytes.count)
        var sps: [[UInt8]] = [], pps: [[UInt8]] = []
        var idr = false
        var picture = false
        var count = 0

        func append(_ range: Range<Int>) throws {
            guard !range.isEmpty, count < 1024 else { throw Failure.invalidAccessUnit }
            let header = bytes[range.lowerBound]
            let type = header & 0x1f
            guard header & 0x80 == 0, (1...23).contains(type) else {
                throw Failure.invalidAccessUnit
            }
            count += 1
            idr = idr || type == 5
            picture = picture || (1...5).contains(type)
            if type == 7 || type == 8 {
                guard range.count <= 65535, sps.count + pps.count < 64 else {
                    throw Failure.invalidAccessUnit
                }
                if type == 7 { sps.append(Array(bytes[range])) }
                if type == 8 { pps.append(Array(bytes[range])) }
            }
            for shift in [24, 16, 8, 0] {
                sample.append(UInt8(truncatingIfNeeded: range.count >> shift))
            }
            sample.append(contentsOf: bytes[range])
        }

        var start: Int?
        var zeroRun = 0
        for (index, byte) in bytes.enumerated() {
            if byte == 0 {
                zeroRun += 1
                continue
            }
            if byte == 1, zeroRun >= 2 {
                let end = index - zeroRun
                if let previous = start {
                    try append(previous..<end)
                } else if end != 0 {
                    throw Failure.invalidAccessUnit
                }
                start = index + 1
            } else if start == nil {
                throw Failure.invalidAccessUnit
            }
            zeroRun = 0
        }
        guard let start else { throw Failure.invalidAccessUnit }
        try append(start..<(bytes.count - zeroRun))
        return AccessUnit(sample: sample, sequenceParameterSets: sps,
                          pictureParameterSets: pps, containsIDR: idr, containsPicture: picture)
    }
}
