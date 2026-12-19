//! Headless input-only session for testing client keyboard, touch and pen input without the
//! GUI.
//!
//! Usage: `uberdisplay_input [--dry-run] [--quiet-moves] [--display <id>] [--port <port>] <host> [port=1445]`
//! or, over USB through adb: `uberdisplay_input [options] --usb [serial]`

use std::collections::HashSet;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use uberdisplay_pc::app_state::InputPermissions;
use uberdisplay_pc::pointer_inject::{self, PenSample};
use uberdisplay_pc::protocol::packets::{PenPacket, TouchPacket};
use uberdisplay_pc::{host_transport, input_inject, session_state};

const DEFAULT_PORT: u16 = 1445;
/// Move packets are printed at most this often unless `--quiet-moves` hides them entirely.
const MOVE_PRINT_INTERVAL: Duration = Duration::from_millis(250);

static STOP: AtomicBool = AtomicBool::new(false);

/// Where the client is reached.
enum Target {
    /// Directly over the network.
    Tcp { host: String },
    /// Over USB through an adb forward; `None` uses the only attached device.
    Usb { serial: Option<String> },
}

struct Args {
    target: Target,
    port: u16,
    dry_run: bool,
    quiet_moves: bool,
    display: Option<String>,
}

fn usage() -> String {
    format!(
        "Usage: uberdisplay_input [options] <host> [port={DEFAULT_PORT}]\n       \
         uberdisplay_input [options] --usb [serial]\n\n  \
         --usb [serial]   connect over USB through adb forward instead of to <host>;\n                   \
         the serial may be omitted when one device is attached\n  \
         --dry-run        print received keys, touches and pen events but do not inject them\n  \
         --quiet-moves    do not print touch and pen moves, only state changes\n  \
         --display <id>   target display, e.g. \\\\.\\DISPLAY2 (default: primary monitor)\n  \
         --port <port>    TCP port on the device, same as the second positional argument"
    )
}

fn parse_port(value: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .map_err(|_| format!("Invalid port {value}\n\n{}", usage()))
}

fn parse_args() -> Result<Args, String> {
    let mut dry_run = false;
    let mut quiet_moves = false;
    let mut display = None;
    let mut port_option = None;
    let mut usb: Option<Option<String>> = None;
    let mut positional = Vec::new();
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        let mut value_of = |name: &str| {
            args.next()
                .ok_or_else(|| format!("{name} needs a value\n\n{}", usage()))
        };
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--quiet-moves" => quiet_moves = true,
            "--usb" => {
                // The serial is optional: take the next argument unless it is another option.
                let serial = args.next_if(|next| !next.starts_with('-'));
                usb = Some(serial);
            }
            other if other.starts_with("--usb=") => {
                usb = Some(Some(other["--usb=".len()..].to_string()))
            }
            "--port" => port_option = Some(parse_port(&value_of("--port")?)?),
            "--display" => display = Some(value_of("--display")?),
            "-h" | "--help" => return Err(usage()),
            other if other.starts_with("--port=") => {
                port_option = Some(parse_port(&other["--port=".len()..])?)
            }
            other if other.starts_with("--display=") => {
                display = Some(other["--display=".len()..].to_string())
            }
            other if other.starts_with('-') => {
                return Err(format!("Unknown option {other}\n\n{}", usage()))
            }
            _ => positional.push(arg),
        }
    }
    let (target, port_positional) = match usb {
        Some(serial) => {
            if !positional.is_empty() {
                return Err(format!(
                    "--usb takes a device serial, not a host (unexpected {})\n\n{}",
                    positional[0],
                    usage()
                ));
            }
            (Target::Usb { serial }, None)
        }
        None => {
            if positional.is_empty() || positional.len() > 2 {
                return Err(usage());
            }
            let host = positional.remove(0);
            (Target::Tcp { host }, positional.pop())
        }
    };
    let port = match (port_positional, port_option) {
        (Some(_), Some(_)) => {
            return Err(format!("The port was given twice\n\n{}", usage()));
        }
        (Some(value), None) => parse_port(&value)?,
        (None, Some(port)) => port,
        (None, None) => DEFAULT_PORT,
    };
    Ok(Args {
        target,
        port,
        dry_run,
        quiet_moves,
        display,
    })
}

/// Decides which touch and pen packets are worth a line: every state change, and moves at a
/// limited rate.
struct MoveLimiter {
    quiet_moves: bool,
    last_move_printed: Option<Instant>,
    suppressed: u32,
}

impl MoveLimiter {
    fn new(quiet_moves: bool) -> Self {
        MoveLimiter {
            quiet_moves,
            last_move_printed: None,
            suppressed: 0,
        }
    }

