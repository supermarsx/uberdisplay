# ud-link

UberDisplay's low-latency network link as a standalone crate (`ud_link`):
QUIC between the host and the tablet, with the session's packets mapped onto
channels, video as one stream per frame or as datagrams with parity and
NACK, authentication with the pairing key, link feedback, an adaptive
bitrate controller, a playout clock and a lossy-link simulator.

Nothing depends on it yet. The host is meant to use it directly; the Android
app through a small JNI crate that does not exist yet. The bytes on the wire
are in `PROTOCOL.md`.

| Module | What it does |
|---|---|
| `link` | QUIC endpoints on `quinn`: `Listener` (device), `Dialer` (host), `Link`. Authentication exchange, channels, both video modes, feedback. Async (tokio). |
| `blocking` | The same for plain threads: calls with timeouts, and `handle` for callers that can only keep a number. |
| `auth` | Identity certificate and its storage callback, SPKI fingerprints, the pairing proof, TLS configuration. |
| `wire` | Every byte on the wire as encode/decode functions. |
| `dgram`, `fec`, `sequencer` | Datagram video (fragments, Reed-Solomon parity, NACK, deadlines) and in-order delivery, as state machines with the clock passed in. |
| `feedback`, `abr` | `LinkFeedback`, the bitrate controller, the skip-capture and flush signals. |
| `playout` | The receiver's playout clock. |
| `sim` | `LinkModel` (seeded loss, bursts, reordering, delay, jitter, rate cap, blackout) and `LossyProxy`, a UDP relay that applies it to real endpoints. |

## How the two ends use it

Both ends are ordinary threads here (`ud_link::blocking`). Sending never
waits; `recv`, `dial` and `accept` take a timeout in milliseconds.

### Host

```rust
use ud_link::blocking::Dialer;
use ud_link::{ChannelClass, DialTarget, DialerConfig, Identity, LinkConfig, PeerTrust, FRAME_FLAG_KEYFRAME};

// Once per process: one UDP socket for every device.
let identity = Identity::load_or_create(&store)?;          // store: your IdentityStore
let dialer = Dialer::new(DialerConfig {
    bind: "0.0.0.0:0".parse().unwrap(),
    host_id,                                               // 32 hex digits
    identity,
    link: LinkConfig::default(),
})?;

// Per device. `trust` comes from the device store.
let target = DialTarget {
    addr,                                                  // from mDNS or remembered
    device_id,                                             // "" for a device never seen
    trust: PeerTrust { pair_key, pinned_spki },            // both Option<[u8; 32]>
    link: None,                                            // or per-device LinkConfig
};
let link = dialer.dial(&target, 1_500)?;                   // then fall back to TCP
let info = link.info();                                    // paired? fingerprint? device id

// Session packets: the same bytes as on TCP, without the 7.2 framing.
link.send(ChannelClass::Control, &capabilities_packet)?;
link.send(ChannelClass::Control, &configure_packet)?;

// Capture loop.
let feedback = link.feedback();
if ud_link::should_flush_to_keyframe(feedback.send_backlog_ms) {
    link.cancel_stale_frames();                            // then encode a keyframe
} else if ud_link::should_skip_capture(feedback.send_backlog_ms, frame_interval_ms) {
    // skip this capture, before the encoder
}
let flags = if keyframe { FRAME_FLAG_KEYFRAME } else { 0 };
link.send_frame(flags, encoder_id as u32, capture_ts_100ns, &access_unit)?;
encoder.set_bitrate(controller.update(now_ms, &feedback)); // ud_link::BitrateController

// Receive thread.
while let Some(packet) = link.recv(1_000)? {               // Err once the link is closed
    match packet.class {
        ChannelClass::Input => { /* Touch, Pen, Keyboard, InputKey */ }
        ChannelClass::Control => { /* DeviceInfo, DisplayCaps, Command, ... */ }
        ChannelClass::Bulk => { /* profile packets */ }
        ChannelClass::Datagram => { /* FrameDone */ }
        _ => {}
    }
}
```

The existing host session code parses packets after its own `Deframer`; with
this link it receives whole packets (`data_type` byte first) already split,
with the channel they came on. A host that prefers to keep its `Deframer`
and writer untouched sets `LinkConfig::control` to `ControlFraming::Raw` and
gets the bytes of stream 0 as they are (it then writes the hello line
itself).

