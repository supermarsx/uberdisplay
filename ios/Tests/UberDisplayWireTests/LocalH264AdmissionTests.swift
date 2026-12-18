import XCTest
@testable import UberDisplayWire

final class LocalH264AdmissionTests: XCTestCase {
    private func sample(sync: Bool, width: Int = 64, encoder: Int32 = 1) -> H264Session.Sample {
        let format = H264Session.Format(width: width, height: 48,
            sequenceParameterSets: [[0x67, 1]], pictureParameterSets: [[0x68, 1]])
        // Admission tests use sample metadata only, not a decodable picture.
        return H264Session.Sample(format: format, encoderID: encoder,
            presentationTicks100ns: nil, sync: sync, avcc: [])
    }

    func testReadinessDoesNotAdmitOrRetainASample() {
        var gate = H264LocalAdmission()
        let idr = sample(sync: true)
        let delta = sample(sync: false)
        XCTAssertEqual(gate.decide(idr, rendererReady: false), .retry)
        XCTAssertEqual(gate.decide(delta, rendererReady: true), .needsIDR)
        XCTAssertEqual(gate.decide(idr, rendererReady: true), .enqueue)
        gate.recordSubmission(idr)
        XCTAssertEqual(gate.decide(delta, rendererReady: false), .retry)
        XCTAssertEqual(gate.decide(delta, rendererReady: true), .enqueue)
    }

    func testFormatAndEncoderReplacementRequireFlushAndFreshIDR() throws {
        var gate = H264LocalAdmission()
        gate.recordSubmission(sample(sync: true))
        XCTAssertEqual(gate.decide(sample(sync: true, width: 80), rendererReady: true), .reset)
        XCTAssertEqual(gate.decide(sample(sync: true, encoder: 2), rendererReady: true), .reset)
        let id = try XCTUnwrap(gate.beginFlush())
        XCTAssertNil(gate.beginFlush())
        XCTAssertEqual(gate.decide(sample(sync: true), rendererReady: true), .retry)
        gate.finishFlush(id &- 1)
        XCTAssertEqual(gate.decide(sample(sync: true), rendererReady: true), .retry)
        gate.finishFlush(id)
        XCTAssertEqual(gate.decide(sample(sync: false, width: 80), rendererReady: true), .needsIDR)
        XCTAssertEqual(gate.decide(sample(sync: true, width: 80), rendererReady: true), .enqueue)
    }
}
