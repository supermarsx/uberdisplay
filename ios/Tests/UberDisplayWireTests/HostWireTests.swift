import XCTest
@testable import UberDisplayWire

final class HostWireTests: XCTestCase {
    private let hello = Array("KELOCUBE_MIRR_004".utf8) + [UInt8(0)]

    func testEveryTCPBoundaryAndTwoChunksForOnePacket() throws {
        // Host sends chunk(stream=0, len=3) and chunk(stream=0, len=4)
        // containing one length-prefixed 3-byte packet.
        let wire = hello + [0, 3, 0, 3, 0, 0, 0, 4, 0, 0, 3, 9, 8]
        for split in 0...wire.count {
            var decoder = HostWire()
            let a = try decoder.receive(Array(wire.prefix(split)))
            let b = try decoder.receive(Array(wire.dropFirst(split)))
            XCTAssertEqual(a + b, [.init(kind: 3, payload: [9, 8])])
        }
    }

    func testRejectsOversizeBeforePayload() throws {
        var decoder = HostWire()
        XCTAssertThrowsError(try decoder.receive(hello + [0, 4, 0, 1, 0, 128, 0])) {
            XCTAssertEqual($0 as? HostWire.Failure, .packet)
        }
    }

    func testRejectsWrongPeerPrefixImmediately() {
        var decoder = HostWire()
        XCTAssertThrowsError(try decoder.receive([65])) {
            XCTAssertEqual($0 as? HostWire.Failure, .handshake)
        }
    }
}