Address change: when a link closes with an idle timeout, call
`dialer.dial_any(&[addresses from discovery.., remembered..], &target,
500)`. It tries them in order and returns the link and the address that
answered. Keep the encoder, start with a keyframe; `frameSeq` restarts at 0.

### Device

```rust
use std::sync::Arc;
use ud_link::blocking::Listener;
use ud_link::{event, ChannelClass, Identity, LinkConfig, ListenerConfig, PeerDirectory, PeerTrust};

struct KnownHosts { /* the app's pairing store */ }
impl PeerDirectory for KnownHosts {
    fn lookup(&self, host_id: &str) -> PeerTrust { /* pair_key and pinned_spki, or default */ }
}

let listener = Listener::bind(ListenerConfig {
    bind: "0.0.0.0:1445".parse().unwrap(),
    device_id,
    identity: Identity::load_or_create(&store)?,
    link: LinkConfig { require_pairing, ..Default::default() },
    peers: Arc::new(KnownHosts { .. }),
})?;

let link = listener.accept(1_000)?;                        // Err(Timeout): call again
let info = link.info();
if !info.paired {
    // Trust on first use: show ud_link::fingerprint_short(&info.peer_fingerprint)
    // in the approval prompt; on "no", link.close(..). On "yes", store the
    // fingerprint as pinned_spki for info.peer_id.
}
for rejection in listener.take_rejections() { /* event log: who was refused and why */ }

loop {
    let Some(packet) = link.recv(1_000)? else { continue };
    match packet.class {
        ChannelClass::Video => {
            let header = ud_link::FrameHeader::decode(&packet.data).unwrap();
            let access_unit = &packet.data[ud_link::FRAME_HEADER_LEN..];
            let playout = clock.on_frame(header.capture_ts_100ns, now_us);   // ud_link::PlayoutClock
            // queue to MediaCodec; releaseOutputBuffer(index, playout.present_at_us * 1000)
            link.report_decoder(decoder_queue, clock.late_frames() as u32);
        }
        ChannelClass::Event if packet.data == [event::KEYFRAME_NEEDED] => {
            link.send(ChannelClass::Control, &[16, 1, 0, 0, 0])?;            // Command 1
        }
        ChannelClass::Control => { /* Configure, Capabilities, ... */ }
        _ => {}
    }
}
// Input goes out with link.send(ChannelClass::Input, &touch_packet).
```

Frames arrive in order and decodable: after a loss nothing is delivered
until the next keyframe, and the link says so with the event above.

Channels are independent, so a frame can arrive before the `Configure` it
belongs to (that one travels on the control stream). `FrameHeader::epoch` is
the `encoderId` of the frame's `Configure`: hold a frame whose epoch has not
been configured yet. The link itself drops frames of an epoch older than the
newest it has seen.

### A JNI wrapper

The wrapper is a Rust `cdylib` (`android/native`) that depends on this crate
and exports `Java_...` functions. What it needs is already in
`ud_link::blocking` and `ud_link::blocking::handle`:

| Kotlin `external fun` | Rust call | Notes |
|---|---|---|
| `open(config...): Long` | `handle::open_listener(ListenerConfig)` | The wrapper fills the config from primitive arguments. `IdentityStore` and `PeerDirectory` are implemented in the wrapper by calling back into Kotlin (or by passing the identity blob and the peer table in as byte arrays). |
| `accept(listener: Long, timeoutMs: Int): Long` | `handle::accept` | Blocks the calling thread; call it from a worker thread. 0 or an exception on error. |
| `info(link: Long): ByteArray` | `handle::link(h)?.info()` | Serialise in the wrapper. |
| `recv(link: Long, timeoutMs: Int): ByteArray?` | `link.recv(timeout)` | Return one array: class byte, then `Received::data`. `null` on timeout. For video the data is the 25-byte header and the access unit. |
| `send(link: Long, cls: Int, packet: ByteArray): Int` | `link.send(ChannelClass::from_code(cls)?, &bytes)` | Returns `LinkError::code()` or 0. Never blocks. |
| `reportDecoder(link, queue, late)` | `link.report_decoder` | |
| `receiverReport(link): ByteArray` | `link.receiver_report().encode()` | Layout: `PROTOCOL.md` 8.4. |
| `close(handle: Long)` | `handle::close` | Works for listeners, dialers and links. |

Rules for the wrapper: every call takes and returns owned data (no Rust
borrow crosses the JNI boundary); handles are never 0 and never reused;
`recv`, `accept` and `dial` must not be called on the main thread; a link
may be used from several threads at once (one receiving, others sending).
The runtime behind the blocking calls is two threads named `ud-link`,
started on first use.

