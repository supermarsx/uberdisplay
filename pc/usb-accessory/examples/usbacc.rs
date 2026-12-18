//! `usbacc`: look at, and on request act on, the USB cable routes.
//!
//! Read-only commands:
//!   usbacc list      Android devices on the bus and how each could be switched
//!   usbacc drivers   driver state for the accessory routes
//!   usbacc tether    USB tethering adapters and the tablet's address on them
//!
//! Commands that CHANGE DEVICE STATE (they need `--confirm`):
//!   usbacc switch <serial> --confirm   put that tablet into accessory mode
//!   usbacc echo <serial> --confirm     open the accessory link of a tablet
//!                                      already in accessory mode, exchange
//!                                      the session preamble and say bye

use std::process::ExitCode;
use std::time::Duration;

use usb_accessory::aoa::AccessoryIdentity;
use usb_accessory::discover::{self, AndroidDevice, Enumerate};
use usb_accessory::driver_check;
use usb_accessory::session::{self, ByeReason, Nonce, OpenConfig};
use usb_accessory::switcher::{self, Availability};
use usb_accessory::tether;
use usb_accessory::usb::{self, SystemUsb};

const USAGE: &str = "\
usage: usbacc <command>

read-only:
  list                       Android devices on the bus
  drivers                    driver state for the accessory routes
  tether                     USB tethering adapters

