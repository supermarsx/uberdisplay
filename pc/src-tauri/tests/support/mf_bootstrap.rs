use std::io::Write;
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MF_VERSION};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

fn record(step: &str) {
    if let Some(path) = std::env::var_os("UBERDISPLAY_MF_TRACE") {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(file, "MF_BOOTSTRAP {step}").unwrap();
    }
}

fn probe(flags: u32) {
    record("COM start");
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    record("COM ready");
    let started = unsafe { MFStartup(MF_VERSION, flags) };
    record(&format!("MFStartup({flags}) returned {started:?}"));
    let stopped = if started.is_ok() {
        unsafe { MFShutdown() }
    } else {
        Ok(())
    };
    unsafe { CoUninitialize() };
    started.unwrap();
    stopped.unwrap();
    record("shutdown complete");
}

#[test]
#[ignore = "native hosted diagnostic"]
fn full_startup() {
    probe(0); // MFSTARTUP_FULL
}

#[test]
#[ignore = "native hosted diagnostic"]
fn lite_startup() {
    probe(1); // MFSTARTUP_LITE: no Media Foundation sockets initialization.
}
