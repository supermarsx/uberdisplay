import XCTest
@testable import UberDisplayWire

final class H264SessionTests: XCTestCase {
    private func frame(_ nals: [[UInt8]], _ ticks: UInt64? = nil) -> HostWire.Packet.VideoFrame {
        let start: [UInt8] = [0, 0, 1]
        return .init(presentationTicks100ns: ticks, annexB: nals.flatMap { start + $0 })
    }

    func testWaitsForIDRAndInvalidatesOnReconfigure() throws {
        var session = H264Session()
        let delta = frame([[0x61, 0xab]])
        let config = HostWire.Packet.VideoConfig(width: 320, height: 240, encoderID: -3, codec: 1)
        XCTAssertThrowsError(try session.consume(delta))
        try session.configure(config)
        XCTAssertNil(try session.consume(frame([[0x67, 1], [0x68, 2]])))
        XCTAssertNil(try session.consume(delta))
        let first = try XCTUnwrap(session.consume(frame([[0x65, 3]], 100_000)))
        XCTAssertEqual(first.encoderID, -3)
        XCTAssertEqual(first.presentationTicks100ns, 100_000)
        XCTAssertTrue(first.sync)
        XCTAssertEqual(try session.consume(delta)?.sync, false)
        try session.configure(config)
        XCTAssertNil(try session.consume(delta))
    }

    func testChangedParameterSetRequiresFreshIDRAndMatchingHeaders() throws {
        var session = H264Session()
        try session.configure(.init(width: 320, height: 240, encoderID: 1, codec: 1))
        XCTAssertNotNil(try session.consume(frame([[0x67, 1], [0x68, 2], [0x65, 3]])))
        XCTAssertNil(try session.consume(frame([[0x67, 4], [0x65, 3]])))
        XCTAssertNil(try session.consume(frame([[0x68, 5], [0x61, 3]])))
        let sample = try XCTUnwrap(session.consume(frame([[0x65, 6]])))
        XCTAssertEqual(sample.format.sequenceParameterSets, [[0x67, 4]])
        XCTAssertEqual(sample.format.pictureParameterSets, [[0x68, 5]])
    }

    func testRejectsTimestampAndUnsupportedCodec() throws {
        var session = H264Session()
        try session.configure(.init(width: 320, height: 240, encoderID: 1, codec: 1))
        XCTAssertThrowsError(try session.consume(frame([[0x65, 3]], UInt64.max))) {
            XCTAssertEqual($0 as? H264Session.Failure, .timestamp)
        }
        XCTAssertThrowsError(try session.configure(.init(width: 320, height: 240, encoderID: 2, codec: 2)))
        XCTAssertThrowsError(try session.consume(frame([[0x65, 3]])))
    }
}
