import XCTest
#if canImport(CoreMedia)
import CoreMedia
#endif
#if os(iOS) && targetEnvironment(simulator) && canImport(VideoToolbox)
import CoreVideo
import VideoToolbox
#endif
@testable import UberDisplayWire

final class WindowsH264FixtureTests: XCTestCase {
    // Owned synthetic 320x240 NV12 markers emitted by the standalone
    // Windows 2025 Media Foundation encoder, Actions run 50132386382.
    private let expected: [(UInt64, String)] = [
        (0, "00000001091000000001674d401495a0507ec044000003000400000300f03682211a800000000168ce38800000000106052f02f86150fc704172b73248f3a72a3d344d6963726f736f667420482e32363420456e636f6465722056312e352e330080000000010605eacbb21392987343daa8a6c74298356cf57372633a3320683a32343020773a333230206670733a33302e3030302070663a3737206c766c3a3520623a30206271703a3320676f703a3930206964723a393020736c633a3220636d703a302072633a312071703a323620726174653a31303030303030207065616b3a3020627566663a333735303030207265663a3120737263683a33322061737263683a3120737562703a31207061723a362033203320726e643a302063616261633a30206c703a302063746e743a30206175643a31206c61743a312077726b3a31207675693a31206c79723a31203c3c0080000000016588804ffffe1e8a0002033ef15befbefbefbefbefbefbefbefbefac56baebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebc00000000165011a22013ffff87a2800080cfbc56fbefbefbefbefbefbefbefbefbeb15aebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaebaf"),
        (333333, "00000001093000000001619a03859a2111c21f87a2800080a7c4788f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe00000000161011a680e16688447087e1e8a0002029f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e23c479fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f8"),
        (666666, "00000001093000000001619a05826688447087e1e8a000207ff11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e23c479fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f80000000161011a6816099a2111c21f87a2800081ffc4788f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe"),
        (999999, "00000001093000000001619a07836688447087e1e8a0002065f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e23c479fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f80000000161011a681e0d9a2111c21f87a280008197c4788f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe"),
        (1333332, "00000001093000000001619a098119a2111c21f87a2800083cfc4788f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe0000000161011a6826046688447087e1e8a00020f3f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e23c479fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f80"),
        (1666665, "00000001093000000001619a0b8159a2111c21f87a280008337c4788f11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe0000000161011a682e056688447087e1e8a00020cdf11e23c4788f11e23c4788f11e23c4788f11e23c4788f11e23c479fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f9fcfe7f3f80"),
    ]

