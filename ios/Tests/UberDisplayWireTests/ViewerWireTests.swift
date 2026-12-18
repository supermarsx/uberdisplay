import XCTest
@testable import UberDisplayWire

final class ViewerWireTests: XCTestCase {
    private let greeting = Array("KELOCUBE_MIRR_004".utf8) + [0]
    private func le(_ n: UInt32, _ len: Int) -> [UInt8] {
        (0..<len).map { UInt8(truncatingIfNeeded: n >> ($0 * 8)) }
    }
    private func packet(_ payload: [UInt8]) -> [UInt8] {
        let inner = le(UInt32(payload.count), 4) + payload
        return [0] + le(UInt32(inner.count), 2) + inner
    }
    private func config(_ id: Int32) -> [UInt8] {
        let widths = le(320, 4) + le(240, 4)
        return packet([1] + widths + widths + le(UInt32(bitPattern: id), 4))
    }
    private var start: [UInt8] {
        packet([3, 0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 3])
    }
    private func receipt(_ event: ViewerWire.Event) throws -> ViewerWire.Receipt {
        guard case let .video(_, receipt) = event else { throw HostWire.Failure.packet }
        return receipt
    }

    func testExactAndroidCompatibleAckAndNoDoubleReceipt() throws {
        let session = ViewerWire()
        let input = greeting + config(-7) + start
        var events: [ViewerWire.Event] = []
        for b in input { events += try session.receive([b]) }
        XCTAssertEqual(events.count, 2)
        let token = try receipt(events[1])
        XCTAssertEqual(session.admittedToDecoder(token), [0, 9, 0, 5, 0, 0, 0, 4, 249, 255, 255, 255])
        XCTAssertNil(session.admittedToDecoder(token))
    }

    func testReconfigureCrossSessionAndMalformedPacketInvalidateOldReceipts() throws {
        let a = ViewerWire(), b = ViewerWire()
        let oldA = try receipt(a.receive(greeting + config(3) + start)[1])
        let oldB = try receipt(b.receive(greeting + config(3) + start)[1])
        XCTAssertNil(a.admittedToDecoder(oldB))
        _ = try a.receive(config(3))
        XCTAssertNil(a.admittedToDecoder(oldA))
        let newA = try receipt(a.receive(start)[0])
        XCTAssertThrowsError(try a.receive(packet([3])))
        XCTAssertNil(a.admittedToDecoder(newA))
        XCTAssertThrowsError(try a.receive(start))
    }
}