### Error codes

`LinkError::code()` for wrappers that pass a number:

| Code | Error | Code | Error |
|---:|---|---:|---|
| 1 | `Io` | 9 | `WrongDevice` |
| 2 | `Tls` | 10 | `UnknownPeer` |
| 3 | `Timeout` | 11 | `Protocol` |
| 4 | `Handshake` | 12 | `Closed` (with the close code when there is one) |
| 5 | `Busy` | 13 | `TooLarge` |
| 6 | `AuthFailed` | 14 | `WouldBlock` |
| 7 | `PairingRequired` | 15 | `Invalid` |
| 8 | `PinMismatch` | | |

### `LinkFeedback` as bytes

`LinkFeedback::encode()` is 144 bytes, little-endian, `f32` as IEEE 754:

| Offset | Type | Field | Offset | Type | Field |
|---:|---|---|---:|---|---|
| 0 | u32 | `rtt_us` | 52 | u64 | `sent_packets` |
| 4 | u32 | `rtt_var_us` | 60 | u64 | `lost_packets` |
| 8 | f32 | `loss_ratio` (0..1, last second) | 68 | u64 | `congestion_events` |
| 12 | u64 | `cwnd_bytes` | 76 | u64 | `retransmits` (fragments after NACK) |
| 20 | u32 | `send_backlog_ms` | 84 | u64 | `fec_sent` |
| 24 | u64 | `send_backlog_bytes` | 92 | u64 | `fec_recovered` |
| 32 | f32 | `delay_trend_ms_per_s` | 100 | u64 | `nacks` |
| 36 | u32 | `jitter_us` | 108 | u64 | `frames_sent` |
| 40 | u32 | `late_frames` | 116 | u64 | `frames_cancelled` |
| 44 | u16 | `decoder_queue` | 124 | u32 | `frames_delivered` (by the receiver) |
| 46 | u16 | `path_mtu` | 128 | u32 | `frames_dropped` (by the receiver) |
| 48 | u16 | `max_datagram` | 132 | u64 | `video_bytes_sent` |
| 50 | u16 | zero | 140 | u32 | `report_age_ms` (`0xFFFFFFFF` before the first report) |

`send_backlog_ms` is, in stream mode, the age of the oldest frame the peer
has not acknowledged in full, minus one round trip and a 6 ms allowance for
the acknowledgement; in datagram mode, the age of the oldest frame not yet
handed to QUIC plus the time QUIC needs to drain its datagram buffer.
quinn does not expose how many stream bytes it retransmitted, so
`retransmits` counts datagram-mode fragments only and `lost_packets` is the
figure for stream mode.

## Settings (`LinkConfig`)

| Field | Default | Meaning |
|---|---|---|
| `keep_alive_ms` / `idle_timeout_ms` | 1000 / 5000 | |
| `mtu_cap` | 0 | 0 = discover up to 1452; 1200 = no discovery; otherwise the upper bound |
| `congestion` | `Cubic` | `NewReno`, `Bbr` (quinn calls its BBR experimental) |
| `video_mode` | `Stream` | `Datagram` = fragments with parity and NACK. Changeable on a live link (`set_video_mode`); send a keyframe after a change. |
| `fec` | `Off` | `Percent10/20/40`, `Auto`. Datagram mode only. |
| `control` | `Framed` | `Raw` = the caller handles hello and 7.2 framing |
| `hello_version` | 4 | |
| `max_frame_bytes` | 16 MiB | |
| `max_inflight_frames` | 256 | `send_frame` answers `WouldBlock` beyond |
| `auth_timeout_ms` | 5000 | |
| `frame_deadline_ms` | 100 | datagram mode: give a frame up / stop retransmitting |
| `require_pairing` | false | refuse unpaired peers |
| `recv_queue` / `send_queue` | 1024 / 1024 | packets |

## `udlink`

```
cargo run --release --example udlink -- loopback
cargo run --release --example udlink -- loopback --transport quic-dgram --fec 20 --delay 2 --loss 2 --cc bbr
cargo run --release --example udlink -- loopback --transport tcp
cargo run --release --example udlink -- serve --listen 0.0.0.0:1445          # on one machine
cargo run --release --example udlink -- dial 192.168.1.50:1445 --mbps 30    # on the other
```

