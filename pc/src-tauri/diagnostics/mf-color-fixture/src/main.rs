// Isolated synthetic capture shim: no desktop, graphics device, network, or installer.
#[path = "../../../src/codec.rs"]
mod codec;
mod mf_encoder {
    include!(concat!(env!("OUT_DIR"), "/mf_encoder_probe.rs"));
}
#[path = "../../../src/sdr_nv12.rs"]
mod sdr_nv12;

mod capture {
    use std::sync::OnceLock;
    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

    pub struct DxgiFrame {
        pub texture: ID3D11Texture2D,
    }

    pub fn capture_dxgi_surface(_: i32, _: i32, _: Option<&str>) -> Result<DxgiFrame, String> {
        Err("DXGI is not valid in the synthetic CPU NV12 fixture".into())
    }

    pub fn capture_nv12_with_target(w: i32, h: i32, _: Option<&str>) -> Result<Vec<u8>, String> {
        if (w, h) != (1280, 720) {
            return Err("Unexpected fixture dimensions".into());
        }
        static NV12: OnceLock<Vec<u8>> = OnceLock::new();
        Ok(NV12.get_or_init(|| {
            let mut bgra = Vec::with_capacity(w as usize * h as usize * 4);
            for _y in 0..h {
                for x in 0..w {
                    bgra.extend_from_slice(if x < w / 2 { &[0, 255, 0, 255] } else { &[0, 0, 255, 255] });
                }
            }
            crate::sdr_nv12::bgra_to_nv12(&bgra, w, h)
        }).clone())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let out = std::env::args_os().nth(1).ok_or("Pass a dedicated fixture output directory")?;
    let selected = match std::env::args().nth(2).as_deref() {
        Some("h264") => codec::CodecId::H264,
        Some("hevc") => codec::CodecId::H265,
        _ => return Err("Pass h264 or hevc".into()),
    };
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out)?;
    for (codec, filename) in [(codec::CodecId::H264, "patches.h264"), (codec::CodecId::H265, "patches.hevc")] {
        if codec != selected { continue; }
        eprintln!("ENCODE START: {codec:?}");
        let mut encoder = mf_encoder::MfEncoder::new(codec, 1280, 720, 30, 6000, 30, None)?;
        let mut file = std::fs::OpenOptions::new().create_new(true).write(true).open(out.join(filename))?;
        let mut frames = 0;
        for _ in 0..24 {
            if let Some((bytes, _)) = encoder.encode_frame()? {
                file.write_all(&bytes)?;
                frames += 1;
            }
        }
        file.sync_all()?;
        if frames < 2 {
            return Err(format!("{codec:?} returned only {frames} samples").into());
        }
        eprintln!("ENCODE PASSED: {codec:?}; {frames} output samples");
    }
    Ok(())
}
