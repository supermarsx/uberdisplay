#![cfg(windows)]

// Compile the actual product modules without the desktop app entry point.
#[path = "../src/capture.rs"]
mod capture;
#[path = "../src/codec.rs"]
mod codec;
#[path = "../src/mf_encoder.rs"]
mod mf_encoder;

use std::io::Write;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MF_VERSION};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

fn trace(msg: &str) {
    let path = std::env::var_os("UBERDISPLAY_MF_TRACE").unwrap();
    let mut dst = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(dst, "{msg}").unwrap();
}

#[test]
#[ignore = "native hosted diagnostic"]
fn standalone_windows_mf_startup() {
    trace("STANDALONE before COM");
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    trace("STANDALONE before MFStartup");
    let started = unsafe { MFStartup(MF_VERSION, 0) };
    trace("STANDALONE MFStartup returned");
    let stopped = if started.is_ok() { unsafe { MFShutdown() } } else { Ok(()) };
    unsafe { CoUninitialize() };
    started.unwrap();
    stopped.unwrap();
    trace("STANDALONE Media Foundation finished");
}

#[test]
#[ignore = "native hosted diagnostic"]
fn standalone_windows_dxgi_factory() {
    trace("STANDALONE DXGI factory call");
    let created: windows::core::Result<IDXGIFactory1> = unsafe { CreateDXGIFactory1() };
    trace("STANDALONE DXGI factory returned");
    assert!(created.is_ok(), "{:?}", created.err());
}

#[test]
#[ignore = "native hosted diagnostic"]
fn standalone_windows_encoder_catalog() {
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_HEVC,
        MFTEnumEx, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ALL, MFT_ENUM_FLAG_LOCALMFT,
        MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        MFStartup(MF_VERSION, 0).unwrap();
        for (codec, subtype) in [("H264", MFVideoFormat_H264), ("HEVC", MFVideoFormat_HEVC)] {
            let ty = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype };
            for (policy, flags) in [
                ("sync-local", MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT),
                ("all", MFT_ENUM_FLAG_ALL),
            ] {
                let mut entries: *mut Option<IMFActivate> = std::ptr::null_mut();
                let mut count = 0;
                let result = MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&ty), &mut entries, &mut count);
                trace(&format!("ENCODER_CATALOG {codec} {policy}: count={count}, result={result:?}"));
                if !entries.is_null() {
                    for i in 0..count {
                        drop((*entries.add(i as usize)).take());
                    }
                    CoTaskMemFree(Some(entries as *const _));
                }
                result.unwrap();
            }
        }
        MFShutdown().unwrap();
        CoUninitialize();
    }
}

#[path = "support/mf_bootstrap.rs"]
mod bootstrap;
