#![cfg(windows)]

// Compile the actual product modules without the desktop app entry point.
#[path = "../src/capture/mod.rs"]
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
