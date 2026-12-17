/// Admission state for an offline, caller-paced H.264 presentation surface.
/// Never retains a sample or decides that a submitted sample was displayed.
struct H264LocalAdmission {
    enum Decision: Equatable { case enqueue, retry, needsIDR, reset }

    private struct Track: Equatable {
        let format: H264Session.Format
        let encoderID: Int32

        init(_ sample: H264Session.Sample) {
            format = sample.format
            encoderID = sample.encoderID
        }
    }

    private var track: Track?
    private var flushID: UInt64 = 0
    private var flushing = false

    func decide(_ sample: H264Session.Sample, rendererReady: Bool) -> Decision {
        guard !flushing else { return .retry }
        if let track, track != Track(sample) { return .reset }
        if track == nil && !sample.sync { return .needsIDR }
        return rendererReady ? .enqueue : .retry
    }

    mutating func recordSubmission(_ sample: H264Session.Sample) {
        track = Track(sample)
    }

    /// Coalesce user resets during a flush; no sample may enter until completion.
    mutating func beginFlush() -> UInt64? {
        guard !flushing else { return nil }
        flushID &+= 1
        flushing = true
        track = nil
        return flushID
    }

    mutating func finishFlush(_ id: UInt64) {
        guard flushing && id == flushID else { return }
        flushing = false
    }
}
