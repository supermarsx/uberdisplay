# SDR and HDR10 acceptance contract

This staged code models the decision and deliberately makes no change to negotiated packets, the encoder, driver, or viewers. Every test uses synthetic evidence. The reported monitor output gamut and transfer are diagnostic context; they do not prove the capture, encoded format, or sink presentation.

| Layer | SDR acceptance | HDR10 acceptance |
| --- | --- | --- |
| Source/capture | Known SDR RGB or tested HDR→SDR tone mapping; never infer from connector names | Known HDR source and BT.2020/PQ P010, or FP16 scRGB plus a proved primaries/transfer conversion |
| Windows encoder | Actual emitted 8-bit limited-range Rec.709 matrix/primaries with verified transfer, plus decoded patches | Actual HEVC Main10 bitstream with PQ, BT.2020, range and matched static metadata confirmed from stream, not only Media Foundation attributes |
| Session protocol | Preserve existing peers and defaults; verified SDR fallback only | Versioned explicit color capability/selection on both ends; legacy/no capability is not HDR |
| Viewer | Verify actual presented synthetic patches | Verify decoder supports negotiated Main10, reports HDR color format, and presents through an HDR-compatible surface/display mode, with no silent tone mapping claim |

Current Windows capture uses 8-bit DXGI/GDI surfaces and encoder input is NV12; tested HDR monitor metadata on the staging diagnostic is not streamed. The separate SDR branch tested color arithmetic and attributes but its hosted encoder setup also failed on the untagged baseline; no emitted proof from that host. Configure/Capabilities traffic carries a codec ID/mask, not a complete color description. Android MediaCodec presents to a Surface but the current app has no color/profile negotiation or verified HDR display presentation. The separately staged iOS prototype verified an offscreen H.264 decode, not HEVC Main10 or HDR presentation. IddCx WDK prototype retains the SDR descriptor in an inert x64 DLL, intentionally refuses all device additions and offers no active monitor or HDR EDID.

Explicit HDR mode must fail with a reason if a gate is missing. Auto can choose SDR only if that exact source is SDR or tone-mapping from the captured HDR data is verified, and the SDR stream and presentation independently passed. Future wire compatibility work must not reuse unknown capability bits as a declaration of HDR support. This contract makes no HDR10+, Dolby Vision, HDR metadata generation, or compatibility claim.
