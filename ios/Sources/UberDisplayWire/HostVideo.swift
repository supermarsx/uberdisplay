extension HostWire.Packet {
    public struct VideoConfig: Equatable {
        public let width: Int
        public let height: Int
        public let encoderID: Int32
        /// 1 = H.264, 2 = HEVC.
        public let codec: UInt8
    }

    public struct VideoFrame: Equatable {
        public let presentationTicks100ns: UInt64?
        public let annexB: [UInt8]
    }

    public func videoConfig() throws -> VideoConfig {
        guard kind == 1, payload.count == 20 || payload.count == 24 else {
            throw HostWire.Failure.packet
        }
        let width = Int(word(at: 0))
        let height = Int(word(at: 4))
        guard (1...8192).contains(width), (1...8192).contains(height),
              width * height <= 8192 * 4320 else { throw HostWire.Failure.packet }
        let codec = payload.count == 24 ? payload[20] : 1
        guard codec == 1 || codec == 2 else { throw HostWire.Failure.packet }
        return VideoConfig(width: width, height: height, encoderID: Int32(bitPattern: word(at: 16)), codec: codec)
    }

    public func videoFrame() throws -> VideoFrame {
        guard kind == 3, let flags = payload.first else { throw HostWire.Failure.packet }
        let hasTimestamp = flags & 0x80 != 0
        let headerSize = hasTimestamp ? 9 : 1
        guard payload.count > headerSize else { throw HostWire.Failure.packet }
        let ticks = hasTimestamp
            ? UInt64(word(at: 1)) | (UInt64(word(at: 5)) << 32)
            : nil
        return VideoFrame(presentationTicks100ns: ticks, annexB: Array(payload.dropFirst(headerSize)))
    }

    private func word(at i: Int) -> UInt32 {
        UInt32(payload[i]) | (UInt32(payload[i + 1]) << 8)
            | (UInt32(payload[i + 2]) << 16) | (UInt32(payload[i + 3]) << 24)
    }
}
