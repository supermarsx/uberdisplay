#if os(iOS) && canImport(UIKit) && canImport(AVFoundation)
import AVFoundation
import CoreMedia
import Foundation
import UIKit

/// An iPhone/iPad H.264 surface for caller-fed local samples. It neither owns a
/// listener nor starts a connection. UIKit mutation and enqueue are main-actor
/// serialized. No app queue accumulates compressed samples; the caller retains
/// at most its current sample and may retry if the renderer is not ready.
@MainActor
public final class LocalH264SampleView: UIView {
    public enum Admission: Equatable {
        /// Accepted by the display-layer queue, not proof of decode or paint.
        case submitted
        /// Retry the same sample later, before proceeding to dependent frames.
        case retry
        /// Skip this sample and wait for an IDR.
        case needsIDR
    }

    public enum Failure: Error {
        case rendererFailed
        case sampleAttachmentsUnavailable
    }

    public override class var layerClass: AnyClass { AVSampleBufferDisplayLayer.self }

    private var converter = CoreMediaH264()
    private var state = H264LocalAdmission()
    private var displayLayer: AVSampleBufferDisplayLayer {
        // UIKit constructs our backing layer using the override above.
        layer as! AVSampleBufferDisplayLayer
    }

    /// Submit an existing local playback plan. No acknowledgement is sent.
    /// Use the same caller pacing after a retry; dropping a submitted plan
    /// mid-GOP would leave dependent pictures without their references.
    public func submit(_ input: H264Session.Sample) throws -> Admission {
        let ready: Bool
        if #available(iOS 17.0, *) {
            let renderer = displayLayer.sampleBufferRenderer
            guard renderer.status != .failed else { throw Failure.rendererFailed }
            ready = renderer.isReadyForMoreMediaData
        } else {
            guard displayLayer.status != .failed else { throw Failure.rendererFailed }
            ready = displayLayer.isReadyForMoreMediaData
        }
        switch state.decide(input, rendererReady: ready) {
        case .retry: return .retry
        case .needsIDR: return .needsIDR
        case .reset:
            reset()
            return .retry
        case .enqueue: break
        }

        let sample = try converter.makeSample(input)
        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
              CFArrayGetCount(attachments) > 0,
              let item = CFArrayGetValueAtIndex(attachments, 0) else {
            throw Failure.sampleAttachmentsUnavailable
        }
        // Host PTS remains in the sample as metadata. This fixture has no
        // synchronized host/player timebase; do not schedule using host ticks.
        let dictionary = Unmanaged<CFMutableDictionary>.fromOpaque(item).takeUnretainedValue()
        let key = Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque()
        let value = Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
        CFDictionarySetValue(dictionary, key, value)
        displayLayer.videoGravity = .resizeAspect
        if #available(iOS 17.0, *) {
            displayLayer.sampleBufferRenderer.enqueue(sample)
        } else {
            displayLayer.enqueue(sample)
        }
        state.recordSubmission(input)
        return .submitted
    }

    /// Discard enqueued pictures and display content on stop/background,
    /// stream replacement, or decoder failure. Wait for a new IDR after reset.
    public func reset() {
        guard let id = state.beginFlush() else { return }
        converter = CoreMediaH264()
        if #available(iOS 17.0, *) {
            displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: true) { [weak self] in
                Task { @MainActor [weak self] in
                    self?.state.finishFlush(id)
                }
            }
        } else {
            displayLayer.flushAndRemoveImage()
            state.finishFlush(id)
        }
    }
}
#endif