    /// Returns the number of moves skipped since the last printed line, or `None` when this
    /// packet should not be printed.
    fn admit(&mut self, is_move: bool) -> Option<u32> {
        if is_move {
            let due = self
                .last_move_printed
                .map_or(true, |at| at.elapsed() >= MOVE_PRINT_INTERVAL);
            if self.quiet_moves || !due {
                self.suppressed += 1;
                return None;
            }
            self.last_move_printed = Some(Instant::now());
        }
        Some(std::mem::take(&mut self.suppressed))
    }
}

fn skipped_suffix(skipped: u32) -> String {
    if skipped == 0 {
        String::new()
    } else {
        format!("  (+{skipped} moves not shown)")
    }
}

struct TouchPrinter {
    limiter: MoveLimiter,
    down: HashSet<u8>,
}

impl TouchPrinter {
    fn print(&mut self, packet: &TouchPacket) {
        let mut is_move = true;
        for point in &packet.points {
            let changed = if point.down {
                self.down.insert(point.pointer_id)
            } else {
                self.down.remove(&point.pointer_id);
                true
            };
            is_move &= !changed;
        }
        let Some(skipped) = self.limiter.admit(is_move) else {
            return;
        };
        let rect = pointer_inject::target_rect();
        let points: Vec<String> = packet
            .points
            .iter()
            .map(|point| {
                let (x, y) = pointer_inject::map_to_pixel(point.x, point.y, rect);
                let state = if point.down { "down" } else { "up" };
                format!("#{} {state} ({x},{y})", point.pointer_id)
            })
            .collect();
        println!(
            "touch {}{}",
            if points.is_empty() {
                "(no points)".to_string()
            } else {
                points.join("  ")
            },
            skipped_suffix(skipped)
        );
    }
}

struct PenPrinter {
    limiter: MoveLimiter,
    last_flags: Option<u8>,
}

impl PenPrinter {
    fn print(&mut self, packet: &PenPacket) {
        let is_move = self.last_flags == Some(packet.flags);
        self.last_flags = Some(packet.flags);
        let Some(skipped) = self.limiter.admit(is_move) else {
            return;
        };
        let sample = PenSample::from_packet(packet, pointer_inject::target_rect());
        let mut state = vec![if sample.contact {
            "contact"
        } else if sample.in_range {
            "hover"
        } else {
            "out-of-range"
        }];
        if sample.barrel {
            state.push("barrel");
        }
        if sample.inverted {
            state.push("eraser");
        }
        if sample.eraser_button {
            state.push("secondary");
        }
        let tilt = match sample.tilt {
            Some((tilt_x, tilt_y)) => format!("tilt ({tilt_x},{tilt_y})"),
            None => "no tilt".to_string(),
        };
        println!(
            "pen ({},{}) pressure {} flags 0x{:02X} [{}] {tilt}{}",
            sample.x,
            sample.y,
            sample.pressure,
            packet.flags,
            state.join("+"),
            skipped_suffix(skipped)
        );
    }
}

#[cfg(windows)]
fn install_ctrl_handler() {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::Console::SetConsoleCtrlHandler;

    unsafe extern "system" fn handler(_ctrl_type: u32) -> BOOL {
        STOP.store(true, Ordering::SeqCst);
        // Closing the console kills the process as soon as this returns, so release here too.
        input_inject::release_all();
        pointer_inject::release_all();
        BOOL(1)
    }

    if let Err(err) = unsafe { SetConsoleCtrlHandler(Some(handler), true) } {
        eprintln!("warning: could not install Ctrl+C handler: {err}");
    }
}