    func testNativeMarkerBytesSurviveHostEnvelopeAndShortReads() throws {
        func little(_ n: UInt64, _ count: Int) -> [UInt8] {
            (0..<count).map { UInt8(truncatingIfNeeded: n >> ($0 * 8)) }
        }
        let frames: [[UInt8]] = expected.map { _, hex in
            var data: [UInt8] = []
            var position = hex.startIndex
            while position != hex.endIndex {
                let next = hex.index(position, offsetBy: 2)
                data.append(UInt8(hex[position..<next], radix: 16)!)
                position = next
            }
            return data
        }
        var input = Array("KELOCUBE_MIRR_004".utf8) + [0]
        for (index, frame) in frames.enumerated() {
            let bytes: [UInt8] = [3, 0x80] + little(expected[index].0, 8) + frame
            let packet = little(UInt64(bytes.count), 4) + bytes
            input += [0] + little(UInt64(packet.count), 2) + packet
        }
        var parser = HostWire()
        var received: [HostWire.Packet.VideoFrame] = []
        for offset in stride(from: 0, to: input.count, by: 13) {
            let chunk = Array(input[offset..<min(offset + 13, input.count)])
            received += try parser.receive(chunk).map { try $0.videoFrame() }
        }
        XCTAssertEqual(received.map(\.presentationTicks100ns), expected.map { Optional($0.0) })
        XCTAssertEqual(received.map(\.annexB), frames)
        var session = H264Session()
        try session.configure(.init(width: 320, height: 240, encoderID: 17, codec: 1))
        let samples = try received.compactMap { try session.consume($0) }
        XCTAssertEqual(samples.count, 6)
        #if canImport(CoreMedia)
        var coreMedia = CoreMediaH264()
        for (index, plan) in samples.enumerated() {
            let buffer = try coreMedia.makeSample(plan)
            XCTAssertEqual(CMSampleBufferGetNumSamples(buffer), 1)
            XCTAssertEqual(CMSampleBufferGetTotalSampleSize(buffer), plan.avcc.count)
            let pts = CMSampleBufferGetPresentationTimeStamp(buffer)
            XCTAssertEqual(pts.value, Int64(expected[index].0))
            XCTAssertEqual(pts.timescale, 10_000_000)
            #if os(iOS) && targetEnvironment(simulator) && canImport(VideoToolbox)
            if index == 0 { try assertSimulatorDecodesFixtureIDR(buffer) }
            #endif
        }
        #endif
        XCTAssertEqual(samples.map(\.presentationTicks100ns), expected.map { Optional(Int64($0.0)) })
        let converted = try received.map { try AVC.convert($0.annexB) }
        XCTAssertEqual(converted.map(\.containsIDR), [true, false, false, false, false, false])
        XCTAssertEqual(converted[0].sequenceParameterSets.count, 1)
        XCTAssertEqual(converted[0].pictureParameterSets.count, 1)
        for (index, accessUnit) in converted.enumerated() {
            var offset = 0
            var types: [UInt8] = []
            while offset < accessUnit.sample.count {
                let length = accessUnit.sample[offset..<(offset + 4)].reduce(0) { ($0 << 8) | Int($1) }
                offset += 4
                types.append(accessUnit.sample[offset] & 31)
                offset += length
            }
            XCTAssertEqual(offset, accessUnit.sample.count)
            XCTAssertEqual(types, index == 0 ? [9, 7, 8, 6, 6, 5, 5] : [9, 1, 1])
        }
    }
    #if os(iOS) && targetEnvironment(simulator) && canImport(VideoToolbox)
    // Decode the repository's existing synthetic 320x240 fixture IDR. This is
    // an offscreen pixel-buffer check, not a view/paint or hardware assertion.
    private func assertSimulatorDecodesFixtureIDR(_ sample: CMSampleBuffer) throws {
        let format = try XCTUnwrap(CMSampleBufferGetFormatDescription(sample))
        var decoder: VTDecompressionSession?
        let create = VTDecompressionSessionCreate(
            allocator: nil, formatDescription: format, decoderSpecification: nil,
            imageBufferAttributes: nil, outputCallback: nil, decompressionSessionOut: &decoder)
        XCTAssertEqual(create, 0)
        let session = try XCTUnwrap(decoder)
        defer { VTDecompressionSessionInvalidate(session) }

        let decoded = expectation(description: "VideoToolbox returns fixture pixel buffer")
        let submitted = VTDecompressionSessionDecodeFrame(
            session, sampleBuffer: sample, flags: [], infoFlagsOut: nil,
            outputHandler: { status, _, buffer, _, _ in
                defer { decoded.fulfill() }
                XCTAssertEqual(status, 0)
                guard let buffer else {
                    XCTFail("VideoToolbox produced no pixel buffer")
                    return
                }
                XCTAssertEqual(CVPixelBufferGetWidth(buffer), 320)
                XCTAssertEqual(CVPixelBufferGetHeight(buffer), 240)
            })
        XCTAssertEqual(submitted, 0)
        if submitted == 0 {
            XCTAssertEqual(VTDecompressionSessionFinishDelayedFrames(session), 0)
            XCTAssertEqual(VTDecompressionSessionWaitForAsynchronousFrames(session), 0)
            wait(for: [decoded], timeout: 5)
        }
    }
    #endif
}
