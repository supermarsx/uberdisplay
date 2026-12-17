import XCTest
@testable import UberDisplayWire

final class AVCTests: XCTestCase {
    func testMixedStartCodesKeepEmulationPreventionAndBothSlices() throws {
        let nals: [[UInt8]] = [[0x67, 1], [0x68, 2], [0x65, 0, 0, 3, 1], [0x65, 9]]
        let raw: [UInt8] = [0] + nals.enumerated().flatMap { item in
            (item.offset.isMultiple(of: 2) ? [0, 0, 0, 1] : [0, 0, 1]) + item.element
        } + [0, 0]
        let converted = try AVC.convert(raw)
        XCTAssertEqual(converted.sequenceParameterSets, [nals[0]])
        XCTAssertEqual(converted.pictureParameterSets, [nals[1]])
        XCTAssertTrue(converted.containsIDR)
        XCTAssertEqual(converted.sample, nals.flatMap { [0, 0, 0, UInt8($0.count)] + $0 })
    }

    func testMalformedAndExcessiveNALCountsFail() {
        let bad: [[UInt8]] = [[], [5, 0, 0, 1, 0x67], [0, 0, 1], [0, 0, 1, 0x80],
                              [0, 0, 1, 0, 0, 1, 0x65]]
        for raw in bad { XCTAssertThrowsError(try AVC.convert(raw)) }
        let nal: [UInt8] = [0, 0, 1, 0x61]
        let many = Array(repeating: nal, count: 1025).flatMap { $0 }
        XCTAssertThrowsError(try AVC.convert(many))
    }
}