CHANGES DEVICE STATE (needs --confirm):
  switch <serial> --confirm  put the tablet into accessory mode; it leaves
                             MTP/adb until the cable is replugged
  echo <serial> --confirm    open the accessory link, exchange the session
                             preamble with the tablet app, then say bye
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let confirmed = args.iter().any(|a| a == "--confirm");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with("--"))
        .collect();
    let result = match words.as_slice() {
        ["list"] => list(),
        ["drivers"] => drivers(),
        ["tether"] => tether_links(),
        ["switch", serial] | ["echo", serial] if !confirmed => Err(format!(
            "`{} {serial}` changes device state; add --confirm to go ahead",
            words[0]
        )),
        ["switch", serial] => switch(serial),
        ["echo", serial] => echo(serial),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn devices() -> Result<Vec<AndroidDevice>, String> {
    discover::list_android(&SystemUsb).map_err(|e| e.to_string())
}

fn print_device(d: &AndroidDevice) {
    let u = &d.device;
    println!(
        "{:04x}:{:04x}  {}  serial {}",
        u.vendor_id,
        u.product_id,
        d.mode,
        d.serial().unwrap_or("(none)")
    );
    println!(
        "  name      {} {}",
        u.manufacturer.as_deref().unwrap_or("?"),
        u.product.as_deref().unwrap_or("?")
    );
    println!("  port      {} (address {})", u.port, u.address);
    match u.speed {
        Some(s) => println!("  speed     {s}, bulk packet {} bytes", s.bulk_max_packet()),
        None => println!("  speed     unknown"),
    }
    println!("  evidence  {:?}", d.evidence);
    for i in &u.interfaces {
        println!(
            "  interface {} class {:02x}/{:02x}/{:02x} {}",
            i.number,
            i.class,
            i.subclass,
            i.protocol,
            i.name.as_deref().unwrap_or("")
        );
    }
    println!(
        "  node      {}{}",
        u.platform_id,
        u.driver
            .as_deref()
            .map(|s| format!(" (driver {s})"))
            .unwrap_or_default()
    );
}

fn list() -> Result<(), String> {
    let all = SystemUsb.enumerate().map_err(|e| e.to_string())?;
    let android = devices()?;
    println!(
        "{} USB device(s) on the bus, {} Android candidate(s)",
        all.len(),
        android.len()
    );
    let switchers = switcher::platform_switchers();
    for d in &android {
        println!();
        print_device(d);
        if d.mode.is_accessory() {
            println!("  switch    not needed, already in accessory mode");
            continue;
        }
        for s in &switchers {
            match s.availability(d) {
                Availability::Ready => println!("  switch    via {}: ready", s.name()),
                Availability::Unavailable(why) => {
                    println!("  switch    via {}: unavailable: {why}", s.name())
                }
            }
        }
    }
    Ok(())
}

fn drivers() -> Result<(), String> {
    let r = driver_check::check();
    println!("accessory WinUSB driver: {}", r.accessory);
    for n in &r.accessory_nodes {
        println!(
            "  node {}  {}  driver {}  problem {}",
            n.instance_id,
            if n.present { "attached" } else { "not attached" },
            n.service.as_deref().unwrap_or("none"),
            n.problem_code.map_or("none".to_string(), |c| c.to_string())
        );
    }
    println!("USB filter driver service: {}", r.filter.service);
    match &r.filter.control {
        Ok(v) => println!(
            "  control device: driver {}.{}.{}, ABI {}.{}, enabled {}, auto-switch {}, {} device(s) attached",
            v.driver_version.0,
            v.driver_version.1,
            v.driver_version.2,
            v.abi_major,
            v.abi_minor,
            v.enabled,
            v.auto_switch,
            v.attached_devices
        ),
        Err(why) => println!("  control device: no answer ({why})"),
    }
    for id in &r.filter.filtered_nodes {
        println!("  filters node {id}");
    }
    if r.adb_server_pids.is_empty() {
        println!("adb server: not running");
    } else {
        println!(
            "adb server: running (process {:?}); it holds the tablet's adb interface, so the \
             adb_interface switcher cannot open it",
            r.adb_server_pids
        );
    }
    if let Some(installed) = r.udev_rule_installed {
        println!(
            "udev rule: {}",
            if installed { "installed" } else { "not installed" }
        );
    }
    Ok(())
}

fn tether_links() -> Result<(), String> {
    let links = tether::detect().map_err(|e| e.to_string())?;
    if links.is_empty() {
        println!("no USB-backed network adapters (USB tethering is off, or no tablet attached)");
        return Ok(());
    }
    for l in &links {
        println!(
            "{}  {}  {}",
            l.interface,
            l.kind,
            if l.up { "up" } else { "down" }
        );
        if let Some(d) = &l.description {
            println!("  description  {d}");
        }
        if let (Some(v), Some(p)) = (l.usb_vendor_id, l.usb_product_id) {
            println!(
                "  usb          {v:04x}:{p:04x} serial {}",
                l.usb_serial.as_deref().unwrap_or("(unknown)")
            );
        }
        println!("  local        {:?}", l.local_addresses);
        match l.peer {
            Some((ip, source)) => println!("  tablet       {ip} (from {source:?})"),
            None => println!("  tablet       address unknown"),
        }
        match l.dial_target(tether::DEFAULT_PORT) {
            Some(target) => println!("  dial         {target}"),
            None => println!("  dial         not possible now"),
        }
    }
    Ok(())
}

fn find(serial: &str) -> Result<AndroidDevice, String> {
    let all = devices()?;
    discover::select(&all, serial, None)
        .cloned()
        .map_err(|e| e.to_string())
}

/// CHANGES DEVICE STATE.
fn switch(serial: &str) -> Result<(), String> {
    let device = find(serial)?;
    print_device(&device);
    if device.mode.is_accessory() {
        println!("already in accessory mode; nothing sent");
        return Ok(());
    }
    let identity = AccessoryIdentity::uberdisplay("usbacc");
    let mut last_error = "no switcher is available on this system".to_string();
    for s in switcher::platform_switchers() {
        if let Availability::Unavailable(why) = s.availability(&device) {
            println!("{}: unavailable: {why}", s.name());
            last_error = why;
            continue;
        }
        println!("{}: sending the accessory switch", s.name());
        let found = switcher::switch_and_wait(
            s.as_ref(),
            &SystemUsb,
            &device,
            &identity,
            switcher::REENUMERATION_TIMEOUT,
        )
        .map_err(|e| e.to_string())?;
        println!("the tablet came back in accessory mode:");
        print_device(&found);
        return Ok(());
    }
    Err(last_error)
}

/// CHANGES DEVICE STATE: opens the tablet's accessory link and writes to it.
fn echo(serial: &str) -> Result<(), String> {
    let device = find(serial)?;
    print_device(&device);
    if !device.mode.is_accessory() {
        return Err("the tablet is not in accessory mode; run `switch` first".into());
    }
    let link = usb::open_link(&device).map_err(|e| e.to_string())?;
    let (reader, mut writer, shutdown) = link.split();
    let nonce = Nonce::random().map_err(|e| e.to_string())?;
    println!("sending the session preamble, nonce {nonce:?}");
    let config = OpenConfig {
        give_up: Duration::from_secs(5),
        ..OpenConfig::default()
    };
    let outcome = session::open(reader, &mut writer, nonce, config).map_err(|f| f.error);
    match &outcome {
        Ok((_, report)) => println!(
            "acknowledged after {} preamble(s), {} stale byte(s) discarded; hello sent",
            report.preambles_sent, report.stale_bytes
        ),
        Err(e) => println!("no session: {e}"),
    }
    let bye = session::send_bye(&mut writer, ByeReason::Normal);
    shutdown.shutdown();
    outcome.map_err(|e| e.to_string())?;
    bye.map_err(|e| format!("could not send bye: {e}"))?;
    println!("bye sent");
    Ok(())
}
