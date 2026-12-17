#if canImport(CoreMedia)
import CoreMedia
import Foundation

/// Turns the portable H.264 playback plan into CoreMedia sample buffers.
/// The caller owns decoding and must flush it on H264Session reconfigure.
public struct CoreMediaH264 {
    public enum Failure: Error, Equatable { case operation(OSStatus), formatMismatch }

    private var cachedFormat: (H264Session.Format, CMVideoFormatDescription)?

    public init() {}

    public mutating func makeSample(_ input: H264Session.Sample) throws -> CMSampleBuffer {
        let format: CMVideoFormatDescription
        if let cachedFormat, cachedFormat.0 == input.format {
            format = cachedFormat.1
        } else {
            format = try Self.makeFormat(input.format)
            cachedFormat = (input.format, format)
        }

        var block: CMBlockBuffer?
        let size = input.avcc.count
        try Self.checked(CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: size,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: size,
            flags: kCMBlockBufferAssureMemoryNowFlag,
            blockBufferOut: &block))
        guard let block else { throw Failure.formatMismatch }
        try input.avcc.withUnsafeBytes { bytes in
            guard let base = bytes.baseAddress else { throw Failure.formatMismatch }
            try Self.checked(CMBlockBufferReplaceDataBytes(
                with: base, blockBuffer: block, offsetIntoDestination: 0, dataLength: size))
        }

        let pts = input.presentationTicks100ns.map { CMTime(value: $0, timescale: 10_000_000) } ?? .invalid
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: pts, decodeTimeStamp: .invalid)
        var sampleSize = size
        var sample: CMSampleBuffer?
        try Self.checked(CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault, dataBuffer: block, formatDescription: format,
            sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing,
            sampleSizeEntryCount: 1, sampleSizeArray: &sampleSize, sampleBufferOut: &sample))
        guard let sample else { throw Failure.formatMismatch }
        if !input.sync, let array = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
           CFArrayGetCount(array) > 0, let item = CFArrayGetValueAtIndex(array, 0) {
            let itemDict = Unmanaged<CFMutableDictionary>.fromOpaque(item).takeUnretainedValue()
            let key = Unmanaged.passUnretained(kCMSampleAttachmentKey_NotSync).toOpaque()
            let value = Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
            CFDictionarySetValue(itemDict, key, value)
        }
        return sample
    }

    private static func makeFormat(_ input: H264Session.Format) throws -> CMVideoFormatDescription {
        let sets = input.sequenceParameterSets + input.pictureParameterSets
        let lengths = sets.map(\.count)
        // Keep every distinct parameter-set pointer alive for the C call.
        let storage = sets.map { bytes -> UnsafeMutablePointer<UInt8> in
            let ptr = UnsafeMutablePointer<UInt8>.allocate(capacity: bytes.count)
            bytes.withUnsafeBufferPointer {
                if let base = $0.baseAddress { ptr.initialize(from: base, count: $0.count) }
            }
            return ptr
        }
        defer {
            for (ptr, length) in zip(storage, lengths) {
                ptr.deinitialize(count: length)
                ptr.deallocate()
            }
        }
        let pointers = storage.map { UnsafePointer($0) }
        var format: CMFormatDescription?
        try checked(CMVideoFormatDescriptionCreateFromH264ParameterSets(
            allocator: kCFAllocatorDefault, parameterSetCount: pointers.count,
            parameterSetPointers: pointers, parameterSetSizes: lengths,
            nalUnitHeaderLength: 4, formatDescriptionOut: &format))
        guard let format else { throw Failure.formatMismatch }
        let dims = CMVideoFormatDescriptionGetDimensions(format)
        guard Int(dims.width) == input.width, Int(dims.height) == input.height else {
            throw Failure.formatMismatch
        }
        return format
    }

    private static func checked(_ result: OSStatus) throws {
        if result != 0 { throw Failure.operation(result) }
    }
}
#endif
