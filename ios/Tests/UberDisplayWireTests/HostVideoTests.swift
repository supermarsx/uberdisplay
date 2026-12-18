import XCTest
@testable import UberDisplayWire

final class HostVideoTests: XCTestCase {
    func testHostConfigurationLayoutAndSignedEncoderID() throws {
        let config = HostWire.Packet(kind: 1, payload: [
            0x80, 7, 0, 0, 0x38, 4, 0, 0,
            0, 15, 0, 0, 0x70, 8, 0, 0,
            0xff, 0xff, 0xff, 0xff, 2, 0, 0, 0
        ])
        XCTAssertEqual(try config.videoConfig(), .init(width: 1920, height: 1080, encoderID: -1, codec: 2))
    }

    func testFrameTimestampAndExactAnnexB() throws {
        let nal: [UInt8] = [0, 0, 0, 1, 0x65, 0x88]
        let payload: [UInt8] = [0x80, 0x15, 0x16, 5, 0, 1, 0, 0, 0] + nal
        let frame = HostWire.Packet(kind: 3, payload: payload)
        XCTAssertEqual(try frame.videoFrame(), .init(presentationTicks100ns: 0x1_0005_1615, annexB: nal))
        XCTAssertThrowsError(try HostWire.Packet(kind: 3, payload: [0x80, 0]).videoFrame())
        XCTAssertEqual(try HostWire.Packet(kind: 3, payload: [0] + nal).videoFrame().presentationTicks100ns, nil)
    }
}
