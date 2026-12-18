//! Offline color negotiation contract. Intentionally not wired into the live protocol.
//! A sink's HDR capability is not evidence that the upstream chain can deliver HDR.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceColor {
    Unknown,
    Sdr,
    Hdr,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureColor {
    Unknown,
    Bgra8Srgb,
    P010Bt2020Pq,
    Fp16ScRgb,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestedColor {
    Auto,
    Sdr,
    Hdr10,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorProfile {
    Sdr709,
    Hdr10Pq,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    CaptureColorUnknown,
    SdrBitstreamUnverified,
    SdrPresentationUnverified,
    ToneMapUnverified,
    HdrSourceUnverified,
    HdrCaptureUnverified,
    HdrMain10BitstreamUnverified,
    HdrMetadataUnverified,
    HdrPeerContractMissing,
    HdrDecodeUnverified,
    HdrPresentationUnverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub source: SourceColor,
    pub capture: CaptureColor,
    // These are validation findings for the actual negotiated path, not codec names.
    pub sdr_bitstream_verified: bool,
    pub sdr_presentation_verified: bool,
    pub hdr_to_sdr_tone_map_verified: bool,
    pub scrgb_to_bt2020_pq_verified: bool,
    pub hdr_hevc_main10_bitstream_verified: bool,
    pub hdr_static_metadata_verified: bool,
    pub hdr_peer_contract: bool,
    pub hdr_main10_decode_verified: bool,
    pub hdr_pq_presentation_verified: bool,
}

impl Evidence {
    fn sdr(self) -> Result<ColorProfile, Refusal> {
        if self.capture == CaptureColor::Unknown || self.source == SourceColor::Unknown {
            return Err(Refusal::CaptureColorUnknown);
        }
        let direct_sdr = self.source == SourceColor::Sdr && self.capture == CaptureColor::Bgra8Srgb;
        if !direct_sdr && !self.hdr_to_sdr_tone_map_verified {
            return Err(Refusal::ToneMapUnverified);
        }
        if !self.sdr_bitstream_verified {
            return Err(Refusal::SdrBitstreamUnverified);
        }
        if !self.sdr_presentation_verified {
            return Err(Refusal::SdrPresentationUnverified);
        }
        Ok(ColorProfile::Sdr709)
    }

    fn hdr10(self) -> Result<ColorProfile, Refusal> {
        if self.source != SourceColor::Hdr {
            return Err(Refusal::HdrSourceUnverified);
        }
        if !(self.capture == CaptureColor::P010Bt2020Pq
            || self.capture == CaptureColor::Fp16ScRgb && self.scrgb_to_bt2020_pq_verified)
        {
            return Err(Refusal::HdrCaptureUnverified);
        }
        if !self.hdr_hevc_main10_bitstream_verified {
            return Err(Refusal::HdrMain10BitstreamUnverified);
        }
        if !self.hdr_static_metadata_verified {
            return Err(Refusal::HdrMetadataUnverified);
        }
        if !self.hdr_peer_contract {
            return Err(Refusal::HdrPeerContractMissing);
        }
        if !self.hdr_main10_decode_verified {
            return Err(Refusal::HdrDecodeUnverified);
        }
        if !self.hdr_pq_presentation_verified {
            return Err(Refusal::HdrPresentationUnverified);
        }
        Ok(ColorProfile::Hdr10Pq)
    }

    pub fn select(self, request: RequestedColor) -> Result<ColorProfile, Refusal> {
        match request {
            RequestedColor::Sdr => self.sdr(),
            RequestedColor::Hdr10 => self.hdr10(),
            RequestedColor::Auto => match self.hdr10() {
                Ok(profile) => Ok(profile),
                Err(_) => self.sdr(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sdr() -> Evidence {
        Evidence {
            source: SourceColor::Sdr,
            capture: CaptureColor::Bgra8Srgb,
            sdr_bitstream_verified: true,
            sdr_presentation_verified: true,
            hdr_to_sdr_tone_map_verified: false,
            scrgb_to_bt2020_pq_verified: false,
            hdr_hevc_main10_bitstream_verified: false,
            hdr_static_metadata_verified: false,
            hdr_peer_contract: false,
            hdr_main10_decode_verified: false,
            hdr_pq_presentation_verified: false,
        }
    }
    fn hdr() -> Evidence {
        Evidence {
            source: SourceColor::Hdr,
            capture: CaptureColor::P010Bt2020Pq,
            hdr_hevc_main10_bitstream_verified: true,
            hdr_static_metadata_verified: true,
            hdr_peer_contract: true,
            hdr_main10_decode_verified: true,
            hdr_pq_presentation_verified: true,
            ..sdr()
        }
    }
    #[test]
    fn legacy_verified_sdr_is_not_hdr() {
        assert_eq!(sdr().select(RequestedColor::Auto), Ok(ColorProfile::Sdr709));
        assert_eq!(sdr().select(RequestedColor::Hdr10), Err(Refusal::HdrSourceUnverified));
    }
    #[test]
    fn hdr_display_with_bgra8_does_not_upgrade_capture() {
        let facts = Evidence { capture: CaptureColor::Bgra8Srgb, ..hdr() };
        assert_eq!(facts.select(RequestedColor::Hdr10), Err(Refusal::HdrCaptureUnverified));
        assert_eq!(facts.select(RequestedColor::Auto), Err(Refusal::ToneMapUnverified));
    }
    #[test]
    fn explicit_hdr_never_silently_falls_back() {
        let facts = Evidence { hdr_peer_contract: false, hdr_to_sdr_tone_map_verified: true, ..hdr() };
        assert_eq!(facts.select(RequestedColor::Hdr10), Err(Refusal::HdrPeerContractMissing));
        assert_eq!(facts.select(RequestedColor::Auto), Ok(ColorProfile::Sdr709));
    }
    #[test]
    fn each_hdr_gate_is_required_independently() {
        let full = hdr();
        for (facts, refusal) in [
            (Evidence { hdr_hevc_main10_bitstream_verified: false, ..full }, Refusal::HdrMain10BitstreamUnverified),
            (Evidence { hdr_static_metadata_verified: false, ..full }, Refusal::HdrMetadataUnverified),
            (Evidence { hdr_peer_contract: false, ..full }, Refusal::HdrPeerContractMissing),
            (Evidence { hdr_main10_decode_verified: false, ..full }, Refusal::HdrDecodeUnverified),
            (Evidence { hdr_pq_presentation_verified: false, ..full }, Refusal::HdrPresentationUnverified),
        ] {
            assert_eq!(facts.select(RequestedColor::Hdr10), Err(refusal));
        }
        assert_eq!(full.select(RequestedColor::Auto), Ok(ColorProfile::Hdr10Pq));
    }
    #[test]
    fn float_capture_needs_verified_pq_conversion() {
        let facts = Evidence { capture: CaptureColor::Fp16ScRgb, ..hdr() };
        assert_eq!(facts.select(RequestedColor::Hdr10), Err(Refusal::HdrCaptureUnverified));
        assert_eq!(Evidence { scrgb_to_bt2020_pq_verified: true, ..facts }.select(RequestedColor::Hdr10), Ok(ColorProfile::Hdr10Pq));
    }
    #[test]
    fn no_unknown_capture_and_no_unverified_sdr() {
        for (facts, refusal) in [
            (Evidence { capture: CaptureColor::Unknown, ..sdr() }, Refusal::CaptureColorUnknown),
            (Evidence { source: SourceColor::Unknown, ..sdr() }, Refusal::CaptureColorUnknown),
            (Evidence { sdr_bitstream_verified: false, ..sdr() }, Refusal::SdrBitstreamUnverified),
            (Evidence { sdr_presentation_verified: false, ..sdr() }, Refusal::SdrPresentationUnverified),
        ] {
            assert_eq!(facts.select(RequestedColor::Auto), Err(refusal));
        }
    }
}