#[cfg(not(windows))]
fn install_ctrl_handler() {}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    input_inject::set_injection_enabled(!args.dry_run);
    host_transport::apply_input_permissions(InputPermissions {
        enable_input: true,
        touch: true,
        pen: true,
        keyboard: true,
    });
    session_state::update_display_target(args.display.clone());

    host_transport::set_keyboard_observer(Some(Box::new(|android_keycode, down| {
        let direction = if down { "down" } else { "up" };
        match input_inject::android_keycode_to_vk(android_keycode) {
            Some(vk) => println!("key {android_keycode} {direction} -> vk 0x{vk:02X}"),
            None => println!("key {android_keycode} {direction} -> unmapped"),
        }
    })));
    let touch_printer = Mutex::new(TouchPrinter {
        limiter: MoveLimiter::new(args.quiet_moves),
        down: HashSet::new(),
    });
    host_transport::set_touch_observer(Some(Box::new(move |packet| {
        if let Ok(mut printer) = touch_printer.lock() {
            printer.print(packet);
        }
    })));
    let pen_printer = Mutex::new(PenPrinter {
        limiter: MoveLimiter::new(args.quiet_moves),
        last_flags: None,
    });
    host_transport::set_pen_observer(Some(Box::new(move |packet| {
        if let Ok(mut printer) = pen_printer.lock() {
            printer.print(packet);
        }
    })));
    // Mouse / touchpad events follow the same rule: printed always, injected unless --dry-run.
    uberdisplay_pc::input_config::set_defaults_unsaved(uberdisplay_pc::input_config::InputSettings {
        mouse: true,
        ..uberdisplay_pc::input_config::defaults()
    });
    host_transport::refresh_permissions();
    let mouse_dry_run = args.dry_run;
    host_transport::set_mouse_observer(Some(Box::new(move |event| {
        println!(
            "mouse  buttons=0b{:05b} dx={} dy={} wheel={} hwheel={}{}{}",
            event.buttons,
            event.dx,
            event.dy,
            event.wheel_v,
            event.wheel_h,
            if event.flags & uberdisplay_pc::mouse_inject::FLAG_PRECISE_SCROLL != 0 { " precise" } else { "" },
            if mouse_dry_run { " (dry run: not injected)" } else { "" }
        );
    })));
    // Host actions (macro pad buttons the host defines) are printed with the host's answer.
    // This tool loads no macro configuration, so every press is refused and nothing runs.
    {
        use uberdisplay_pc::macro_engine::Observed;
        use uberdisplay_pc::protocol::host_action::{phase_name, status_name};
        uberdisplay_pc::macro_engine::set_observer(Some(Box::new(|event| match event {
            Observed::Received { packet, .. } => {
                println!("host action  type 28  {} id \"{}\" (version {})", phase_name(packet.phase), packet.id.escape_debug(), packet.version)
            }
            Observed::Answered { result, .. } => println!(
                "host action result  type 29  status {} ({}) id \"{}\" message \"{}\" state {} group \"{}\" page \"{}\"",
                result.status,
                status_name(result.status),
                result.id,
                result.message,
                result.state,
                result.group,
                result.page
            ),
        })));
        let flags = uberdisplay_pc::protocol::device::HOST_CAP_FLAGS;
        println!(
            "Host capability flags: 0x{flags:02X} (host actions, bit 4 / 0x10: {})",
            if flags & uberdisplay_pc::protocol::device::CAP_FLAG_HOST_ACTIONS != 0 { "set" } else { "not set" }
        );
    }
    install_ctrl_handler();

    let rect = pointer_inject::target_rect();
    println!(
        "Target display: {} at ({},{}) size {}x{}",
        args.display.as_deref().unwrap_or("primary monitor"),
        rect.left,
        rect.top,
        rect.width,
        rect.height
    );

    let connected = match &args.target {
        Target::Tcp { host } => {
            println!("Connecting to {host}:{} ...", args.port);
            host_transport::connect(host, args.port)
        }
        Target::Usb { serial } => {
            println!(
                "Connecting over USB to {} (device port {}) ...",
                serial.as_deref().unwrap_or("the attached device"),
                args.port
            );
            host_transport::connect_usb(serial.as_deref(), args.port).map(|forward| {
                println!(
                    "adb forward: 127.0.0.1:{} -> {} tcp:{}",
                    forward.local_port, forward.serial, forward.device_port
                );
            })
        }
    };
    if let Err(err) = connected {
        eprintln!("Connect failed: {err}");
        return ExitCode::FAILURE;
    }
    // The host capabilities were sent as part of connecting.

    if args.dry_run {
        println!(
            "Connected (dry run: keys, touches and pen events are printed, not injected). Ctrl+C to quit."
        );
    } else {
        println!(
            "Connected. Keys, touches and pen input from the client are injected into this PC. Ctrl+C to quit."
        );
    }

    while !STOP.load(Ordering::SeqCst) && host_transport::is_connected() {
        thread::sleep(Duration::from_millis(100));
    }

    let peer_closed = !STOP.load(Ordering::SeqCst);
    // Shuts the socket down and releases every key, finger and pen the client still held.
    let _ = host_transport::disconnect();
    host_transport::set_keyboard_observer(None);
    host_transport::set_touch_observer(None);
    host_transport::set_pen_observer(None);
    host_transport::set_mouse_observer(None);
    uberdisplay_pc::macro_engine::set_observer(None);

    println!(
        "{} {} key event(s) and {} pointer frame(s) injected.",
        if peer_closed {
            "Peer disconnected."
        } else {
            "Stopped."
        },
        input_inject::injected_count(),
        pointer_inject::injected_frames()
    );
    if let Some(error) = input_inject::last_error() {
        eprintln!("Last keyboard injection error: {error}");
    }
    if let Some(error) = pointer_inject::last_error() {
        eprintln!("Last pointer injection error: {error}");
    }
    ExitCode::SUCCESS
}