`serve` plays the device, `dial` the host; `loopback` runs both in one
process. Synthetic frames (checksummed, keyframes eight times a normal
frame) are sent at `--fps` and `--mbps`; both ends print a line per second
and a summary. `--transport tcp` sends the same frames in today's TCP
framing through a writer thread and a queue, as the host does, for
comparison. `--loss`, `--burst`, `--burst-enter`, `--delay`, `--jitter`,
`--reorder`, `--rate` put a `LossyProxy` between the two QUIC endpoints (both
directions). They cannot be applied to the TCP baseline: there is no way to
drop TCP segments from user space, so TCP under loss needs a network
emulator (netem, clumsy) or a real network.

Latency is arrival minus capture on the wall clock, so it is absolute only
when both ends are on one machine. `serve` also prints the latency above the
smallest value seen, which works across machines.

### Measured on loopback

Release build, Windows 11, both ends in one process on 127.0.0.1, 60 fps for
10 s, keyframe every 120 frames, one run each (values move by a few tenths
of a millisecond between runs; the TCP p99 was 0.5 ms in this run and 3 to
4 ms in two earlier ones). Latency is capture to arrival of the whole frame,
in milliseconds. "Delay 2" is 2 ms each way in the relay.

20 Mbit/s, no loss:

| Transport | Path | Frames | p50 | p95 | p99 | max |
|---|---|---:|---:|---:|---:|---:|
| TCP (today's framing) | direct | 600 | 0.26 | 0.38 | 0.51 | 13.90 |
| QUIC, stream per frame | direct | 600 | 0.59 | 0.95 | 1.67 | 2.63 |
| QUIC, datagrams | direct | 600 | 0.64 | 1.00 | 1.53 | 4.59 |
| QUIC, stream per frame | delay 2 | 600 | 3.31 | 4.00 | 5.70 | 33.88 |
| QUIC, datagrams | delay 2 | 600 | 3.01 | 3.63 | 4.74 | 29.85 |

8 Mbit/s, delay 2, random loss, Cubic:

| Transport | Loss | Frames | p50 | p95 | p99 | max | Repair |
|---|---:|---:|---:|---:|---:|---:|---|
| QUIC, stream per frame | 1 % | 600 | 6.38 | 11.83 | 28.45 | 43.70 | QUIC retransmission |
| QUIC, datagrams | 1 % | 599 | 3.47 | 24.15 | 28.35 | 46.31 | 69 NACKs, 77 fragments resent |
| QUIC, datagrams, parity 20 % | 1 % | 599 | 3.58 | 9.29 | 28.98 | 44.09 | 68 fragments rebuilt, 0 NACKs |
| QUIC, stream per frame | 2 % | 597 | 7.73 | 23.63 | 44.34 | 57.85 | QUIC retransmission |
| QUIC, datagrams | 2 % | 598 | 7.76 | 25.35 | 56.73 | 90.31 | 148 NACKs, 183 resent |
| QUIC, datagrams, parity 20 % | 2 % | 593 | 6.91 | 9.41 | 37.35 | 74.16 | 148 rebuilt, 1 NACK, 47 resent |

20 Mbit/s, delay 2, 2 % random loss (frames not counted were skipped before
"encoding" because of backlog):

| Transport | Controller | Frames | p50 | p95 | p99 | max |
|---|---|---:|---:|---:|---:|---:|
| QUIC, stream per frame | Cubic | 532 | 16.96 | 55.44 | 149.90 | 197.61 |
| QUIC, stream per frame | BBR | 600 | 3.07 | 16.64 | 24.20 | 24.69 |
| QUIC, datagrams | BBR | 600 | 8.81 | 24.85 | 33.51 | 40.49 |
| QUIC, datagrams, parity 20 % | BBR | 600 | 3.83 | 9.62 | 14.31 | 23.41 |

20 Mbit/s, delay 2, loss in bursts (mean 6 packets, about 1 % overall), BBR:

| Transport | Frames | p50 | p95 | p99 | max |
|---|---:|---:|---:|---:|---:|
| QUIC, stream per frame | 600 | 3.05 | 7.64 | 23.71 | 24.89 |
| QUIC, datagrams, parity 20 % | 600 | 3.30 | 4.55 | 20.86 | 25.73 |

What the numbers say:

- On a clean path QUIC costs about 0.3 to 0.4 ms over TCP at the median
  (encryption and user-space packet handling). There is nothing for it to
  win there.
- Under random loss the congestion controller decides more than the video
  mode does. QUIC datagrams are congestion controlled like streams, and
  Cubic reads every loss as congestion: at 2 % loss it could not carry 20
  Mbit/s on this path, in either mode, and parity only adds to the load. In
  an earlier run at 20 Mbit/s with Cubic, datagram mode delivered 115 to 194
  of 600 frames at 2 % loss. Wi-Fi loss is mostly not congestion, so BBR (or
  staying below what Cubic allows, which is what the bitrate controller is
  for) matters on such links.
- With a controller that keeps sending, parity is what shortens the tail:
  p95 9.6 ms against 16.6 (streams) and 24.9 (datagrams with NACK only).
  A frame repaired by NACK arrives roughly 20 ms late here, on a path with
  a 4 to 6 ms round trip; where the rest of that time goes has not been
  traced.
- No TCP figure under loss exists (see above), so "QUIC beats TCP on a
  lossy link" is not shown by these runs.

## Tests

`cargo test` runs the unit tests of every module and `tests/loopback.rs`,
which uses real QUIC endpoints on 127.0.0.1 (through the lossy relay where a
test needs loss, a rate cap or a blackout): handshake, authentication in all
its outcomes, every channel class, order under loss, datagram repair,
keyframe fallback, cancellation of stale frames, keep-alive and idle close,
redial after an address change, replacement by the same host, busy refusal,
feedback, MTU cap, congestion controllers, the blocking facade and handles.

## Building for Android

Not done yet: the machine this was written on had Rust 1.93 with no Android
target installed, no `cargo-ndk` and no NDK in either Android SDK (so no
`cargo check --target` was possible either). The intended steps:

```
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
set ANDROID_NDK_HOME=<sdk>\ndk\<version>
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 --platform 21 -o ../../android/app/src/main/jniLibs build --release
```

run in the JNI crate (`crate-type = ["cdylib"]`), which depends on this one.
Notes:

- `ring` compiles C and assembly with the NDK's clang; `cargo-ndk` sets the
  compiler variables it needs. No CMake or NASM is involved, which is the
  reason `ring` is used instead of `aws-lc-rs` (rustls marks its `ring`
  provider deprecated for lacking post-quantum key exchange).
- `reed-solomon-simd` picks NEON on arm64 at run time and falls back to
  portable code elsewhere.
- The socket asks for 4 MiB receive and 1 MiB send buffers; Android grants
  at most `net.core.rmem_max` / `wmem_max`.
- The app needs only the `INTERNET` permission.
- `quinn` lists Linux, macOS and Windows as tested; Android is not on that
  list.

## Dependencies and their licences

Resolved for `x86_64-pc-windows-msvc`; the Android targets add no crate.
All permissive.

| Licence | Crates |
|---|---|
| MIT OR Apache-2.0 | quinn 0.11.12, quinn-proto 0.11.19, quinn-udp 0.5.16, rcgen 0.14.12, rustls-pki-types 1.16.0, socket2 0.6.7, cfg-if, chacha20, cpufeatures (0.2, 0.3), deranged, fixedbitset, getrandom (0.2, 0.4), libc, num-conv, once_cell, pin-project-lite, powerfmt, proc-macro2, quote, rand 0.10.5, rand_core, rand_pcg, rustc-hash, syn, thiserror, thiserror-impl, time, time-core, windows-link, windows-sys, yasna, zeroize |
| Apache-2.0 OR ISC OR MIT | rustls 0.23.49 |
| MIT | tokio 1.54.2, tokio-macros, bytes, mio, slab, tracing, tracing-core |
| MIT AND BSD-3-Clause | reed-solomon-simd 3.1.0 |
| Apache-2.0 AND ISC | ring 0.17.14 |
| ISC | rustls-webpki 0.103.17, untrusted |
| BSD-3-Clause | subtle |
| MIT OR Apache-2.0 OR Zlib | lru-slab, tinyvec |
| (MIT OR Apache-2.0) AND Unicode-3.0 | unicode-ident |

Regenerate with `cargo tree -e normal --prefix none --format "{p}|{l}"`.
The crate itself is under the repository's MIT licence (`license.md`).

## Not verified

- Anything on a real network: Wi-Fi, a real path MTU, a firewall, roaming.
  All numbers above are loopback.
- Anything on Android: the build, `ring` and `quinn` on the three ABIs,
  socket buffer limits, battery cost.
- TCP under loss (see `udlink` above).
- Migration of a QUIC connection when the host's own address changes
  (quinn does this for clients; no test here exercises it).
- The authentication design has had no outside review.
