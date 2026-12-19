# UberDisplay — Product & Technical Specification

This document specifies **UberDisplay** based on the implementation currently present in `superdisplayded/` (an Android “mirror client” application with USB + Wi‑Fi transports, video decode/render, and bidirectional input).

If UberDisplay is intended to be wire‑compatible with the existing host/driver implementation, the protocol constants and packet formats described here should remain unchanged.

---

## 1) Summary

UberDisplay is a multi-component system that turns an Android device into an **external display + input surface** for a host computer.

Core capabilities:
- Receive a low-latency video stream from the host and render it fullscreen.
- Send touch, pen/stylus, and keyboard input back to the host.
- Connect via:
  - **USB (AOAP / Android Open Accessory)**, and/or
  - **Wi‑Fi (TCP server on device)**.
- Provide an **on-screen action menu** for quick commands and view/crop presets.
- Optional **foreground service** to remain connected in the background.
- Optional diagnostics/error reporting.

### System Components (Target)
- **Android app (Client)**: receives frames, renders, and sends input back.
- **PC app (Host agent)**: cross-platform desktop app that captures/encodes video and injects input. Implemented in **Tauri** with **Rust** backend and **Next.js** frontend.
- **Windows virtual display driver**: optional-but-recommended driver that creates a virtual monitor so apps can render to a simulated screen (similar in scope to `https://github.com/VirtualDrivers/Virtual-Display-Driver`).

Non-capabilities (as implied by the current client source):
- The Android app does not itself implement the host-side capture/encode “driver” or PC agent.
- The Android app does not discover hosts automatically (Wi‑Fi is via a listening TCP port; USB is via accessory attach/polling).

---

## 2) Terminology

- **Host**: the PC-side system (PC app/agent + any required drivers) sending video frames and receiving input events.
- **Client**: the Android app (UberDisplay).
- **Transport**: the underlying connection (USB AOAP pipe or TCP socket).
- **Session**: an active mirroring run from "start" to "stop" including decoding and input.
- **AOAP**: Android Open Accessory Protocol (USB accessory mode).
- **Crop / View**: a transform applied to the host surface used for "zoom/pan/rotate" style view control.
- **Virtual display driver**: OS driver that creates a simulated monitor (Windows target).

---

## 3) Goals and Non‑Goals

### Goals
- Low-latency, stable display mirroring with responsive input.
- USB-first workflow with optional Wi‑Fi workflow.
- Minimal on-device steps: connect, open UberDisplay, mirror starts, input works.
- Robust handling of disconnects, version mismatch, and “no video” scenarios.
- Configurable input modes, action menu, framerate/quality/resolution controls.

### Non‑Goals
- Implementing the host capture/encode pipeline inside the Android app.
- Remote internet streaming; the protocol is intended for local USB/Wi‑Fi.
- Strong network authentication (the reference implementation is effectively “LAN‑open”).

---

## 4) User Experience (High Level)

### Primary flows
1. **USB (recommended)**
   - User plugs Android device into host.
   - Host places device into AOAP accessory mode (host-side responsibility).
   - Client detects accessory, negotiates protocol versions, starts a session, displays video.
   - **Current host implementation:** the USB mode is chosen automatically (direct accessory, then USB tethering, then the debugging bridge; see 8.1, "USB modes"). The direct accessory transport is implemented but has not been run on hardware yet. With the debugging bridge (adb forward) the host:
     1. locates `adb` (`PATH`, then `ANDROID_HOME` / `ANDROID_SDK_ROOT` `platform-tools`, then `%LOCALAPPDATA%\Android\Sdk\platform-tools`),
     2. picks the device (the chosen serial, or the only attached device in state `device`),
     3. runs `adb -s <serial> forward tcp:<free local port> tcp:1445` — the local port is an ephemeral one chosen by the OS, because Windows refuses to bind local `1445` (WSAEACCES / 10013),
     4. connects to `127.0.0.1:<local port>` and runs the normal TCP session over it,
     5. removes the forward (`adb forward --remove`) when the session is disconnected or lost for good; an automatic reconnect re-creates it on the same local port first.
   - The host finds attached tablets by itself and lists them under "Available devices" (see 8.1, "USB detection, routes and USB modes"); the user does not have to pick USB by hand.
   - This route needs USB debugging enabled and authorized on the device, and the client listening on `1445` (a session screen open). adb accepts the local socket before the device side is reached, so a client that is not listening shows up as an immediate close; the host reports that as a refused connection. Missing adb, no device, an unauthorized/offline device and several attached devices without a chosen serial are each reported with their own message.

2. **Wi‑Fi (optional)**
   - User opens UberDisplay on device.
   - Host connects to device IP on port `1445` (default).
   - Session starts and video renders.
   - Optional: with "Announce this device on the network" switched on (Settings → Connection or the setup guide; off by default) the device announces itself on the local network while it listens (see 8.1, "Network discovery").

### Session UX
- Fullscreen “mirror” view (separate activity) with immersive UI.
- On-screen action menu (optional) for:
  - toggling input modes,
  - sending predefined keys/commands,
  - selecting and saving crop/view presets.
- Touch/stylus gestures forwarded to host; optional “view transform” gestures when in scale mode.
- Optional "remain connected" background behavior via a foreground service.

---

## 4.1) Design System (Target)

UberDisplay should present a cohesive, premium UI across **PC** and **Android** with:
- **Primarily dark mode** by default.
- **Stylish serif + script typography** for headers, with a clean sans for UI/body text.
- **Watercolor / paper texture styling** (soft washes, torn-paper edges, subtle grain), inspired by `https://untamedheroinegame.maxmara.com/`.

### Visual references (what to emulate)
From the reference vibe (e.g., the “Untamed Heroine” card):
- Muted watercolor washes (sage/olive/stone) with layered paper textures.
- Large high-contrast serif wordmark + a smaller italic/script accent line.
- Subtle “handwritten” background text as a texture layer (low contrast, non-distracting).

### Color palette (dark-first)
- **Base**: near-black with a warm tint (charcoal/ink rather than pure #000).
- **Surface**: deep slate/graphite with slight green/brown undertones.
- **Text**: warm off-white/ivory for primary; desaturated gray-green for secondary.
- **Accent**: muted sage/olive + a warm parchment highlight.
- **Status colors**: subdued (avoid neon); use saturation + luminance for contrast.

### Typography (open fonts recommended)
Use fonts that are available and redistributable (e.g., via Google Fonts):
- **UI/body**: `Inter` (readability, dense settings screens).
- **Display serif**: `Libre Baskerville` (brand headline / titles).
- **Script accent** (sparingly): `Parisienne` or `Allura` for “signature” headings and micro-brand moments.

Rules:
- Script font is for short accents only (1–3 words), never for dense UI labels.
- Prefer serif for hero titles; use sans for controls, data tables, and settings.

### Watercolor styling guidelines
- Use watercolor as **background layers** and section dividers (not as noisy UI chrome).
- Provide 2–4 watercolor “themes” (sage, sand, midnight-blue, charcoal-wash) and reuse consistently.
- Add subtle **paper grain** + **torn edge masks** on large panels/hero sections.
- Keep controls crisp and modern (Material-like) on top of textured surfaces.

### Components (PC + Android)
- **Status chips**: pill-shaped, low-saturation, icon + label + short state (“Connected”, “Driver OK”, “Encrypting”).
- **Primary CTA**: high-contrast button with soft shadow; hover/focus states use watercolor-tinted glow.
- **Panels/cards**: blurred/translucent surfaces over watercolor backgrounds; strong typography hierarchy.
- **Forms/toggles**: consistent labeling, helper text, and validation; avoid decorative fonts in forms.

### Accessibility
- Maintain WCAG-friendly contrast for body text and critical status indicators.
- Provide a “reduced texture” toggle for readability/performance.

---

## 5) Functional Requirements

### 5.1 Connectivity
- Support both:
  - **AOAP USB transport** triggered by `android.hardware.usb.action.USB_ACCESSORY_ATTACHED` and/or polling,
  - **TCP transport** accepting incoming connections on `1445`.
- Provide connection state machine for UI:
  - No cable / waiting / waiting AOAP / ready / ready over Wi‑Fi / update required / denied / error.
- Prefer a single active client session at a time (drop or reject additional connections).

### 5.2 Video Rendering
- Render host video frames into a full-screen view.
- Decoder operates on an H.264 Annex‑B style stream (SPS/PPS detection is present).
- Must handle “no video” (e.g., width/height 0 in config) and show a hint overlay.
- Support “unsupported decoder resolution” feedback (decoder flags).
- Provide screenshot capture of the rendered GL frame to external pictures directory (capability exists in the reference; wiring/triggering is implementation-dependent).

### 5.3 Input
Bidirectional input from device to host:
- Touch:
  - multi-pointer support, normalized coordinates.
- Pen/stylus:
  - standard stylus axes (pressure/tilt/rotation) when available,
  - a “pen emulator” mode for devices without full stylus support,
  - SonarPen support via the bundled SDK (requires microphone permission).
- Keyboard:
  - map certain Android keycodes to a compact protocol representation.
- Action menu buttons can send:
  - key actions (including modifier combinations),
  - “commands” (host-defined).

#### Android gesture capabilities (Target)
The Android app must provide configurable gesture controls with clear mode separation to avoid accidental input:

- **Touch gestures (direct input mode)**
  - Single-finger: direct pointer/touch injection (default).
  - Two-finger (configurable): secondary actions such as right-click, scroll, or pan (host-side mapping).
  - Long-press: context click (optional).

- **View transform gestures (scale/navigation mode)**
  - Pinch to zoom, two-finger drag to pan, two-finger rotate (optional).
  - These gestures must map to the `Scale`/view transform control plane and never inject “clicks” unless explicitly configured.
  - Provide a visible indicator when in view-transform mode.

- **System gestures safety**
  - Avoid fighting OS navigation gestures: support edge exclusion zones and configurable “safe margins”.
  - Provide an emergency “unlock/release input” gesture or on-screen control (e.g., three-finger tap or long-press on a corner).

- **Full configurability**
  - Gestures must be configurable in Settings (enable/disable, thresholds, mapping).
  - Allow per-session overrides from the PC app (negotiated and shown to the user).

#### SonarPen support (Required)
UberDisplay must fully integrate the SonarPen SDK that is present in the reference libraries to provide pen pressure and button support on devices that lack a high-quality native stylus stack.

Functional requirements:
- **Enable/disable**
  - SonarPen can be explicitly enabled in Android Settings (stylus type).
  - When enabled, request and verify `RECORD_AUDIO` permission and guide the user if denied.
- **Connection lifecycle**
  - Detect connected/disconnected SonarPen state changes and surface a clear status indicator during sessions.
  - Handle reconnects without requiring app restarts.
- **Pressure mapping**
  - Convert SonarPen raw amplitude into normalized pressure `[0..1]` using calibration values.
  - Provide smoothing/filtering options (off/low/medium/high) tuned for low-latency drawing.
- **Calibration**
  - Provide an in-app calibration screen (min/max amplitude capture) and store values persistently.
  - Support both:
    - manual calibration (sliders + live preview), and
    - guided calibration steps (“press lightly”, “press firmly”) with visual feedback.
  - Export/import calibration as part of config portability (with explicit user consent).
- **Button support**
  - Support SonarPen button events (sound-wave-detected button and/or key-event path) and map them into the existing `Pen` flags and/or configured actions.
- **Session integration**
  - When SonarPen is enabled, pen events should prefer SonarPen pressure over emulated pressure derived from touch size.
  - Clearly label the active stylus source in-session (Native / SonarPen / Emulated).

Non-functional requirements:
- **Latency**
  - Keep audio processing overhead minimal; prioritize responsiveness over heavy filtering.
- **Privacy**
  - Audio data must be used only for pen detection/pressure and never recorded or transmitted as audio.
- **Licensing**
  - Ensure redistribution and usage complies with the SonarPen SDK license terms.

### 5.4 Action Menu & View/Crop
- Configurable on-screen button menu (up to 10 buttons).
- Each button can have tap and hold actions (key/mouse/view/command).
- View presets:
  - Set active view (select preset).
  - Reset active view (clear preset / default transform).
- Gesture “scale mode” to control transform via two touch points.

### 5.5 Background Behavior (Remain Connected)
- If enabled, allow maintaining session while app is backgrounded using a foreground service (MediaProjection permission flow referenced by implementation).
- If disabled, closing/backgrounding the app should close the session.

### 5.6 Diagnostics & Error Reporting
- Optional user-controlled diagnostics (e.g., Sentry).
- Capture breadcrumbs for trace logging when enabled.
- Avoid uploading diagnostics unless opted in.

### 5.7 No Billing / Licensing
- UberDisplay does not implement billing, receipts, or licensing flows.

---

## 6) Android App Architecture (Reference Implementation)

## 6.0) Android App Architecture (Target) — Kotlin UI + Rust Core

UberDisplay’s Android app should be as close to native as possible, using **Kotlin** for UI/platform glue and **Rust** for performance-critical logic.

### Play Store compliance (Required)
The default Android distribution must be fully compatible with Google Play requirements:
- No root required and no assumptions about privileged permissions.
- Feature gating: any sensitive capability must be behind explicit user actions, visible settings, and OS permission prompts.
- No dynamic code loading or behavior intended to bypass Android security model.
- Clear disclosures for permissions (microphone for SonarPen, network, foreground service).
- All “advanced” capabilities that require root must be **absent** from the Play build (see Magisk module below).

### Optional Root/Magisk Module (Advanced, Separate Distribution)
All “lower level access” features must be provided via an **optional Magisk module** that is:
- Installed by the user independently (out-of-band, not shipped or fetched by the Play build).
- Strictly optional: the Android app must run fully without it, with graceful degradation.
- Clearly labeled as advanced/unsupported-by-Play and disabled by default.

#### Root module goals (what “lower level access” means)
When present, the module can unlock capabilities that are not reliably achievable in a Play-compliant app:
- **Lower-latency input injection**
  - Provide a privileged input injection path that reduces latency vs accessibility-based or app-local injection.
- **Deeper USB/AOAP integration**
  - More reliable USB device/accessory handling, recovery, and potentially higher throughput I/O paths where feasible.
- **Network and scheduling tuning**
  - Optional tuning for CPU affinity/priorities, socket buffers, and power/performance modes to stabilize high FPS.
- **Display / presentation hooks (device-dependent)**
  - Optional improvements for presentation timing or display pipeline integration where available on rooted devices.

Non-goals:
- The module must not attempt to exploit third-party apps or bypass DRM protections.
- The module must not silently collect data; all telemetry remains opt-in and local by default.

#### App ↔ module interface
The Android app must detect and integrate the module via a narrow, auditable interface:
- A single local IPC mechanism (e.g., a Unix domain socket / local TCP on `127.0.0.1` / binder-style service).
- Explicit handshake with:
  - module version,
  - capabilities bitmap,
  - permissions/feature flags enabled by the user.
- The app must refuse to use the module if:
  - version is incompatible,
  - signature/fingerprint check fails (optional hardening),
  - user has not explicitly enabled “Use root module” in settings.

#### Security & UX requirements
- Provide a “Root status” panel showing:
  - module installed/not installed,
  - module version and capabilities enabled,
  - last handshake time and errors.
- Provide a safe fallback path:
  - if module disappears mid-session, continue in non-root mode or end session gracefully with a clear message.
- Config portability:
  - root-only settings must export/import cleanly but remain inactive on non-root devices.

#### Release engineering separation
- Maintain separate Android build flavors:
  - `play` (no root features, Play-compliant)
  - `oss`/`power` (may include detection UI, but still does not bundle the module)
- Distribute the Magisk module via non-Play channels (e.g., GitHub releases), with its own updater and changelog.

#### Root IPC (Draft)
Root module IPC is a local Unix socket exposed at:
- `/data/local/tmp/uberdisplay/root.sock`

Line-oriented ASCII protocol (terminated by `\n`):
- Client: `HELLO 1`
- Server: `OK 1 caps=0x00000000`
- Client: `PING`
- Server: `PONG`

Capabilities bitmask (draft):
- `0x00000001`: input injection (low-latency)
- `0x00000002`: USB/AOAP tuning helpers
- `0x00000004`: scheduler/perf tuning hooks
- `0x00000008`: display pipeline hooks

### Rust-owned components (Android)
The following must live in Rust (shared with the PC app wherever possible):
- `protocol`: packet encode/decode, framing, session IDs, capability negotiation.
- `transport`: socket/USB I/O loops, buffering, backpressure, packet pacing.
- `security`: key exchange, AEAD encryption/decryption, replay protection, key rotation.
- `net-adaptation`: congestion signals, bandwidth estimation, adaptive bitrate/FPS/resolution decisions.
- `media-pipeline-control`: jitter buffer, depacketization, frame reordering, timing, stats.
- `compression`: non-video compression (e.g., LZ4/Zstd) and optional FEC primitives.
- `config`: config schema, migration, import/export, validation.
- `telemetry`: counters and performance metrics used by the UI (without heavy allocations on hot paths).

### Kotlin-owned components (Android)
- UI (Compose or Views), settings screens, onboarding, and accessibility.
- Android permission flows and OS integrations (camera for QR pairing, microphone permission for SonarPen, etc.).
- Video decode/render integration using platform-native APIs:
  - Prefer **MediaCodec** (and SurfaceView/TextureView) for video decode.
  - Rust provides the byte stream + timing; Kotlin/NDK bridges feed MediaCodec and drive presentation.
- Input capture from Android framework (MotionEvent/KeyEvent) and forwarding into Rust for packing/encryption/transmission.
- SonarPen SDK integration (Java/Kotlin), with pressure values forwarded into Rust for normalization/filtering and packetization.

### FFI boundary
- Use a stable Rust<->Kotlin bridge (JNI + a thin C ABI layer or UniFFI-style generated bindings).
- Minimize crossings on hot paths:
  - batch frame payloads and stats updates,
  - keep per-packet processing in Rust.

### Core components
- `com.kelocube.mirrorclient.App`
  - owns singletons: `TransportListener`, `Diagnostics`.
  - tracks foreground/background lifecycle (`isActive`).
  - decides whether to run `FgService` based on session activity + preference.
- `TransportListener`
  - arbitrates between `AOAPTransportListener` and `TCPTransportListener`.
  - exposes LiveData for UI state and “session active”.
- `MirrorClient`
  - wraps a `Transport`, reads typed packets, and owns a `MirrorSession`.
- `MirrorSession`
  - orchestrates video (`YUVVideoStream`), pointer overlay (`Pointer`), input (`Input`), action menu (`ActionMenu`).
  - manages config changes and session stop/start control messages.
- `Transport` (+ `TCPTransport`, `AOAPTransport`)
  - handshake, framing, read loop, send buffer, timeouts.
- UI activities/fragments
  - `MainActivity`: connection/status UI and entry point.
  - `MirrorActivity`: immersive mirroring session activity.
  - `SettingsActivity` / `SettingsFragment`: preferences.
  - `EditActionMenuActivity`: action menu customization.
  - `CalibrateStylusActivity`: SonarPen calibration UX.
- `FgService` (+ receiver): foreground service management while connected.

### Notable Third‑Party Libraries (Observed via imports)
The reference source includes integrations with the following external libraries (this list is not an exhaustive “Gradle dependency graph”, but it covers the non-Android/AndroidX libraries directly referenced in code):

- Material Components: `com.google.android.material.*` (UI components such as sliders).
- Material Dialogs: `com.afollestad.materialdialogs.*` (dialogs throughout UI flows).
- AboutLibraries: `com.mikepenz.aboutlibraries.*` (OSS license/about screen).
- Sentry: `io.sentry.*` (error reporting + breadcrumbs when enabled).
- LZ4: `net.jpountz.lz4.*` (pointer/cursor shape decompression).
- SonarPen: `com.greenbulb.sonarpen.*` (stylus pressure via audio; calibration UX).
- IconDialog/Icon packs: `com.maltaisn.icondialog.*`, `com.maltaisn.iconpack.defaultpack.*` (action menu icon picking).
- DragListView: `com.woxthebox.draglistview.*` (drag/drop ordering for action menu buttons).
- Preference widgets: `de.mrapp.android.preference.*` (custom preference components in Settings UI).

### Permissions and features
From the manifest (reference app):
- Network: `INTERNET`, `ACCESS_WIFI_STATE`, `ACCESS_NETWORK_STATE`.
- Audio: `RECORD_AUDIO` (needed for SonarPen).
- Foreground service: `FOREGROUND_SERVICE_MEDIA_PROJECTION`.
- GL ES 2.0 feature required.

---

## 6.1) PC App Architecture (Target) — Tauri (Rust) + Next.js

### Purpose
The PC app implements the “host-side” responsibilities that are not present in the Android client code:
- create/select a render target (preferably a virtual monitor on Windows),
- capture frames, encode video, stream frames to Android,
- receive and inject input into the OS/apps,
- provide a UI for setup, pairing/security, and session controls.

Additionally, the PC app must be able to act as a **receiver/client** so that **another PC can be used as a display** (PC-to-PC mode). This means the desktop app supports both roles:
- **Host mode**: capture + transmit.
- **Receiver mode**: receive + decode + present (fullscreen window or render into a virtual display), and optionally forward local input back to the host.

### High-Performance Transport + Media Pipeline (Target)
UberDisplay targets very high throughput and low latency over both USB and Wi‑Fi. The system must support multiple codecs and adaptive algorithms, and expose them as configurable options on both Android and PC.

#### Encryption and authentication (required)
UberDisplay must support secure sessions over both Wi‑Fi and USB, with configurable crypto modes:

- **Symmetric (shared-key) mode**
  - Use a modern AEAD cipher (e.g., **AES-256-GCM** or **ChaCha20-Poly1305**).
  - Key material sources:
    - **PSK**: user-provided pre-shared key (manual entry, QR, or copied token).
    - **Derived shared key**: produced by a pairing/handshake flow and stored locally.
  - Nonces must be unique per key; include replay protection (sequence numbers).

- **Asymmetric (public-key) mode**
  - Use authenticated key exchange to derive a session key, then encrypt all traffic with AEAD.
  - Supported options:
    - **Ephemeral ECDH (X25519)** with optional identity authentication.
    - Optional **certificate-based** identity (advanced/enterprise).
  - Authentication options:
    - “Trust-on-first-use” (TOFU) with device fingerprint confirmation.
    - PIN/QR-based pairing that pins a public key.

- **No-encryption mode (debug only)**
  - Allowed only behind an explicit debug flag with clear warnings.

Encryption requirements:
- Apply to **all transports** (Wi‑Fi TCP/QUIC and USB).
- Cover **video + input + control** messages (no “plaintext control channel”).
- Be **hardware-accelerated where available** (AES-GCM) but support ChaCha20-Poly1305 for devices without AES acceleration.

Configuration requirements (both Android + PC):
- crypto mode: `off (debug)` / `psk` / `public-key`
- cipher selection: `aes-gcm` / `chacha20-poly1305` (auto + manual override)
- pairing method: `pin` / `qr` / `manual key` / `tofu`
- key rotation policy (time-based or bytes-based) for long sessions

#### Transport options (recommended)
- **USB (primary)**:
  - Use **bulk transfers** with large, pipelined reads/writes and minimal copying.
  - Prefer a transport design that supports backpressure and avoids head-of-line blocking in the app layer.
- **Wi‑Fi (secondary)**:
  - Provide two modes:
    - **Low-latency UDP/QUIC mode** (preferred where available): application-level pacing + congestion control, optional FEC.
    - **TCP mode** (compatibility fallback): simpler but can suffer head-of-line blocking under loss.

#### Video codecs (best-effort priority order)
The PC app should select the best available codec based on hardware support (PC encoder + Android decoder), then fall back:
- **HEVC (H.265)**: best quality/bitrate on many modern GPUs + Android devices.
- **AV1**: excellent compression when both sides have hardware support; otherwise avoid for latency/CPU reasons.
- **AVC (H.264)**: widest compatibility; good low-latency baseline.
- **VP9**: last-resort fallback where H.264 is constrained or unavailable.

Low-latency encoder settings (guidelines):
- Disable B-frames (or use “low-delay” GOP structure).
- Prefer CBR/VBR with tight VBV (small buffer) and short keyframe interval.
- Support intra refresh (where available) to avoid full IDR spikes.

#### Compression (non-video payloads)
Compression is mandatory for large non-video assets and optional for other payloads:
- **Pointer/cursor shape**: LZ4 (already used in the reference client) or Zstd (optional) depending on CPU budget.
- **Config/metadata**: Zstd (optional) when beneficial.

#### Adaptive algorithms (required)
The system must implement adaptive strategies that can react in-session:
- **Adaptive bitrate**: target a latency budget by adjusting bitrate based on RTT, loss (Wi‑Fi), decoder queue depth, and frame pacing.
- **Adaptive resolution scaling**: step down/up resolution based on sustained bandwidth/decoder performance.
- **Adaptive framerate**: reduce FPS first under constraint to preserve interactivity, then reduce resolution/bitrate as needed.
- **Keyframe strategy**: request or schedule IDR/intra-refresh on major parameter changes or after packet loss recovery (Wi‑Fi).

#### Full configurability (both sides)
Both Android and PC apps must expose:
- codec selection (auto + manual override),
- bitrate (auto + manual cap),
- framerate target and caps,
- resolution mode (native/scale, explicit modes),
- transport mode (USB / Wi‑Fi TCP / Wi‑Fi QUIC/UDP),
- latency vs quality presets (e.g., “Gaming”, “Balanced”, “Quality”),
- advanced toggles (FEC on/off, keyframe interval, intra refresh, packet pacing).

Configuration must be:
- **negotiated** at session start (capability exchange),
- **changeable live** (mid-session reconfigure) where feasible,
- **observable** (UI shows effective values, not only requested values).

### Desktop App Requirements (Additional)
The desktop app must provide the following product-level controls and tooling:

- **Update mechanism**
  - In-app update checking and applying updates for the PC app (Tauri updater or equivalent).
  - Show current version, update channel (stable/beta), last check time, and update status.

- **Connectivity**
- **Connect via Wi‑Fi**: manual IP:port entry and saved profiles.
  - Provide connect/disconnect and reconnect controls with clear state feedback.
  - Pairing/security is recommended for Wi‑Fi (PIN/token) even if initial MVP is “trusted LAN”.
  - **Auto-find + auto-pair (optional)**
    - Discovery: PC app can automatically find nearby Android clients on the local network (mDNS/Bonjour and/or UDP broadcast discovery).
    - Auto-pair: PC app can complete pairing with minimal user steps:
      - “one-click pair” for devices advertising a short-lived pairing window/token,
      - or “pair with confirmation” requiring the user to confirm a matching code on Android and PC.
    - Discovery and auto-pair must be user-controllable (enable/disable) and should default to **safe** behavior (no silent trust of unknown devices).
    - For secured deployments, allow “auto-connect only to previously paired devices”.

- **AOAP / USB options (feature-gated)**
  - **Enable/disable AOAP** support in the PC app (global toggle).
  - AOAP may be Windows-only initially; UI must reflect availability per platform.

- **ADB options (feature-gated)**
  - **Enable/disable ADB** integration in the PC app (global toggle).
  - When enabled, optionally:
    - detect connected devices,
    - assist with USB debugging prerequisites,
    - use ADB as a helper for setup/diagnostics (not as a required runtime dependency unless explicitly chosen).
  - Choosing the **USB (adb)** transport for a session is such an explicit choice: the session then runs over `adb forward` (see Primary flows).

- **Android hotspot helper**
  - **Automatic Wi‑Fi IP** option when the Android device is acting as a hotspot / tethering endpoint.
  - The PC app should attempt to infer the Android device IP and/or provide a one-click “detect device IP” workflow (with fallbacks and clear instructions if OS blocks enumeration).

- **Wi‑Fi pairing via QR code (Android -> PC)**
  - Android app can display a pairing QR code that the PC app can scan (using the PC’s camera) to bootstrap a secure connection.
  - QR payload must support:
    - device IP (and optional hostname),
    - port(s) and preferred transport (`tcp`, `quic/udp`),
    - protocol version / required minimum version,
    - cryptographic bootstrap data:
      - PSK token *or* public-key fingerprint for pinning (depending on security mode),
      - optional short-lived pairing nonce/expiry to prevent replay.
  - PC app must provide:
    - “Scan QR” flow,
    - fallback manual entry,
    - clear confirmation UI showing the device identity/fingerprint before connecting (unless explicitly configured to auto-accept).

- **Windows pen stack option**
  - **WinTab driver option**: allow choosing between pen injection paths (e.g., WinTab vs Windows Ink / pointer injection), where supported.
  - Surface a capability check and explain tradeoffs (compatibility vs latency/precision).

- **Driver + general status controls**
  - Dedicated “Status” area with:
    - virtual display driver installed/healthy status,
    - virtual display instance present/active status,
    - capture pipeline status (capturing/idle/error),
    - encoder status (hardware/software, selected codec),
    - transport status (connected, RTT, throughput),
    - input injection status (enabled/blocked by OS permissions).

- **Remote input permissions (host)**
  - The host has a master switch plus one switch each for **keyboard**, **touch** and **pen** injection. They are saved on the host (`input_settings.json` in the app data folder) and the three per-input switches default to **off**: nothing a client sends is injected until the user turns the matching switch on.
  - A paired device's own input permissions can only narrow these (effective permission = host switch AND device permission).
  - The switches apply when a session connects and take effect immediately on a running session. Turning one off releases what that input still holds: held keys for keyboard, contacts for touch, the pen for pen.
  - Injection failures (for example `SendInput` blocked by an elevated or secure-desktop window, or the synthetic pointer device being refused) are shown in the host UI next to the switches and on the status card, and written to the host log. The shown error is the latest of the current connection.

- **Labels, validation, and checks**
  - Clear labels for each feature toggle and dependency.
  - Preflight checks before “Start session” (driver present, permissions, selected monitor, reachable IP).
  - Human-readable error messages and suggested fixes (not just codes).

- **Debugging options**
  - Enable/disable verbose logging.
  - Export logs (and optionally a sanitized “support bundle” that includes config + recent logs).
  - Optional protocol tracing (packet headers/lengths; never record sensitive payloads by default).
  - Developer tools panel (feature flags, simulated disconnects, encoder fallback toggle) guarded behind an “advanced/debug” switch.

- **Config portability (PC + Android)**
  - Both apps must support **exportable/importable configurations**:
    - export to a single file (JSON by default; optionally YAML/TOML),
    - import with validation, migration, and safe defaults,
    - allow “partial import” (only networking, only video, only input mappings, etc.).
  - Configuration must include:
    - transport/security settings (without leaking secrets by default),
    - codec/bitrate/FPS/resolution presets,
    - device profiles and pairing records (exportable with explicit user consent),
    - UI/theme preferences,
    - action menu mappings and shortcuts.
  - Provide a “share config” flow:
    - Android: share sheet export + QR for small configs.
    - PC: save/export + copy-to-clipboard.

- **Autoprovisioning & scripting**
  - PC app must offer a **headless/CLI** interface for automation:
    - install/check virtual display driver (Windows),
    - create/remove virtual display,
    - apply a config file,
    - start/stop a session,
    - list paired devices and connect by name.
  - Support “autoprovision scripts”:
    - single command to set up driver + config + pairing in a repeatable way.
  - Android must support a limited automation surface where feasible:
    - deep links / intents to apply/import config and open pairing screen,
    - optionally a local HTTP endpoint in debug builds only.

- **Packaging and distribution (PC app)**
  - Provide official packages for:
    - **Windows**: `winget` + `scoop` (with a stable release channel).
    - **macOS**: `brew` cask.
  - Packaging must support:
    - silent install flags (where platform allows),
    - versioned upgrades and clean uninstalls,
    - post-install verification (driver status on Windows, app permissions guidance on macOS).

- **Host settings and notices (implemented)**
  - **Input mode** is chosen as kinds with a multi-select (Touch, Pen, Keyboard, Mouse and touchpad, Macros) on the Display view and as a device's own override (`StreamOverrides.inputMode`, null follows the host). It is stored as text, the kinds joined with " + " in that order ("Touch + Pen", the default, is unchanged); older spellings ("touch+pen", "All", "Pen only") are rewritten to that form when read (`input_mode.rs`, `lib/inputMode.ts`); nothing chosen is "None". The value is not sent to devices by this build.
  - **Codec** defaults to "Automatic (best available)": the host passes no preference and negotiation picks the best codec both sides support. A chosen codec is still honoured when both support it. Existing settings files keep their codec.
  - **Notices**: every explanatory or status banner is the shared `Notice` component. It can be closed (×); the closing is stored per notice and per state it describes, so it comes back when that state changes, and purely explanatory notices also offer "Don't show again". A closed notice leaves a one-line chip that opens it again. Settings has "Show dismissed notices again". Failures of an action are not notices: they stay in place until retried or closed, and error toasts are never hidden by a timer.
  - **Pairing**: forgetting a device also deletes its pair key, unless another saved entry is the same device; "Remove pairing" on the device page (`remove_device_pairing`) deletes the key and keeps the device.

### Backend (Rust)
Recommended Rust modules/crates:
- `protocol`: implements handshake + packet encode/decode (mirror the spec’s DataTypes).
- `transport`: Wi‑Fi TCP connection management, discovery/pairing, reconnect logic.
- `capture`: platform capture abstraction (Windows first; others behind feature flags).
- `encode`: encoder abstraction (hardware-first, with software fallback).
- `input`: OS input injection (keyboard/mouse/stylus where possible).
- `virtual_display`: Windows-only integration layer for the driver component.
- `update`: update checking/applying, channel selection, and rollback-safe UX.
- `receive`: receiver pipeline (network receive, jitter buffering, decode, presentation, stats).

### Frontend (Next.js)
Screens:
- setup wizard (driver install status, permissions, pairing),
- connect screen (device IP, connect/disconnect, status),
- session config (resolution/FPS/quality/orientation),
- advanced (security, logs export).

---

## 6.2) Windows Virtual Display Driver (Target, Separate Component)

### Goal
Provide a virtual monitor so Windows and apps can render to a simulated screen even without a physical display connected.

### Baseline
Use an open-source virtual display driver similar to:
- `https://github.com/VirtualDrivers/Virtual-Display-Driver`

### Integration contract (PC app ↔ driver)
The PC app should be able to:
- install/uninstall (or guide installation),
- create/remove one or more virtual display instances,
- set/query supported display modes (resolution, refresh rate, orientation) per display,
- detect whether the virtual display is present and active.

Note: Driver build/signing/distribution is its own concern and must be handled separately from the Tauri app.

---

## 6.3) Monorepo Layout (Target)

This repository should be split so Android and PC are cleanly separated, with shared artifacts for protocol correctness:

- `android/`
  - Android client app (new UberDisplay client implementation)
- `pc/`
  - Tauri app (Rust backend + Next.js UI)
  - `pc/src-tauri/` (Rust)
  - `pc/app/` or `pc/ui/` (Next.js)
- `driver/`
  - `driver/windows/` (virtual display driver project; may be a submodule or fork)
- `shared/`
  - `shared/protocol/` (Rust crate for the wire protocol + test vectors)
  - `shared/core/` (Rust crates for transport, security, adaptation, stats; used by PC + Android)
  - `shared/spec/` (spec docs, diagrams, binary fixtures)

If the Android app is not Rust-based, share protocol correctness via fixtures (golden packets, capture logs) and keep the Rust `shared/protocol` crate as the source of truth for the PC app.

---

## 7) Transport & Wire Protocol Specification

### 7.1 Handshake
After opening the underlying byte stream:
- Client reads and validates:
  - `HANDSHAKE_BASE = "KELOCUBE_MIRR_"`
  - `HANDSHAKE_VERSION_LENGTH = 3`
  - Host sends: `KELOCUBE_MIRR_###\0` where `###` is ASCII decimal, zero-padded, and `\0` is a single null byte.
- Supported host versions (client-side reference): `{4, 3}` with preferred/latest `4`.
- Version rules:
  - If host version > client preferred => **client too old** (update client).
  - If host version < preferred and not in supported list => **host too old** (update host).
- After handshake, client sets **Little Endian** byte order for all buffers and payload parsing.

### 7.2 Framing: stream multiplexing (Host -> Client)
Host-to-client data is chunked into “streams” (buffers) to support large payloads:

Each chunk begins with:
- `stream_id` (`u8`)
- `chunk_len` (`u16le`)
- `chunk_bytes[chunk_len]`

The client appends chunk bytes into a per-stream accumulator buffer.

Within each stream accumulator, packets are delimited as:
- `packet_len` (`u32le`)
- `packet_bytes[packet_len]`

`packet_bytes` begins with a `data_type` byte (see below), followed by the type-specific payload.

Reference buffer sizes:
- Stream 0 buffer: `100_000` bytes.
- Stream 1 buffer: `10_000_000` bytes.

As implemented:
- The Windows host sends every packet, video included, on stream `0`, and splits a packet larger than `65535` bytes across consecutive chunks. A keyframe is routinely several chunks long, so the client must not bound its stream-0 accumulator below the largest frame it is prepared to decode.
- The Android client wraps its own packets the same way (stream `0` chunks around `packet_len` + `packet_bytes`), and the host reads them that way; the bare framing in 7.3 is the reference behaviour, not what either side sends today.

### 7.3 Framing: Client -> Host
Client-to-host packets are written into a single send buffer and emitted as:
- `packet_len` (`u32le`)
- `packet_bytes[packet_len]`

Reference maximum outgoing chunk:
- `packet_len + 4 <= 10_000` (so `packet_len <= 9996`).

### 7.3.1 USB modes on the device and the accessory link

**Automatic (the default).** The device makes every USB path usable at once: it accepts a direct accessory link when a PC opens one, and its TCP listener stays reachable for the debugging bridge (`adb forward`) and for a USB tether interface when one is up. The first link wins; a second is refused. When more than one is possible the order is direct accessory, then USB tethering, then the debugging bridge: the accessory link needs no debugging and no network setup, tethering is a real network link over the cable, and the bridge depends on USB debugging and on adb on the PC. The three explicit modes below remain as manual choices; an install that predates Automatic keeps the debugging bridge.
On the device "USB" is one of three modes (setting `connection_usb_mode`, shown on Home under the Wi‑Fi/USB choice and in Settings → Connection, where it is enabled only while USB is chosen):

- `adb` — **USB debugging bridge.** The host reaches the device's TCP listener through `adb forward`; the connection arrives on loopback. Needs USB debugging.
- `accessory` — **Direct USB accessory.** The host switches the device into Android Open Accessory mode (manufacturer `UberDisplay`, model `AOAP`; the device's filter names no version) and both sides read and write the accessory's bulk endpoints. No USB debugging and no network. Android delivers the attach to an activity of the app, which is what grants it the accessory; the app also looks for an attached accessory whenever a screen comes to the front.
- `tether` — **USB tethering.** The cable carries a network link (RNDIS/NCM) and the ordinary TCP transport is used over it. The app cannot switch tethering on; it opens the system screen, detects the tether interface (name `rndis*`, `ncm*` or `usb*`, up, with an IPv4 address) and shows that address and its port for the host to dial. A connection that arrives on that interface is accepted whatever "listen on" says and counts as the PC on the cable for the "one PC only" rule.

The TCP listener runs in all three modes. Only one host is served at a time across transports; the first link wins. A second host on TCP is closed without anything being sent to it; on the accessory link it is answered with a goodbye (below).

**Accessory session start.** The accessory is a byte stream with no connect or disconnect of its own, and it can hold bytes of a host that went away. So every session on it starts with:
1. Host: ASCII `UDAC`, `u8` version `1`, 16 nonce bytes.
2. Device: discards everything it reads until it has seen that (at any offset), then answers ASCII `UDAK` followed by the same 16 bytes.
3. Host: `KELOCUBE_MIRR_###\0`, and from there the handshake and framing of 7.1–7.3, unchanged. A start that is not followed by the hello line within 3 s is dropped and the device looks for the next `UDAC`, also inside the bytes it had read as the hello.

The host should ignore a `UDAK` whose nonce is not its own and repeat `UDAC` when no matching answer comes.

**Accessory heartbeat and goodbye.** These follow `pc/usb-accessory/PROTOCOL.md` section 4, which is the authority for the accessory link. Control messages are chunks on stream id `0xFF`, one message per chunk, selected by the first body byte: `01` heartbeat (`FF 01 00 01`), `02` bye (`FF 02 00 02 rr` with a reason byte, or `FF 01 00 02` meaning reason `00`). Further body bytes and unknown first bytes are ignored. A side that has written nothing for 1,000 ms writes a heartbeat; a side that has received no byte for 5,000 ms ends the session. A bye ends the session, not the link: the device goes back to waiting for a preamble and keeps the accessory open. A chunk header with a `stream_id` other than `0`, `1` or `0xFF` also ends the session (framing lost, for example a new `UDAC` in the middle of a session). The device sends a bye when it ends a session itself (listening stopped, silence, lost framing, or another transport already has a host) and not in answer to the host's. The device reads the reason byte but does not act on it, and its own bye is always the form without a reason (it does not yet send reason `04` after silence or `03` after a framing error).

**Accessory I/O rules (device).** Every read of the accessory asks for 16 KiB, because a shorter read returns the start of a USB transfer and loses the rest. The reading thread is never waited for: a read cannot be interrupted and may not return when the accessory is closed. Writes go through one thread with a bounded queue; a write stuck for 3 s, or a queue that stays full that long, closes the link. No write ends on a multiple of 512 bytes (the last byte is sent as its own transfer), so the host's read never waits for a zero-length packet.

### 7.4 Data Types
The client recognizes these `data_type` IDs:

| Name | ID | Typical direction | Purpose |
|---|---:|---|---|
| `State` | 0 | Host -> Client | Host state/notifications (details host-defined). |
| `Configure` | 1 | Host -> Client | Configure/renegotiate session (resolution, encoder id). |
| `Stop` | 2 | Client -> Host | Stop session. |
| `Frame` | 3 | Host -> Client | Video frame payload. |
| `FrameDone` | 4 | Client -> Host | Frame processed/ready ack. |
| `PointerMove` | 5 | Host -> Client | Pointer (cursor) position updates. |
| `PointerShape` | 6 | Host -> Client | Pointer shape image update. |
| `TakeScreenshot` | 7 | Host -> Client | Request client screenshot (implementation-dependent). |
| `Touch` | 8 | Client -> Host | Touch pointer events. |
| `Pen` | 9 | Client -> Host | Stylus/pen events. |
| `Unlock` | 10 | Reserved | Not used by UberDisplay (no billing/licensing). |
| `Scale` | 11 | Both | View transform / crop / scale gestures & updates. |
| `InputConfig` | 12 | Client -> Host | Input configuration (e.g., button function). |
| `InputKey` | 13 | Client -> Host | Action menu key events / mapped actions. |
| `Error` | 14 | Host -> Client | Host-reported error/warning. |
| `Keyboard` | 15 | Client -> Host | Keyboard key down/up events. |
| `Command` | 16 | Client -> Host | Host-defined "command" invocations. |
| `Capabilities` | 17 | Both | Codec + feature capability negotiation (vNext). |
| `DeviceInfo` | 18 | Client -> Host | Who the device is: stable id, friendly name, model, app version, capabilities. |
| `SetName` | 19 | Host -> Client | The host gives the device a friendly name. |
| `ProfileOffer` | 20 | Client -> Host | The device offers its profile (version, timestamp, size, checksum). |
| `ProfileChunk` | 21 | Both | A piece of a profile being transferred. |
| `ProfilePush` | 22 | Host -> Client | The host sends the stored profile (header; chunks follow). |
| `ProfileAck` | 23 | Both | Answer to an offer, a push or a request. |
| `ProfileRequest` | 24 | Host -> Client | "Send me a `ProfileOffer` now." |
| `DisplayCaps` | 25 | Client -> Host | What the device's screen and video decoders can do: current and maximum mode, mode list, density, HDR, per-codec decoder limits. |
| `HostInfo` | 26 | Host -> Client | Who the PC is: stable id, computer name, app version. Sent on every link so the device can show and remember the PC by name. |
| `MouseEvent` | 27 | Client -> Host | Relative mouse / touchpad input from the device's Touchpad mode: button state, motion, vertical and horizontal wheel. |
| `HostAction` | 28 | Client -> Host | A press, release or hold-repeat of a macro pad button that is defined on the PC. Carries only the button's id. |
| `HostActionResult` | 29 | Host -> Client | How a `HostAction` went (ok, unknown id, not allowed, failed, busy) with a short message, or a change of the page of PC-defined buttons to show. |
| `TextInput` | 30 | Client -> Host | Characters to type as they are, whatever keyboard layout the PC uses (the on-screen keyboard's "Type the characters shown"). 28 and 29 are host actions. |

Unknown data types are ignored by both sides. That is what makes 18–26 backward compatible: an older tablet drops what it does not know, and an older host drops `DeviceInfo`.

### 7.5 Payload formats (as implemented by the client)

Unless otherwise stated, all integers are **Little Endian**.

#### `Configure` (Host -> Client)
Payload is parsed into:
- `width` (`i32`)
- `height` (`i32`)
- `hWidth` (`i32`) — host surface width (for pointer transforms)
- `hHeight` (`i32`) — host surface height
- `encoderId` (`i32`) — identifier echoed back in `FrameDone`
- **Optional v2 extension** (if payload length allows):
  - `codecId` (`u8`)
  - `codecProfile` (`u8`)
  - `codecLevel` (`u8`)
  - `codecFlags` (`u8`) — reserved (0 for now)

Codec IDs (host-selected):
- `1` = H.264
- `2` = H.265 / HEVC
- `3` = AV1
- `4` = VP9
- `5` = H.266 (reserved; negotiate only if both sides advertise support)
- `6` = EVC (MPEG-5 Part 1, e.g., xevd/xeve)
- `7` = MPEG-5 LCEVC (Part 2)

Notes:
- If `width == 0`, the client may tear down video output and show a “no video” hint.
- The on-device decoder is configured with `(width, height)`.
- The host sends `Configure` when the connection is set up and again at the start of every stream, immediately before that stream's first `Frame`. The second one carries the size the encoder really uses (`width`/`height` rounded down to even) and the pixel size of the captured display in `hWidth`/`hHeight`.
- The host picks `width` x `height` from the captured display, the device's screen size and a scaling mode (host default, overridable per device):
  - **Fit** (default): the frame has the captured display's proportions, as large as fits inside the device's screen, not larger than the display unless "allow upscaling" is on, both sides even. The device shows it with bars where its screen has another shape (1920x1080 on a 2800x1752 device: frame 1920x1080, shown as 2800x1575, bars top and bottom).
  - **Stretch**: the frame has the device's screen size and the whole display is squeezed into it. Distorts the picture; never a default.
  - **Fill** (frame of the device's shape, display cropped centrally) and **1:1** (display pixels unscaled, cropped or bordered) are stored and offered, and run as Fit until the stream layer can capture a part of a display (it needs a source crop rectangle in display pixels and, for 1:1 with a display smaller than the frame, a destination rectangle with a border).
  - A stream size set by hand for a device is used as it is, whatever the mode.
- Touch and pen positions always land on the display the stream captures (the device's own display, else the session's, else the primary one; a display that is no longer attached falls back in that order). The host maps them as follows:
  - a device that sets `CAP_FLAG_PICTURE_RECT` sends positions relative to its picture, and the host maps them straight through the part of the display the frame shows (all of it for Fit and Stretch);
  - a device that does not sends positions across its whole screen. The host then works out where the picture sits (the frame shown as large as fits the device's reported screen size — `DisplayCaps` current size, else `DeviceInfo` screen size — centred), maps positions from that rectangle and ignores touches that start in the bars; a contact dragged off the picture is held at its edge. This is only right while the reported screen size is the device's picture area in the orientation in use, so such a device must send `DisplayCaps` again when that size or orientation changes.
- On Windows the host hands positions to `InjectSyntheticPointerInput` relative to the top-left corner of the virtual screen (`SM_XVIRTUALSCREEN`, `SM_YVIRTUALSCREEN`), not in desktop coordinates; the two differ whenever a display is left of or above the primary one.

#### `Frame` (Host -> Client)
Client behavior:
- Skips **one additional byte** after `data_type` (an extra per-frame header byte).
- If `frame_meta` bit 7 is set, skips an additional 8-byte timestamp (little-endian, 100ns units).
- The remainder is passed to the decoder as codec stream bytes indicated by `codecId` from `Configure` (H.264 fallback if absent).

Payload layout (inferred from reads):
- `frame_meta` (`u8`) — host-defined flags:
  - bit 0 (`0x01`): the payload is a keyframe (clients may ignore it)
  - bit 7 (`0x80`): `timestamp_100ns` follows
- `timestamp_100ns` (`u64`, optional when `frame_meta & 0x80 != 0`)
- `h264_bytes[...]`

Host behaviour (Windows):
- One `Frame` is exactly one access unit in Annex B form (start codes), H.264 High profile or H.265 Main, no B-frames, encoder in low-latency mode (one picture in, one access unit out).
- The decoder gets no out-of-band codec data. Every keyframe therefore carries its parameter sets in the same payload (SPS + PPS, plus VPS for H.265), and the first `Frame` after a `Configure` is always such a keyframe. The host never sends a `Frame` without real encoded data.
- Keyframes are sent at the start of a stream, when the client asks (`Command` 1), and periodically: every `keyframeInterval` frames but at most once a second. The periodic one is what lets a decoder that was recreated (new surface) recover when the client cannot ask.
- `timestamp_100ns` is the capture time since the stream started; it increases strictly from frame to frame.
- Pacing: a frame is sent when the captured display changes, at most `fps` times a second, where `fps` = the host's refresh cap setting (default 120, maximum 240) clamped to the display's refresh rate. After the last change the host repeats the unchanged picture twice at the frame interval and then every 200 ms, because the client only releases a decoded picture once the next access unit is queued.
- Bitrate follows picture size, frame rate and the quality setting (about 0.02–0.08 bit per pixel and frame, frames above 60 per second counted half, clamped to 1–80 Mbit/s; 30 % less for H.265).
- The mouse pointer is drawn into the picture by the host; `PointerMove`/`PointerShape` are not sent.

#### `FrameDone` (Client -> Host)
- `encoderId` (`i32`)
- Sent once for every `Frame` received. The host counts it for diagnostics only; it does not wait for it before sending the next frame (flow control is TCP's).

#### `PointerMove` (Host -> Client)
- `x` (`i16`)
- `y` (`i16`)

#### `PointerShape` (Host -> Client)
- `width` (`i16`)
- `height` (`i16`)
- `hotSpotX` (`i16`)
- `hotSpotY` (`i16`)
- `lz4_rgba_bytes[...]` — LZ4-compressed RGBA image data intended to decompress to `width * height * 4` bytes.

#### `Touch` (Client -> Host)
Layout:
- `count` (`u8`)
- `points[count]` where each point is 8 bytes:
  - `pointerId` (`u8`)
  - `down` (`u8`) — `1` pressed/contact, `0` released for the up pointer
  - `x` (`i16`) — `0..=32767`, left to right edge of the target display
  - `y` (`i16`) — `0..=32767`, top to bottom edge of the target display
  - `size` (`i16`) — normalized size scaled by 32767

Notes:
- For ACTION_DOWN/ACTION_UP, `count` is `1` and only the action index is serialized.
- For move/pointer changes, `count` is `pointerCount` and all pointers are serialized.
- On cancel, every pointer is serialized with `down` = `0`.
- Positions are relative to the picture rectangle as the client displays it, not to the client's screen (the client announces this with `Capabilities` flag bit 3, `0x8`, in its own flags). A contact that starts outside the picture (on the bars) is not sent at all, including its release; a contact that started on the picture and moves off it stays on the wire, clamped to the picture's edge.
- Host tracks each pointer and injects the contacts (up to 10) with the Windows synthetic pointer API onto the session's target display (primary monitor by default), subject to the touch input permission; out-of-range values are clamped.
- Host lifts any contacts still down when the client disconnects or the permission is revoked.
- The touch permission is off by default on the host (see Remote input permissions).

#### `Pen` (Client -> Host)
Fixed 11 bytes:
- `flags` (`u8`)
  - bit 0 (`0x01`): tip in contact
  - bit 1 (`0x02`): in range/hovering (may be set together with bit 0; neither set means the pen left range)
  - bit 2 (`0x04`): primary barrel button held
  - bit 3 (`0x08`): eraser end (inverted pen)
  - bit 4 (`0x10`): secondary button held
- `x` (`i16`) — `0..=32767`, left to right edge of the target display
- `y` (`i16`) — `0..=32767`, top to bottom edge of the target display
- `pressure` (`i16`) — `0..=32767`; host scales it to Windows `0..=1024`
- `rotation` (`i16`) — azimuth (stylus axis 8), `-32767..=32767` = -180..180 degrees; `0` = tip pointing toward the top of the screen, positive clockwise; `0` when emulated
- `tilt` (`i16`) — (stylus axis 25) `0..=32767` = 0..90 degrees away from perpendicular to the screen; `0` = no tilt reported, also when emulated

Notes:
- In “emulated” mode, pressure is derived from touch size or SonarPen amplitude calibration.
- Host injects the pen with the Windows synthetic pointer API onto the session's target display (primary monitor by default), subject to the pen input permission. `tilt`/`rotation` become `tiltX = atan2(-sin(rotation)·sin(tilt), cos(tilt))`, `tiltY = atan2(cos(rotation)·sin(tilt), cos(tilt))`; the barrel button maps to `PEN_FLAG_BARREL`, the eraser end to `PEN_FLAG_INVERTED` (plus `PEN_FLAG_ERASER` in contact) and the secondary button to `PEN_FLAG_ERASER`.
- Positions are relative to the picture rectangle as the client displays it, not to the client's screen (`Capabilities` flag bit 3, `0x8`, in the client's flags); the client's pen margin settings then use only the centre of that rectangle. A stroke that starts outside the picture is not sent; a stroke in progress is clamped to the picture's edge. A pen that hovers off the picture is reported once as out of range (flags `0`) and then not sent until it is back over the picture.
- Host lifts the pen and takes it out of range when the client disconnects or the permission is revoked.
- The pen permission is off by default on the host (see Remote input permissions).
- The client's side-button assignments (Pen settings) use only the existing packets: "barrel" and "eraser" set bits 2 and 3 while the button is held; a modifier assignment sends `Keyboard` down/up around the stroke; "pan or scroll" takes the pen out of range and sends the stroke as a single `Touch` contact with `pointerId` 31; the "right-click" action sends an in-range sample with bit 2, a contact sample with bits 0-2 at half pressure, and about 40 ms later the release, all at the pen's position; "switch between pen and eraser" sets bit 3 on every sample after one out-of-range sample.

#### `Scale` (Both)
The `Scale` data type is **multi-form**, keyed by a leading signed byte (`i8`):

Client -> Host forms (9 bytes total):
1) **Gesture state** (sent during “scale mode”)
   - `mode` (`i8`): `0..2` = number of pointers, `-2` = cancel
   - `p0x` (`i16`) packed coord
   - `p0y` (`i16`) packed coord
   - `p1x` (`i16`) packed coord
   - `p1y` (`i16`) packed coord

2) **Set crop** (sent when selecting/saving a crop)
   - `mode` (`i8`): `-1`
   - `x` (`i16`) packed crop x
   - `y` (`i16`) packed crop y
   - `a` (`i16`) packed crop scale factor
   - `t` (`i16`) packed crop rotation factor

Host -> Client form (9 bytes total):
- `x` (`i16`)
- `y` (`i16`)
- `a` (`i16`)
- `t` (`i16`)
- `target` (`u8`) — nonzero indicates “save” target vs “preview” (drives different UI behavior).

“Packed coord” uses a short mapping of a float in [0..1] to an `i16` range:
- `packed = -32768 + round(x * 65535)` (reference behavior)

#### `InputConfig` (Client -> Host)
- `buttonFunction` (`i32`) — a packed action id used by the host to interpret a device “button”.

#### `InputKey` (Client -> Host)
Sent by the action menu to represent a key/action press originating from a specific menu button:
- `down` (`u8`) — 1 down, 0 up
- `buttonIndex` (`u8`) — index of action menu button
- `action` (`i32`) — packed action id (includes key/mouse/command type and modifiers)

#### `Keyboard` (Client -> Host)
- `down` (`u8`) — 1 down, 0 up, 2 keep-alive ("this key is still held"; only to a host whose `Capabilities` flags have bit 6, `0x40`, see below)
- `keyIndex` (`i32`) — Android `KeyEvent` keycode (e.g. `KEYCODE_A` = 29, `KEYCODE_ENTER` = 66)
- Host maps the keycode to a Windows scan code and injects it with `SendInput`, subject to the keyboard input permission; unmapped keycodes are ignored.
- Host releases any keys still held when the client disconnects or the permission is revoked.
- **No key stays held (implemented on both sides).** Every key-down gets exactly one key-up.
  - Host: it keeps, per device, the keys it holds down for it, with the scan code each went down with (the key-up is sent with that same scan code, whatever happened to the layout in between). It releases all of a device's keys when the link closes, when the device disconnects or connects again, when the keyboard permission is switched off for it, when the session is stopped and when the host app exits. A key-up for a key the host does not hold for that device is ignored (nothing is injected). A repeated key-down of a held key is injected (Windows auto-repeat) but the key is still released once.
  - Host key watchdog: a key a device has held for longer than `keyReleaseAfterMs` (host input setting, default 10 000 ms, 1 000 to 600 000, 0 turns it off; modifiers included) with no repeat and no keep-alive from the device since is released, and the event `keys.stuck_released` (warning) is logged with the keys and the reason. This covers a link that stays half open (Wi-Fi gone without a TCP close), which no disconnect would release. The watchdog runs every 500 ms and applies only to keys held for devices, not to the host's own macros.
  - Keep-alive: the host sets `Capabilities` flag bit 6 (`0x40`, `CAP_FLAG_KEY_KEEPALIVE`). To such a host the device sends `Keyboard` with `down` = 2 and the held keycode every 2.5 s for every key it holds (the on-screen keyboard, latched sticky modifiers, a hardware keyboard, pinch Ctrl). The host injects nothing for it; it only restarts the key's watchdog time, and ignores it for a key it does not hold. An older host never sets the bit and never gets `down` = 2 (it would read it as a press).
  - Repeat comes from the device only: the on-screen keyboard sends the key-down again at its repeat rate while the key is held (and an attached hardware keyboard's own repeats are forwarded). `SendInput` does not auto-repeat, so the host adds none.
  - Device: the on-screen keyboard tracks which finger holds which key. A key belongs to the finger that landed on it until that finger lifts (sliding off onto another key changes nothing); a second finger has its own key; two fingers on one key release it with the last. A cancelled touch, a finger id that lands again without having lifted and a new gesture that starts while keys of an earlier one are still held all release those keys first. The device also keeps one list of every key it holds on the PC, from every screen: it lets go of all of them when its screen is paused or loses window focus (a dialog, the notification shade, another window), when the keyboard is hidden, its window goes away or the layout is switched, and sends nothing on a lost link (the host has released them). A key-up for a key the device does not hold is not sent.
- The keyboard permission is off by default on the host (see Remote input permissions).
- **A keycode names a physical key position, not a character.** The Android on-screen keyboard shows the legends of a keyboard language chosen on the device (setting `kbd_locale`, about 75 layouts generated from Unicode CLDR and xkeyboard-config data) and sends, for each key, the keycode of the key at that position on a US board: the key right of Tab is always `KEYCODE_Q` (45), whether its legend is Q, A (AZERTY) or Й. The layout active on the PC decides the character, so the legends are right only when the device shows the layout the PC uses. AltGr is the right Alt key (`KEYCODE_ALT_RIGHT`, 58) and dead keys are sent as their key; the PC combines them.
- For that to hold, the host injects **a fixed scan code per keycode** (the set-1 scan code of that position: `KEYCODE_Q` → `0x10`, `KEYCODE_A` → `0x1E`, `KEYCODE_GRAVE` → `0x29`, `KEYCODE_BACKSLASH` → `0x2B`, and so on) with `KEYEVENTF_SCANCODE` (and `KEYEVENTF_EXTENDEDKEY` for the extended keys), not the scan code the active layout assigns to a virtual key (implemented). Only the Korean Han/Eng and Hanja keys and keys without a scan code (media keys) are injected by virtual key.
- Keycodes for keys a US board does not have. The device sends them from ISO, ABNT, JIS and Korean boards; the host maps them (implemented):

| `keyIndex` | Key | Set-1 scan code |
|---:|---|---:|
| `0x1056` (4182) | The extra ISO key between the left Shift and Z (`VK_OEM_102`). Android has no keycode for it, so it is sent as a scan code: values `0x1000`–`0x10FF` mean `0x1000 \| scan code`. | `0x56` |
| 217 `KEYCODE_RO` | The extra key left of the right Shift on ABNT (`/ ?`) and JIS (`\ _`) boards | `0x73` |
| 216 `KEYCODE_YEN` | The JIS key left of Backspace (`¥ \|`) | `0x7D` |
| 214 `KEYCODE_HENKAN` | JIS 変換, right of Space | `0x79` |
| 213 `KEYCODE_MUHENKAN` | JIS 無変換, left of Space | `0x7B` |
| 215 `KEYCODE_KATAKANA_HIRAGANA` | JIS かな | `0x70` |
| 218 `KEYCODE_KANA` | Korean Han/Eng (`VK_HANGUL`), right of Space | `0x72` (make code `0xF2` on some boards) |
| 212 `KEYCODE_EISU` | Korean Hanja (`VK_HANJA`), left of Space | `0x71` (make code `0xF1` on some boards) |

  The JIS key left of 1 (半角/全角) and the ISO key left of Enter are at the positions of `KEYCODE_GRAVE` (`0x29`) and `KEYCODE_BACKSLASH` (`0x2B`) and are sent as those.

#### `Command` (Client -> Host)
- `commandId` (`i32`) — host-defined command index.
  - `1` = request keyframe: the client's decoder cannot continue from the frames it has (it was just created, hit an error, or had to drop an access unit). The host answers with a keyframe on the next frame it sends.

#### `Capabilities` (Both)
Payload (Little Endian):
- `codecMask` (`u32`) — bitmask of supported codecs.
  - bit 0: H.264
  - bit 1: H.265 / HEVC
  - bit 2: AV1
  - bit 3: VP9
  - bit 4: H.266 (reserved; advertise only if supported)
  - bit 5: EVC (MPEG-5 Part 1)
  - bit 6: MPEG-5 LCEVC
- `flags` (`u32`) — feature flags; an older peer sends 0.
  - bit 0 (`0x1`): the sender understands `DeviceInfo` and `SetName`
  - bit 1 (`0x2`): the sender understands profile sync (`ProfileOffer`, `ProfileChunk`, `ProfilePush`, `ProfileAck`, `ProfileRequest`)
  - bit 2 (`0x4`): the two directions give this bit different meanings, because each side's flags describe that side. **In the host's flags** it means the host wants `DisplayCaps`; the client sends `DisplayCaps` only to a host that set it. **In the client's flags** it means the client wants `HostInfo`; the host sends `HostInfo` only to a client that set it. The client sets it.
  - bit 3 (`0x8`): as with bit 2, the two directions are separate sets of flags and give this bit different meanings. **In the host's flags** the host accepts `MouseEvent`; the client sends `MouseEvent` only to a host that set it. **In the client's flags** (`CAP_FLAG_PICTURE_RECT`) the `x`/`y` of the client's `Touch` and `Pen` packets are relative to the picture rectangle as the client displays it (after its Fit, Fill, Zoom and Stretch placement and any pan), not to the client's whole screen: `0` and `32767` are the picture's own edges, whatever bars or cropping the client applies. A host that sees the bit maps the positions straight onto the target display and must not compensate for the device's letterboxing itself; a client that does not set it (older builds) normalises against its whole screen, so its positions are only right when the picture fills that screen exactly. The client sets it (its flags are `0xF`).
  - bit 4 (`0x10`), **in the host's flags** (`CAP_FLAG_HOST_ACTIONS`): the host runs host actions; the client sends `HostAction` only to a host that set it. The client's flags give bit 4 its own meaning (see the codec bits above) and do not announce host actions.
  - bit 5 (`0x20`), **in the host's flags** (`CAP_FLAG_TEXT_INPUT`): the host accepts `TextInput`; the client sends `TextInput` only to a host that set it. The client's flags do not use the bit. (Bit 4, `0x10`, in the host's flags is host actions.) The Windows host sets it.
  - bit 6 (`0x40`), **in the host's flags** (`CAP_FLAG_KEY_KEEPALIVE`): the host takes `Keyboard` with `down` = 2 (keep-alive) and runs a key watchdog; the client sends keep-alives only to a host that set it. The client's flags do not use the bit. The Windows host sets it; its flags are `0x7F`.
  - The host sets both of the first two. Flags are sticky for the connection: a feature advertised in any `Capabilities` of a connection stays advertised (the host may send `Capabilities` more than once).
- `refreshHz` (`u16`, optional, Client -> Host only) — the device's display refresh rate, appended after `flags`. The host reads it when the payload is at least 10 bytes and the value is not 0, and shows it in the device list.
- Optional fields may be appended in future versions; a receiver reads the first eight bytes and ignores the rest.
- The client sends its `Capabilities` as soon as the host connects. The Windows host advertises only codecs it has an encoder for (H.264, and H.265 when a Media Foundation HEVC encoder is installed), waits up to 750 ms for the client's mask and selects only from codecs both sides listed.

Negotiation rule (Windows-first):
- Host selects codec in priority order: **H.265 HEVC → AV1 → H.264 → VP9** based on the intersection of host + client `codecMask`.
- Host sends selected `codecId` in `Configure` v2 extension.
- EVC/LCEVC are optional advanced codecs; only select when explicitly preferred and both sides advertise support.

#### `DeviceInfo` (Client -> Host)
Sent by the client on every connection right after its `Capabilities`, without waiting for anything from the host, and again whenever its friendly name changes (including after a `SetName`).

Strings are a `u16` byte length followed by that many UTF-8 bytes, no terminator.

| Offset | Size | Field | Meaning |
|---:|---:|---|---|
| 0 | 1 | `version` (`u8`) | `1` |
| 1 | 16 | `deviceId` | Random id generated by the app on first run and kept in its preferences. Identifies the tablet across reconnects, transports and addresses. All zero = none. |
| 17 | 4 | `capabilities` (`u32`) | bit 0 accepts `SetName`; bit 1 profile sync; bit 2 touch; bit 3 pen/stylus; bit 4 keyboard; bit 5 macro pad; bit 6 video decode |
| 21 | 2 | `screenWidth` (`u16`) | Native screen width in pixels, `0` = unknown |
| 23 | 2 | `screenHeight` (`u16`) | Native screen height in pixels |
| 25 | 2 | `refreshHz` (`u16`) | Display refresh rate, `0` = unknown |
| 27 | 2 + n | `name` (string) | Friendly name set by the user (`device_name`); may be empty. At most 96 bytes. |
| … | 2 + n | `model` (string) | Manufacturer and model, e.g. `samsung SM-X710` |
| … | 2 + n | `appVersion` (string) | App `versionName` |

Offsets are of the payload, after the `data_type` byte. Bytes after `appVersion` belong to a later version and are ignored. A packet shorter than its fields say is dropped.

#### `SetName` (Host -> Client)
- `name` (string as above, at most 96 bytes) — the friendly name the user gave the device on the host.

Sent only to a device whose `DeviceInfo.capabilities` has bit 0. The client stores it as its friendly name and answers with a fresh `DeviceInfo`. The host sends at most 4 per connection.

Names (host rules):
- The host's name for a device is trimmed, has control characters removed and whitespace collapsed, is capped at 48 characters and is unique among the host's devices: a clash gets ` (2)`, ` (3)`, … (compared without regard to case).
- The latest explicit rename wins. A rename on the host is sent at once when the device is connected, otherwise at its next connect (it then overrides what the device reports). A name the device reports that differs from the host's is otherwise adopted (the user renamed it on the tablet, or the host sees it for the first time); if making it unique changed it, the device is told the unique name.
- A device that reports no name is told the host's name, unless the host only has a placeholder ("Tablet (192.168.1.20)"); a placeholder is replaced by the reported model.
- Two host records that report the same `deviceId` are the same tablet (for example added once by USB and once by Wi‑Fi). The one that is not connected is folded into the other: the older record's user settings win and both ways of reaching the tablet are kept.

#### Profile sync (`ProfileOffer`, `ProfileChunk`, `ProfilePush`, `ProfileAck`, `ProfileRequest`)
The user's setup follows them from tablet to tablet. A **profile** is one JSON document owned by the client app: macro pad, keyboard layout and frame, pen settings, appearance. The host stores the newest copy (`profile.json` in the app data folder) and never interprets it beyond checking that it is JSON. Video settings (codec, resolution, bitrate, frame rate) are not part of a profile and are not synced. Connection settings and the device's name are per device and do not belong in it either.

`ProfileOffer` (Client -> Host) and `ProfilePush` (Host -> Client) share one 24-byte header:

| Offset | Size | Field | Meaning |
|---:|---:|---|---|
| 0 | 4 | `transferId` (`u32`) | Chosen by the sender; echoed by the chunks and the ack of this transfer. The host uses ids with the top bit set, the client ids without. |
| 4 | 2 | `schemaVersion` (`u16`) | Format version of the document, defined by the client app |
| 6 | 2 | `flags` (`u16`) | `0` |
| 8 | 8 | `timestampMs` (`u64`) | When the profile was last changed, Unix milliseconds (device clock) |
| 16 | 4 | `totalLen` (`u32`) | Document size in bytes. `0` in an offer = "I have no profile". At most 1 048 576. |
| 20 | 4 | `crc32` (`u32`) | CRC‑32 of the whole document (IEEE, as `java.util.zip.CRC32`) |

`ProfileChunk` (Both): `transferId` (`u32`), `offset` (`u32`), then the data — everything after the 8 header bytes, 1 to 8192 bytes. Chunks are sent in order with no gaps; the last one completes `totalLen`. Chunking keeps every packet under the 9996-byte reference limit.

`ProfileAck` (Both, 13 bytes): `transferId` (`u32`), `status` (`u8`), `timestampMs` (`u64`, the profile the sender of the ack now holds, `0` = none).

| `status` | Name | Meaning |
|---:|---|---|
| 0 | `STORED` | The transfer is complete and was accepted. |
| 1 | `SEND` | Offer accepted: send the chunks. |
| 2 | `UP_TO_DATE` | Both sides hold the same profile; nothing is transferred. |
| 3 | `NEWER_AVAILABLE` | The host's copy is newer; a `ProfilePush` follows. |
| 4 | `SYNC_DISABLED` | Sync is switched off on the sender's side for this pairing. |
| 5 | `REJECTED` | Too large, out of order, checksum mismatch, not JSON, or an unsupported `schemaVersion`. |

`ProfileRequest` (Host -> Client, 1 byte): `reason` (`u8`, `0` = the user pressed "sync now"). The client answers with a `ProfileOffer`, or with `ProfileAck` `SYNC_DISABLED` (`transferId` 0) when sync is off on the device.

Exchange:
1. Client, after `DeviceInfo`, when the host advertised profile sync and sync is on on the device: `ProfileOffer`. It offers again whenever its profile changes during the session.
2. Host answers with `ProfileAck`: `UP_TO_DATE`; or `SEND`, after which the client sends the chunks and the host answers `STORED` (or `REJECTED`); or `NEWER_AVAILABLE` followed by `ProfilePush` and its chunks, which the client applies and answers with `STORED` (or `REJECTED`); or `SYNC_DISABLED`.
3. When the host stores a new profile it pushes it to every other connected device that supports sync and has it switched on.
4. The client adopts the `timestampMs` of a `STORED` ack as the timestamp of its profile.

Which copy is newer (host): the higher `schemaVersion` wins, so a tablet with an older app never overwrites a newer format; then the later `timestampMs` wins (**last writer wins**). Equal version and timestamp with equal checksum and size is the same profile; with a different checksum the device's copy is taken. An offer stamped more than 24 hours ahead of the host clock is stored with the host's time, so a wrong device clock cannot pin a profile as newest. If a newer profile arrives from another device while one is still uploading, the upload is answered with `NEWER_AVAILABLE` instead of being stored.

Opt-out is per device and exists on both sides: the host has a sync switch per device (off: offers are answered `SYNC_DISABLED`, nothing is pushed or requested); a device with sync off sends no offer and answers pushes and requests with `SYNC_DISABLED`.

#### Touch gesture settings in the profile (device side implemented; host editor not yet)
Touch gestures on the Second screen are ordinary settings of the profile document: every key below is in `settings`, is part of the synced set (all keys that start with `gesture_`), and is applied live when a `ProfilePush` arrives, also while a session screen is open. The host edits a device's gestures by changing these keys in that device's profile (the shared one, or `device_profiles/<record id>.json` when its `syncMode` is `separate`) and pushing it. Types are those of the profile document: list and text settings are JSON strings, sliders are whole numbers, switches are `true`/`false`. A key that is missing keeps its current value; the device writes every key with the value in effect, defaults included. Unknown keys and values of the wrong type are skipped.

Mode and behaviour:

| Key | Type | Default | Values |
|---|---|---|---|
| `gesture_mode` | string | `direct` | `direct` (contacts go out as `Touch`), `pointer` (nothing goes out as `Touch`; one finger moves the pointer with relative `MouseEvent` motion and gestures become `MouseEvent` and `Keyboard` packets), `auto` (see below; behaves as `direct` today) |
| `gesture_direct_override` | bool | `false` | In `direct`: `true` lets the device act on long press, long press then drag, two-finger drag, pinch and rotate instead of leaving them to Windows |
| `gesture_drag_lock` | bool | `false` | After any drag that holds a button (`drag`, `drag_right`) the button stays held when the fingers lift, until a one-finger tap or `gesture_drag_lock_seconds` without movement |
| `gesture_drag_lock_seconds` | int | `5` | 0 to 30; seconds without movement before a locked drag lets go; `0` waits for the tap |
| `gesture_drag_edge` | bool | `true` | `pointer` and the Touchpad: while a button is held, a finger resting within 12 dp of the edge keeps the pointer moving that way (320 dp/s) |
| `gesture_haptics` | bool | `true` | Tick on the device when a long press is ready and when a gesture runs |
| `gesture_scroll_natural` | bool | `true` | `true`: content follows the fingers |
| `gesture_scroll_speed` | int | `100` | Percent, 10 to 300, step 5 |
| `gesture_scroll_inertia` | string | `normal` | `off`, `short`, `normal`, `long` (glide after the fingers lift) |

Gesture actions. Each is one string. Gestures that happen once take a value of the *action* list; the two drags take the *motion* list; pinch and rotate take the *scalar* list.

| Key | Gesture | List | Default |
|---|---|---|---|
| `gesture_tap` | Tap | action | `left_click` |
| `gesture_double_tap` | Double-tap | action | `double_click` |
| `gesture_triple_tap` | Triple-tap | action | `triple_click` |
| `gesture_tap_drag` | Tap, then touch again and move (tap-and-a-half) | motion | `drag` |
| `gesture_long_press` | Long press | action | `right_click` |
| `gesture_long_press_drag` | Long press, then drag | motion | `drag` |
| `gesture_two_tap` | Two-finger tap | action | `right_click` |
| `gesture_two_tap_drag` | Two-finger tap, then two fingers touch again and move | motion | `drag_right` |
| `gesture_two_drag` | Two-finger drag | motion | `scroll` |
| `gesture_pinch` | Pinch | scalar | `zoom` |
| `gesture_rotate` | Two-finger rotate | scalar | `none` |
| `gesture_three_tap` | Three-finger tap | action | `middle_click` |
| `gesture_three_double_tap` | Three-finger double-tap | action | `none` |
| `gesture_three_hold` | Three-finger hold | action | `none` |
| `gesture_three_drag` | Three-finger drag | motion | `none`; with any other value the three-finger swipes are not recognised |
| `gesture_four_tap` | Four-finger tap | action | `notifications` |
| `gesture_swipe3_up` / `_down` / `_left` / `_right` | Three-finger swipes | action | `task_view` / `show_desktop` / `switch_app` / `switch_app_prev` |
| `gesture_swipe4_up` / `_down` / `_left` / `_right` | Four-finger swipes | action | `task_view` / `show_desktop` / `desktop_next` / `desktop_prev` |
| `gesture_edge_left` / `_right` / `_top` / `_bottom` | Swipe in from that edge of the device's screen | action | `none` (all four) |

Action values:

| Value | What the device sends or does | Lists |
|---|---|---|
| `none` | Nothing | action, motion, scalar |
| `left_click`, `right_click`, `middle_click` | `MouseEvent`: the button pressed, released 16 ms later | action |
| `double_click`, `triple_click` | Two / three left clicks 60 ms apart; in `pointer` with tap, double-tap and triple-tap on their defaults each tap is simply one more click as it happens | action |
| `drag` | motion: left button held while the fingers move the pointer. action: the left button is latched, released by the same gesture again or by a tap | action, motion |
| `drag_right` | As `drag`, with the right button | action, motion |
| `scroll` | `MouseEvent` wheel, precise flag set, 120 per 40 dp at 100 %, both axes for a drag; a pinch or rotate scrolls vertically | motion, scalar |
| `zoom` | `Ctrl` held with `Keyboard` packets, `wheelV` ±120 per 36 dp of pinch or 15 degrees of turn | scalar |
| `back`, `forward` | `MouseEvent` buttons bit 3 / bit 4; to a host without mouse input `Alt+Left` / `Alt+Right` as keys | action |
| `task_view`, `show_desktop`, `switch_app`, `switch_app_prev`, `desktop_next`, `desktop_prev`, `notifications`, `action_center` | Keys: `Win+Tab`, `Win+D`, `Alt+Tab`, `Alt+Shift+Tab`, `Ctrl+Win+Right`, `Ctrl+Win+Left`, `Win+N`, `Win+A` | action |
| `keyboard`, `menu` | On the device: shows or hides the on-screen keyboard overlay / the session menu | action |
| `toggle_touch`, `toggle_pen` | On the device: flips its `input_touch` / `input_pen` setting (these two are not synced). While touch is off, only gestures set to `toggle_touch` are still recognised | action |
| `keys:<combination>` | Plays the combination, in the macro syntax (`Ctrl+Shift+Z`, steps separated by commas). An empty combination is `none` | action |
| `macro:<label>` | Plays the macro pad button with that label (the profile's `macros`); nothing if no button has it | action |

The settings screen shows the bare values `keys` and `macro` as list entries that ask for the rest; they are never stored. A value that is not on a gesture's list does nothing.

Thresholds (all whole numbers):

| Key | Default | Range | Meaning |
|---|---:|---|---|
| `gesture_tap_ms` | 300 | 100 to 600 | Longest touch that is still a tap, any number of fingers |
| `gesture_tap_slop` | 24 | 8 to 64 dp | Movement that is still tapping or holding |
| `gesture_double_tap_ms` | 300 | 150 to 600 | Longest pause between the taps of a double- or triple-tap (one finger in `pointer`; three fingers in both modes) |
| `gesture_tap_drag_ms` | 180 | 80 to 400 | How long the second touch of a tap-and-a-half (one or two fingers) must stay down, unmoved, before it drags rather than taps |
| `gesture_long_press_ms` | 500 | 250 to 1500 | Rest before a long press or a three-finger hold |
| `gesture_scroll_slop` | 8 | 2 to 40 dp | Travel of two fingers before they drag |
| `gesture_pinch_slop` | 16 | 4 to 60 dp | Change of finger distance before a pinch |
| `gesture_rotate_slop` | 15 | 5 to 45 degrees | Turn before a rotate |
| `gesture_swipe_dp` | 48 | 24 to 160 dp | Travel of a three- or four-finger swipe and of an edge swipe |
| `gesture_edge_dp` | 24 | 8 to 64 dp | Width of the edge zone an edge swipe starts in |
| `gesture_palm` | `false` | bool | Ignore contacts larger than `gesture_palm_dp` |
| `gesture_palm_dp` | 100 | 40 to 200 dp | Largest contact that is still a finger |

Pointer speed and acceleration in `pointer` mode are the Touchpad's `touchpad_speed` and `touchpad_accel`. The Touchpad (its own screen, its panel over the Second screen, and the Keyboard and touchpad screen) runs fingers on its pad through the same recogniser with these keys, always as in `pointer` whatever `gesture_mode` says; its strips, edge scrolling (which takes `gesture_scroll_natural`, `_speed` and `_inertia`) and the pen stay its own. Its earlier tap, scroll, pinch and swipe settings (`touchpad_tap_click`, `_tap_two`, `_tap_three`, `_tap_drag`, `_drag_lock`, `_scroll`, `_scroll_horizontal`, `_scroll_natural`, `_scroll_speed`, `_scroll_inertia`, `_pinch_zoom`, `_swipe3_*`, `_swipe4_*`, `_custom_a/b/c`) are no longer shown or read, except that a swipe with no `gesture_swipe*` value yet is copied once from its `touchpad_swipe*` value. The two earlier settings `gesture_two_finger_tap` and `gesture_three_finger_tap` (a key combination each) are no longer shown: a device that still has one stored, and no action for that gesture, writes it once as `keys:<combination>` into `gesture_two_tap` / `gesture_three_tap`.

Behaviour the host should know:
- **`direct`**: one-finger taps and drags always go out as `Touch`. Long press, long press then drag, two-finger drag, pinch and rotate are left to Windows unless `gesture_direct_override` is `true`. Two-finger taps (and the two-finger tap-drag after one), three-finger taps, double-taps, holds and drags, four-finger taps, three- and four-finger swipes and edge swipes are the device's whenever they have an action. So that the PC never sees both, the device holds contacts back while a gesture of its own is still possible: at most 80 ms for a first finger that waits for more fingers (movement past `gesture_tap_slop` or a lift ends the wait at once), until `gesture_tap_ms` for two fingers that may be a tap, and for as long as the fingers rest when a hold or an overridden gesture is possible. Held-back contacts are then sent as `Touch` downs at their current position and forwarded as before; a held-back tap arrives as a down and, 20 ms later, an up. With no gesture assigned that `direct` can use (and `gesture_palm` off) nothing is held back.
- **`pointer`**: needs a host whose `Capabilities` have bit 3 (`MouseEvent`). Without it the device sends no pointer motion, clicks or wheel (keys, macros and the actions on the device still work) and says so on screen.
- Mouse actions act where the PC's pointer is. `MouseEvent` is relative, so the device cannot put the pointer under the finger; in `direct` with the override, a `right_click` from a long press lands at the pointer, not at the touch.

Not in the protocol yet (the device is ready for each):
1. **Whether touch injection is on, for `auto`.** The device cannot know whether the host injects its touch, so `auto` behaves as `direct`. Needed: a Host -> Client packet, for example `InputStatus`, sent after the host's `Capabilities` and again on every change, only to a client that asks for it with a new bit in its `Capabilities` flags. Payload: `version` (`u8`) = 1, `flags` (`u8`): bit 0 keyboard, bit 1 touch, bit 2 pen, bit 3 mouse — each set when the host's effective setting for this device injects that kind. With it, `auto` is `direct` while bit 1 is set and `pointer` otherwise.
2. **Absolute pointer position**, so a click can be placed under the finger: for example `MouseEvent` flag bit 1 = `dx`/`dy` are an absolute position `0..=32767` on the session's target display.
3. **Touch cancel**, so contacts already forwarded could be withdrawn without Windows reading them as a tap: for example `Touch` `down` = `2` for "cancelled". Until then the device holds contacts back instead, as described above.

#### `HostInfo` (Host -> Client)
Sent by the host right after its `Capabilities`, on every link (network, USB debugging bridge, direct USB accessory, USB tethering), and again whenever the PC's name changes, only when the client's `Capabilities` flags have bit 2 (`0x4`).

Payload (Little Endian):
- `version` (`u8`) = 1. A receiver accepts higher versions and ignores bytes after the fields it knows.
- `hostId` (16 bytes) — random, created once per host install, the same on every link and address. All zero is not a valid id.
- `nameLen` (`u8`) + `name` (UTF-8, at most 96 bytes) — the PC's name.
- `verLen` (`u8`) + `appVersion` (UTF-8) — the host app's version.
- `layoutLen` (`u8`) + `keyboardLayout` (ASCII), optional, after `appVersion` — the keyboard layout active on the PC as a Windows keyboard layout id (KLID): eight hex digits such as `00000407` (German) or `00020409` (US International). The Windows host sends it (`layoutLen` 8) for the layout of the **foreground window's thread** (`GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow()))`; `GetKeyboardLayoutNameW` cannot be used, it names only the calling thread's layout). The KLID is worked out from the layout handle: its high word `0xFnnn` is a layout id looked up in the `Layout Id` values under `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts`; `0xEnnn` is an input method whose KLID is the whole handle; any other high word gives `0000` and that word. The host looks at the layout once a second and sends `HostInfo` again when the layout, its language or the installed list changes. The device uses it for the keyboard language setting "Match the PC" (below). A value that is not 1 to 16 hex digits is ignored.
- `os` (`u8`), optional, after the `keyboardLayout` field (send `layoutLen` 0 when there is no layout to report) — what the PC runs: 1 Windows, 2 macOS, 3 Linux; any other value, or no byte, is unknown. The Windows host sends 1. The device uses it for the keyboard setting "What the PC runs" when that is Automatic, and takes an unknown PC as Windows. It decides only whether the on-screen keyboard swaps the Control and Command (Meta) key codes: with an Apple-style board on a Windows or Linux PC, or a PC-style board on a Mac, and "Command acts as" set to Ctrl, the device sends the `Keyboard` code of Ctrl for the Command or Windows key and the code of Meta for the Control key. The swap is made on the device; the host maps key codes as usual.
- `tagLen` (`u8`) + `language` (ASCII), optional, after `os` — the input language of that layout as a BCP-47 tag in its usual case (`pt-PT`, `sr-Latn-RS`), at most 35 bytes; `tagLen` 0 when unknown. The Windows host takes it from the language id (the low word of the layout handle) through `HKCR\MIME\Database\Rfc1766`, or a built-in table.
- `count` (`u8`) + `count` × 8 ASCII hex digits, optional, after `language` — the KLIDs of the layouts installed on the PC (`GetKeyboardLayoutList`), each once, at most 32.
- Example tail for Portuguese (Portugal) on Windows with US also installed: `08 "00000816" 01 05 "pt-PT" 02 "0000081600000409"`. An older device stops reading after the fields it knows; a device reading a tail that is cut short keeps the whole fields before the cut.

"Match the PC" on the device (setting `kbd_locale` = `auto`, the default): an exact KLID it bundles selects that layout ("Matches the PC: Portuguese (Portugal) (ISO)"); otherwise the usual layout of the KLID's language (`0000` + its low word; German IBM `00010407` gives German), then the layout of the reported language tag, is shown as the closest; with nothing close the device language's layout is shown with a note that no bundled layout matches the PC's. Without the field the device language's layout is used, then US. When the host reports a new layout the open keyboard switches at once (held keys are let go first, the new name shows on the space bar for a moment). Windows names `00000416` "Portuguese (Brazil ABNT)" and `00010416` "Portuguese (Brazil ABNT2)"; the device maps them to its layouts of those names.

Client behaviour:
- The name is cleaned before it is shown or stored: control, format and line-break characters become spaces, runs of spaces collapse, and it is cut to 96 UTF-8 bytes without splitting a character.
- Remembered PCs are kept by `hostId`, not by address (over USB the address is loopback; on a network it changes). The first `HostInfo` from an address merges the entry that was kept under that address into the id's entry: the local label, the allow/block decision and the first-connected time carry over.
- A name given on the device is a local label that overrides the reported name on screen; the reported name stays stored and visible in the PC's details.
- A host that sends no `HostInfo` is shown by its address, or as a PC on the USB cable.
- The id is not authenticated. It is used to name and group PCs. Admission (the allow / ask / block decision) happens when the link opens, before any packet, and still goes by address and, for a paired PC, its last address.

#### `DisplayCaps` (Client -> Host)
What the device's screen and hardware decoders can do, so the host can offer resolutions and frame rates the device can really show. Sent once per connection, right after `DeviceInfo`, and only when a `Capabilities` from the host has flag bit 2 (`0x4`): as the client sends `DeviceInfo` without waiting for the host, in practice it goes out when the host's first `Capabilities` with that bit arrives, before anything else the client answers it with. An older host never sets the bit and never receives the packet.

All widths and heights are in the device's **natural orientation** (the way the panel is built, whichever way it is held).

| Offset | Size | Field | Meaning |
|---:|---:|---|---|
| 0 | 1 | `version` (`u8`) | `1` |
| 1 | 2 | `curW` (`u16`) | Width of the mode the display runs in now |
| 3 | 2 | `curH` (`u16`) | Height of that mode |
| 5 | 2 | `curHz` (`u16`) | Refresh rate the display runs at now, whole Hz |
| 7 | 2 | `maxW` (`u16`) | Width of the supported mode with the most pixels |
| 9 | 2 | `maxH` (`u16`) | Height of that mode |
| 11 | 2 | `maxHz` (`u16`) | Highest refresh rate of any supported mode (not necessarily at `maxW`×`maxH`) |
| 13 | 2 | `densityDpi` (`u16`) | Screen density |
| 15 | 1 | `hdrMask` (`u8`) | bit 0 HDR10, bit 1 HLG, bit 2 HDR10+, bit 3 Dolby Vision |
| 16 | 1 | `codecCount` (`u8`) | Number of codec entries that follow |
| 17 | 8 × n | codec entries | `codecId` (`u8`, the ids of `Configure.codecId`: 1 H.264, 2 H.265, 3 AV1, 4 VP9), `hardware` (`u8`, 1 = hardware decoder, 0 = software only), `maxW` (`u16`), `maxH` (`u16`), `maxFpsAtMax` (`u16`, frames per second the decoder supports at `maxW`×`maxH`) |
| … | 1 | `modeCount` (`u8`) | Number of mode entries that follow, at most 32 |
| … | 6 × n | mode entries | `w` (`u16`), `h` (`u16`), `hz` (`u16`); largest picture first, fastest first within a size |

Offsets are of the payload, after the `data_type` byte. A codec the device has no decoder for has no entry; per codec the entry describes a hardware decoder when there is one, else the largest software one (`maxH` is the tallest picture at `maxW`). A device with more than 32 modes leaves out the smallest pictures; `maxW`/`maxH`/`maxHz` are computed from all of them. Bytes after the mode entries belong to a later version and are ignored; a packet shorter than its counts say is dropped.

Host side (implemented): the host sets flag bit 2 in every `Capabilities` it sends, accepts `DisplayCaps` with a higher `version` and trailing bytes, reads at most 32 modes, keeps the packet per device (in memory for the link and in the device record, so it is shown while the device is offline) and lists it in `list_devices` rows as `displayCaps`. It uses it to default a device's stream size to the reported current mode and to warn (`streamWarnings`) when the device's effective stream settings exceed the reported maximum mode, refresh rate or decoder limits; sizes are compared in either orientation. It never refuses a stream because of it.

#### `MouseEvent` (Client -> Host)
Relative pointer input from a device acting as a touchpad. Sent only to a host whose `Capabilities` flags have bit 3 (`0x8`).

Payload (Little Endian), 11 bytes:
- `version` (`u8`) = 1. A receiver accepts higher versions and longer payloads and reads the fields it knows.
- `buttons` (`u8`): the full current state. bit 0 left, bit 1 right, bit 2 middle, bit 3 back, bit 4 forward.
- `dx`, `dy` (`i16` each): relative motion in counts.
- `wheelV`, `wheelH` (`i16` each): 120 is one notch; parts of a notch are allowed. Positive `wheelV` scrolls away from the user, positive `wheelH` to the right.
- `flags` (`u8`): bit 0 precise scrolling (a touchpad, not a notched wheel).

Host side (implemented): "Mouse / touchpad" is a remote input kind of its own next to keyboard, touch and pen, off until enabled, with a host default and a per-device override (`mouse`, `mouseSpeed` and `scrollSpeed` multipliers 0.1 to 10, `mouseAcceleration`, `mouseSwapButtons`). Button presses and releases are derived from changes of the state mask; every button a device holds is released when it disconnects or its mouse input is switched off. Motion is injected as relative mouse input (with Windows pointer acceleration, or by exactly the counts sent when acceleration is off). Wheel values are multiplied by the scroll speed and accumulated: with the precise flag they are passed on in the counts they have, without it only in whole notches, the rest kept for the next packet.

Device side (implemented, Android Touchpad mode):
- The device reads the host's flags from every `Capabilities` of the connection (sticky) and sends `MouseEvent` only while bit 3 is set; to another host its Touchpad screen says that the PC's host does not support the touchpad yet. Swipe actions and the pinch modifier are `Keyboard` packets and do not depend on the bit.
- `dx`/`dy` are in device-independent counts: 1.5 counts per dp of finger travel at pointer speed 100 %, times the speed setting, times the device's acceleration curve. With the device's acceleration set to "Left to the PC" (or off) the counts are linear in finger travel. Pen movement is never accelerated.
- Motion and wheel are coalesced: at most one packet per display frame and no more than about 120 per second. Fractions of a count, and whatever exceeds an `i16`, are carried into the next packet. Motion is not kept for later: it is dropped while no host that accepts it is connected, and held back (still coalescing) while the device's outgoing queue is not drained.
- A change of `buttons` is sent at once, in a packet that also carries the motion collected so far; the host applies the motion of a packet before its button state. A tap is two packets (press, release) at least 12 ms apart.
- Two-finger scrolling, the scroll strip and the glide after a scroll set the precise flag and send fractional notches. Pinch to zoom holds `Ctrl` with `Keyboard` packets and sends whole notches (`wheelV` ±120) without the precise flag; the last wheel packet goes out before `Ctrl` is released.
- The device sends no release when the link ends; the host's release on disconnect covers held buttons and keys.

#### `HostAction` (Client -> Host)
A macro pad button that the owner defined on the PC was pressed. What the button does (keys, a script, a program) lives on the host and never travels to the device: the device knows the button by its id, label and look only. Sent only to a host whose `Capabilities` flags have bit 4 (`0x10`). Data type 28.

Payload (Little Endian), 3 bytes and the id:
- `version` (`u8`) = 1. A receiver accepts higher versions and bytes after the id.
- `phase` (`u8`): 0 press, 1 release, 2 hold-repeat (the button is still held and repeats).
- `idLen` (`u8`): length of `id` in bytes, 1 to 64.
- `id` (`idLen` bytes): the button's id, characters `A-Z a-z 0-9 _ -` only. A packet with another length or character is dropped.

Device behaviour:
- A press goes out when the finger has rested on the button for 90 ms or has come up without moving; a finger that moves first scrolls the pad or turns its page and sends nothing. Every press that went out is followed by a release: when the finger comes up, when the pad is hidden or its screen is left. A lost link sends nothing; the host forgets what was held.
- Hold-repeat is sent only for a button whose profile entry has `repeat` or `repeatMs`: first after the pad's repeat delay, then every `repeatMs` (or the pad's repeat interval).
- Without the flag (an older host, or no host app) and without a link the PC's buttons are shown disabled, with the reason on a tap, and nothing is sent.
- The device waits up to 30 s for the result and shows the button as running meanwhile, with the elapsed time from 2 s on. With no result by then the wait ends without a message.

#### `HostActionResult` (Host -> Client)
The answer to a `HostAction`, or a page change. Data type 29.

Payload (Little Endian):
- `version` (`u8`) = 1. A receiver accepts higher versions and bytes after the fields it knows.
- `status` (`u8`): 0 ok, 1 unknown id, 2 not allowed, 3 failed, 4 busy. A status the device does not know counts as failed.
- `idLen` (`u8`), `id` (`idLen` bytes): the id of the action answered, as in `HostAction`; `idLen` 0 means the packet answers nothing and only carries a page (below).
- `msgLen` (`u8`), `message` (`msgLen` bytes, UTF-8): a short text for the user, at most 96 bytes; may be empty.
- Optional tail, present when the bytes are: `state` (`u8`: 0 not a toggle or unchanged, 1 the toggle is in its first state, 2 in its second), `groupLen` (`u8`) and `group`, `pageLen` (`u8`) and `page` (each at most 64 bytes, UTF-8). `page` names the page of PC-defined buttons the device should show now; the device switches to it if its pad has a page of that name.

A packet whose lengths run past its end, whose id is longer than 64 bytes or has other characters, or whose message is longer than 96 bytes is dropped. A tail that is cut short is ignored from the cut on.

Device behaviour: ok flashes a tick; failed shows red with `message` on the button and in a banner; not allowed, unknown id and busy show the device's own short texts ("Not allowed on the PC", "The PC no longer has this button", "The PC is busy. Try again in a moment."), busy with a short cooldown. A toggle keeps the state last reported until the link ends, and in its second state shows the entry's `altLabel`, `altIcon` and `altColor`. A result for an id the device is not waiting for is ignored, except for its `page`.

Buttons in the profile: the PC's buttons arrive in the `macros` array of the settings profile like the device's own, as objects with `"hostAction": "<id>"` and `"keys": ""`, plus `label`, `icon`, `color`, `page`, `group`, `w`, `h` and optionally `repeatMs`, `altLabel`, `altIcon`, `altColor`, `devices` (the device ids, 32 hex digits, a button is for; other devices do not show it). The device shows them marked "PC", does not let them be edited ("Managed by <PC name>"), and keeps every field of an entry it does not know when it writes the pad back. A push replaces the whole pad: the pad is what the profile says.

#### `TextInput` (Client -> Host)
Characters for the host to type exactly as given, independent of the keyboard layout active on the PC. Sent only to a host whose `Capabilities` flags have bit 5 (`0x20`). Data type 30.

Payload (Little Endian), 4 bytes and the text:
- `version` (`u8`) = 1. A receiver accepts higher versions and bytes after the text.
- `flags` (`u8`): reserved, 0.
- `byteLen` (`u16`): length of `text` in bytes, at most 1024.
- `text` (`byteLen` bytes, UTF-8): one or more characters. A packet shorter than `byteLen` says is dropped.

Host side (implemented, Windows): the host sets flag bit 5 in its `Capabilities`; on `TextInput`, subject to the keyboard input permission (and not in dry-run), it injects each UTF-16 code unit of the text as a Unicode keystroke (`SendInput` with `KEYEVENTF_UNICODE`, key down then key up, surrogate pairs as two units in order, the whole text in one `SendInput` call). Characters below U+0020 and U+007F are dropped: Enter, Tab and Backspace always arrive as `Keyboard` packets. A packet longer than 1024 bytes or with invalid UTF-8 is dropped. Nothing stays held, so there is nothing to release.

Device side (implemented, Android on-screen keyboard, setting `kbd_type_chars` "Type the characters shown", off by default):
- Used only while the connected host's flags have bit 5. With a connected host that lacks it the setting is shown disabled with the reason, and keys go out by position as `Keyboard` packets.
- A key press sends the character the key shows at the current Shift / AltGr level of the keyboard language chosen on the device. Shift and AltGr (the right Alt key) only choose the character: if they are down on the host, the device releases them with `Keyboard` packets before the `TextInput` and presses them again after it.
- Dead keys are composed on the device: the dead key sends nothing, the next key sends the composed character (the layout's own combinations first, then Unicode canonical composition); a space or the same dead key again sends the mark itself; with no composed form both characters are sent.
- A key press goes out as a `Keyboard` packet as before when Ctrl, the left Alt or Win is down (shortcuts), when the key has no character (Enter, Backspace, arrows, function keys, the number pad, a plain Space), when the level has no character, or when the layout has no third level and the right Alt is down.
- Key repeat sends the same `TextInput` again at the repeat rate. The device does not track Caps Lock.

#### `Unlock` (Reserved)
UberDisplay does not implement the `Unlock` flow.

#### `Error` (Host -> Client)
Payload begins with an error code byte which is mapped to:
- fatal errors (driver/license/trial/encoder/GPU),
- warnings (bad resolution / software encoder).

### 7.6 Pairing (QR code shown by the host, scanned by the device)
The host shows a QR code; the device scans it (or takes the same text pasted or typed) and pairs without further questions. Pairing runs on its own short TCP connection to a **pairing listener** on the host. It is separate from the stream connection of 7.1–7.3, which stays as it is: after pairing the host dials the device's listener as usual.

**QR text.** One URI, fields in any order, unknown fields ignored, a repeated field is an error:

`uberdisplay://pair?v=1&h=<hostId>&n=<name>&a=<addresses>&t=<token>&e=<expiry>`

| Field | Value |
|---|---|
| `v` | Pairing version, `1`. Read first; a device that does not know the version stops and says the app needs an update. |
| `h` | Host id: 32 hex digits. Hosts write lowercase. The HMACs below use the ASCII text exactly as it stands here. |
| `n` | Host name, UTF-8, percent-encoded (`+` is a plus sign). May be empty. Shown only; the device drops control characters and cuts it to 64 characters. |
| `a` | Where the pairing listener is: comma-separated `ip:port`, IPv6 in brackets (`[fe80::1]:47111`), in the order to try. IP literals only, no names; at most 8. The value may be percent-encoded as a whole. |
| `t` | One-time token: 16 random bytes, base64url without padding (22 characters). |
| `e` | Expiry, unix seconds, decimal. |

The device refuses the code locally, without connecting, when a field is missing or malformed, when the token is not exactly 16 bytes of unpadded base64url, or when `e` is not after its own clock. The whole text is at most 2048 characters.

**Exchange.** The device tries the `a` entries in order and uses the first that accepts a TCP connection. It sends one line of UTF-8 JSON ending in `\n`:

`{"v":1,"deviceId":"<32 hex>","name":"...","model":"...","appVersion":"...","port":<the device's listening port>,"addresses":["<the device's IPs>"],"nonce":"<base64url, 16 random bytes>","proof":"<base64url>"}`

- `proof` = HMAC-SHA256(key = token bytes, message = ASCII `device` ‖ nonce bytes ‖ `deviceId` as ASCII).
- The token itself is never sent. `name` may be empty; `addresses` may be empty and holds at most 8.

The host answers with one JSON line and closes:

- `{"ok":true,"hostId":"...","hostName":"...","proof":"<base64url>"}` with `proof` = HMAC-SHA256(token, ASCII `host` ‖ nonce bytes ‖ `hostId` as ASCII), or
- `{"ok":false,"reason":"expired|badProof|used|busy|version"}`.

The device MUST check, before it trusts anything in the reply, that `hostId` equals the QR's `h` and that `proof` is the expected value (compared in constant time). A reply that fails either check is treated as coming from someone else: nothing is stored. Unknown members are ignored by both sides; an unknown `reason` is shown as a plain refusal.

All base64url here is the URL alphabet without padding.

**Result.** On success both sides store, for that peer, `pairKey` = HMAC-SHA256(token, ASCII `pair` ‖ `hostId` as ASCII ‖ `deviceId` as ASCII), in app-private storage. It is meant for authenticated connections later and is **not used on the wire yet**. The device records the host as paired and allowed (it is not asked about again), switches its connection type to Wi‑Fi if it was USB, makes sure its TCP listener is running, and the host dials `port` on one of `addresses` straight away.

**Limits.** 5 s to connect, 5 s for the reply line as a whole; no line longer than 4096 bytes (a longer one ends the exchange); the token is single-use on the host; neither side logs the token, a proof key or `pairKey`.

**Test vectors.** token = bytes `00..0f`, nonce = bytes `10..1f`, deviceId = `00112233445566778899aabbccddeeff`, hostId = `ffeeddccbbaa99887766554433221100`:

| Value | base64url | hex |
|---|---|---|
| device `proof` | `feX75dghaaH5691hwXs8fNuRosnZyaSkL3H0XChkW_Y` | `7de5fbe5d82169a1f9ebdd61c17b3c7cdb91a2c9d9c9a4a42f71f45c28645bf6` |
| host `proof` | `1mU1l8NzLQ4i2SPsZsXmCFUzf5ZUHaasXpmApsEb86s` | `d6653597c3732d0e22d923ec66c5e60855337f96541da6ac5e9980a6c11bf3ab` |
| `pairKey` | `cV0nyRUyuwNt9zKe8K6wzw-1p2ghOGL0Mk_xSI6YegQ` | `715d27c91532bb036df7329ef0aeb0cf0fb5a768213862f4324ff1488e987a04` |

**Device side (implemented).** Screen "Pair with a PC" (`pairing.PairActivity`), reached from Home, the setup guide's connection step and the PCs screen. It asks for the camera only there, and takes the link as pasted text when there is no camera or no permission. Keys are kept one per host id in a file in the app's no-backup folder, so they are in neither cloud backup nor device transfer.

**Host side (implemented).** "Pair a device" on the Devices view and in the first-run guide (`pairing.rs`; commands `pairing_start`, `pairing_status`, `pairing_stop`, `paired_device_ids`). The pairing listener is bound to an ephemeral port on all interfaces when the dialog opens and is closed when the dialog closes or stops asking for its state for 15 seconds, after 5 failed attempts in one dialog session, 2 seconds after a device paired, and after 30 minutes at the latest; connections from addresses that are not local (private, link-local, unique local, loopback) are dropped. The token is 16 bytes from the operating system's random number generator (as is the host id), lasts 120 seconds, is replaced by a new one when it runs out while the dialog is open, and is spent by the first accepted request; the device proof is compared in constant time. A request line must arrive within 5 seconds and be at most 4096 bytes. Replies: `expired` for a proof made with a token that ran out, `used` for one that was already accepted, `badProof` for any other proof and for a request that fails validation, `version` for another `v`, `busy` while another exchange runs; `expired`, `used` and `busy` do not count as failed attempts. The QR code carries the PC's usable addresses, private IPv4 first, at most 8. On success the host stores the pair key in `pair_keys.json` (by device id), saves the device (name, id, model, port; address = where the pairing connection came from) or updates the saved device with that id, and dials it at once. The token, proofs and pair key are not logged and are not in the diagnostics report, which only says whether the listener is open.

---

## 8) Capability Negotiation and Adaptive Control (Target)

The reference Android client’s `sendStart` payload is not fully recovered, so UberDisplay should define a clean vNext negotiation that supports high-performance streaming while remaining wire-compatible where needed.

### Requirements
- Capability exchange at session start:
  - supported transports (USB, TCP, QUIC/UDP),
  - supported codecs and profiles/levels,
  - max decode resolution/FPS on Android,
  - supported control features (dynamic reconfigure, IDR request, FEC).
- Security capabilities must be negotiated:
  - supported crypto modes (psk/public-key),
  - supported AEAD ciphers,
  - pairing method availability (qr/pin/tofu),
  - whether the transport already provides encryption (e.g., QUIC/TLS) and whether application-layer encryption is still enabled.
- Session parameters must be negotiable and adjustable:
  - codec, bitrate, FPS, resolution, keyframe interval, intra-refresh, latency mode.
- Adaptive control loop:
  - PC app is the control-plane “brain” by default (it observes network + encoder + capture).
  - Android app reports decode performance signals (frame time, queue depth, drops) to drive adaptation.

---

## 8.1) Multi-Display / Multi-Session Support (Target)

UberDisplay must support multiple virtual displays and multiple Android clients (where hardware allows), with explicit user control.

### Goals
- Create and manage **N virtual displays** (Windows) via one or more installed driver instances.
- Connect **multiple Android devices**, each assigned to:
  - a dedicated virtual display, or
  - a selected physical display, or
  - a “mirror/clone” mode (optional).
 - Connect **multiple PC receivers**, each assigned similarly (PC-to-PC “display endpoints”).

### Requirements (PC app)
- **Display inventory**
  - List physical + virtual displays with clear labeling (name, resolution, refresh, orientation, source driver).
  - Show driver provenance for each virtual display (“Driver A”, “Driver B”) when multiple driver backends are supported.
- **Virtual display manager**
  - Create/remove displays, rename labels, set default modes.
  - Enforce safe limits and warn about GPU/encoder constraints.
- **Per-display sessions**
  - Allow one active streaming session per display by default.
  - Optionally allow multi-stream per display (advanced; depends on encoder/capture pipeline).
- **Per-session configuration**
  - Each session can have its own codec/bitrate/FPS/resolution/transport/security settings.
  - Global defaults apply to new sessions, but sessions override locally.
- **Status and diagnostics**
  - Per-session status (connected, throughput, RTT/loss, dropped frames, encoder load).
  - Per-display capture status and driver health.

### Requirements (Android app)
- Support being paired to multiple PC “hosts” (profiles).
- If a single Android device can run multiple sessions simultaneously, it must:
  - provide a session switcher,
  - isolate input routing per session.
  - (MVP: allow only one active session per Android device.)

### Implemented on the host: several tablets at once
The host keeps a **device registry** (`devices.json` in the app data folder; `paired_devices.json` from earlier versions is migrated once). Per device: a stable host-side id, friendly name, transport (`tcp` or `usb`), last known address and TCP port (default 1445, configurable on the tablet) and/or adb serial, USB mode (`usbMode`: `adb`, `accessory`, or absent for the host default), preferred route (`preferredRoute`: `auto`, `usb`, `wifi`; default `auto`), input permissions, target display, auto-connect, profile sync switch, last seen, and what the device reported (its own id, name, model, app version, capabilities, screen size, refresh rate). Records written before `usbMode` and `preferredRoute` existed load unchanged.

Connections:
- The host dials each tablet. Every device has its own connection: socket, reader thread, outbound queue with a writer thread, statistics, reconnect loop, and over USB its own route from its USB transport (with the `adb` mode: its own `adb forward` from a free local port to that device's port). Several tablets can be attached and connected over USB at the same time.
- States shown to the user: `offline`, `connecting`, `waiting` (the tablet does not answer; the host keeps trying), `connected`, `error` (with the reason).
- A lost link is redialed with a growing pause: 1.5, 3, 6, 12, 20, then every 30 seconds. A device set to auto-connect is dialed at host start and redialed without limit; other devices get 4 attempts after a loss and none after a failed first connect.
- A tablet that accepts the socket and closes it before sending anything has turned this PC away (its "allowed PCs" setting). That is reported as its own reason ("the tablet turned this PC away — approve this PC on the tablet") and, unless the device is set to auto-connect, not retried. Over USB the same silent close also happens when no session screen is open, so the message names both.
- On every connection the host sends the handshake and its `Capabilities`; after a reconnect also the last `Configure`, and a stream that was running when the link dropped is started again.

Input from several tablets:
- **Keyboard**: keys from all devices go to the one system keyboard. Held keys are tracked per device; a key two devices hold is released when the last one lets go, and a device that disconnects or loses its keyboard permission releases only its own keys.
- **Touch**: all devices share the one synthetic touch device and its 10 contacts. A contact is identified by device and `pointerId`, so pointer 0 of two tablets are two contacts; each keeps its slot until it lifts. When all 10 are in use, further fingers are ignored until one lifts. Coordinates map onto the device's own target display; a device without one follows the session's display target, then the primary monitor.
- **Pen**: there is one synthetic pen. It belongs to the device whose stylus entered range first and stays with it until that stylus leaves range (or the device disconnects or loses its pen permission). Pen packets from other devices are dropped meanwhile; the next one to arrive after the pen is free takes it.
- Everything a device holds — keys, contacts, the pen if it owns it — is released when it disconnects, when its permission for that input is switched off, and for pointers when its target display changes. Other devices' input is not touched.
- Effective permission per device = host switch AND that device's permission.

Video: one stream, to the **active** device (the one the user started a session with; it can be changed). The other connected tablets are input-only for now. Each connection already carries its own stream sender (outbound queue, per-device `FrameDone` count, codec mask); what is missing for simultaneous streams is one capture-and-encode pipeline per target display and per-stream session state.

### Implemented on the host: USB detection, routes and USB modes

**Detection.** While the host runs, one background thread asks adb for the attached devices (`adb devices -l`) about every 2 seconds; calls never overlap and everything else reads the last answer. The adb server is started only when none answers on its port. On Windows the thread is also woken by USB device arrival/removal notifications (`CM_Register_Notification` for the USB device interface class) and then looks every 0.5 s for 8 s, because adb lists a new device a moment after Windows reports it. When adb is not installed the state is `missing` with a plain message and the host looks again after 5, 10, 20, then every 30 seconds; it installs nothing. One failed look keeps the last known devices; two in a row clear them.

Per attached serial the host knows: serial, `model` and `product` from `-l`, adb's state (`device`, `unauthorized`, `offline`, `no permissions`, …), whether it matches a registry device (by adb serial), whether the app is installed (`adb -s <serial> shell pm path com.supermarsx.uberdisplay`; asked once, and again every 10 s while the answer is no), and whether the app is open and listening on its port (one read-only shell call for the app's pid and the device's listening TCP ports, every 4 s while the device is not connected). From these comes one status: `ready`, `checking`, `unauthorized` ("Unlock the tablet and allow USB debugging for this PC."), `offline`, `noPermissions`, `notReady`, `appNotInstalled`, `appNotRunning` (installed, no app process: "UberDisplay is not running on the device."; the host offers "Open the app on the device", which runs `adb -s <serial> shell monkey -p com.supermarsx.uberdisplay -c android.intent.category.LAUNCHER 1` on an explicit click only) and `notListening` (the app process runs but its port has no listener: "UberDisplay is open on the device but is not accepting connections on port N. Open Second screen, Keyboard or Macro pad on the device."). A port list that cannot be read (for example `ss` refused with "Cannot open netlink socket: Permission denied" and listing nothing) counts as unknown, and the device is then `ready`. Connect stays available in `notListening` and `appNotRunning`: the check can be wrong or out of date, and the dial reports the real outcome.

**Commands and event.**
- `list_usb_devices` → `{ adb: { state: starting|ok|missing|error|off, message, path }, watching: "polling+notifications"|"polling"|"off", pollIntervalMs, devices: UsbDevice[], settings, modes: [{ mode, label, available, note }], staleForwardsCleared }` with `UsbDevice = { serial, model, product, adbState, status, message, appInstalled, appRunning, listening, devicePort, deviceId, deviceName, connected }`. `refresh_usb_devices` asks for a look now. The older `usb_list_devices` (`[{ serial, state, model }]`) still works and answers from the same data.
- `list_devices` and the `devices-changed` event carry the saved devices followed by attached tablets that are **not saved**, flagged `discovered: true` with id `usb:<serial>`. Every row also has `usb` (the `UsbDevice` of its serial, or null), `usbMode`, `usbModeSetting` (null = host default), `usbModeAvailable`, `preferredRoute`, `route` (`usb`/`wifi`/null) and `routes: { usb, wifi, usbAttached }`. All earlier fields are unchanged. The event is emitted when a device attaches, detaches or changes status, and when adb's state changes. `app_status.devices` lists saved devices only.
- `available_devices` → `{ devices: <discovered rows>, usb: <list_usb_devices>, network }` with `network = { state: off|starting|browsing|error, message, settings: { enabled, autoConnectSaved }, sinceMs, interfaces: [{ name, addresses }], devices: NetworkDevice[], rejected }` and `NetworkDevice = { id: "net:<deviceId>", deviceId, name, model, appVersion, proto, address, addresses, port, firstSeenMs, lastSeenMs, usbSerial, savedId }`. Entries with `savedId` are saved devices and are not offered again; `usbSerial` names the attached device that is the same one.
- `get_network_settings` / `set_network_settings({ enabled, autoConnectSaved })` (saved in `network_settings.json`); `add_network_device(id, connect?, autoConnect?)` saves a device found on the network and, with `connect`, dials it.
- `add_usb_device(serial, options?)` saves a detected tablet; `connect_usb_device(serial, options?)` saves and connects it (`connect_device("usb:<serial>")` does the same). `options = { name?, devicePort?, usbMode?, autoConnect? }`. A new device is named after its model until it reports its own name, and connects automatically from then on unless `autoConnect: false`. `set_usb_device_port(serial, port|null)` sets the tablet port of an unsaved device before its first connect. `set_device_usb_options(deviceId, usbMode?, preferredRoute?)`; `get_usb_settings` / `set_usb_settings({ autoConnect, autoConnectNew, defaultMode })` (saved in `usb_settings.json`).

**Connecting on plug-in.** When a serial becomes `ready`: a saved device the host is waiting for is dialed at once; a saved device with auto-connect is connected if the host setting `autoConnect` is on (default on); an unknown tablet is saved and connected only if `autoConnectNew` is on (default off). A device that is already connected is left alone.

**One device, two routes.** A tablet known by adb serial and by address (the two records are merged when it reports its `deviceId`, see `DeviceInfo`) is one device. With `preferredRoute: auto` it is dialed over USB while the cable is attached and over Wi‑Fi otherwise; when the cable is unplugged during a session the host redials it at its address, keeping the session configuration, and a running stream resumes as after any reconnect. `usb` and `wifi` never fall back to the other route. A session that is running over Wi‑Fi is not interrupted to move it onto a cable that is plugged in later.

**Forwards.** Each device's forward goes to its own tablet port (per device, default 1445). A forward is removed on disconnect, when the device is given up on, when its cable is unplugged, when the route moves to Wi‑Fi and when the host exits. The host records the forwards it makes in `usb_forwards.json`; at start it removes those of an earlier run that adb still has (same serial, local port and device port) and nothing else.

**USB modes.** Per device, with a host default (`usb_settings.json`, `defaultMode`): `auto` ("Automatic", the default for new devices and for the host default), `accessory` ("Direct USB accessory", Android Open Accessory, no USB debugging), `tether` ("USB tethering", plain TCP to the device over the network adapter USB tethering creates) and `adb` ("USB debugging bridge", `adb forward`). A device saved with an explicit mode keeps it. **Automatic** picks at connect time the best mode that is available for that device, in the order accessory, tethering, debugging bridge, from each transport's own availability report (`UsbTransport::availability(serial)`), and falls through to the next when a connect fails before it reports a failure. The event log records which mode was chosen and why better ones were skipped (code `usb.modeAuto`); device rows carry `usbMode: "auto"`, `usbModeResolved` (the mode in use or the one that would be used) and `usbModeNote`, and the UI shows "Automatic (using: debugging bridge)". The accessory transport uses the `pc/usb-accessory` library: it finds the device, switches it into accessory mode with the USB filter driver when that is installed and answering, else through the adb interface (needs USB debugging, and cannot be used while an adb server holds the device: the host never stops adb, reports "adb is holding the device; the debugging bridge mode is the working choice" and Automatic falls through), follows the re-enumeration, opens the bulk link, runs the `UDAC`/`UDAK` preamble of 7.3.1 and pumps the link to a loopback listener, answering and sending the control stream `FF` heartbeat and bye itself. The tethering transport is available only while a USB tethering adapter is up. An explicit mode that cannot be opened now fails with reason code `unreachable` and a message that says what is missing. The Driver view's "USB driver" section (`usb_driver_status`, `set_usb_driver_config`, `usb_driver_switch(serial, accessory)`) shows the filter driver (installed, running, version), whether the accessory WinUSB driver is bound, each attached device's mode, and the filter driver's configuration when it is present; this build does not install the driver. The boundary is the `UsbTransport` trait in `usb_transport.rs` (`open(owner, serial, device_port) -> UsbRoute { local_addr, … }`, `close(owner)`, `route_of(owner)`, `info()`, `availability(serial)`): a transport sets up the cable side and returns a loopback address the connection manager dials like any other.

**Per-device stream settings.** The host's stream settings (`host_settings.json`: codec, quality, frame rate cap, keyframe interval) are the defaults for every device. A device record may carry `stream: { codec?, quality?, refreshCapHz?, keyframeInterval? }`; a field that is absent follows the default. A session that is configured or started for a device uses its effective settings (override, else default). `set_device_stream_overrides(deviceId, overrides)` saves them (null resets a field); `list_devices` rows carry them as `streamOverrides`. The same record may carry `width` and `height` (both or neither) and `encoder` (`hardware` or `software`; absent is automatic). The stream size of a device is its `stream` size, else the display mode saved for it, else the current mode it reports (`DisplayCaps`, else `DeviceInfo`), else 2560x1600; `stream_to_device(deviceId)` configures and starts a session with it. *Frame rate*: the cap may be 1 to 480. A device's reported maximum bounds it: the highest refresh rate in its `DisplayCaps`, lowered to what its decoder for the codec is rated for at the stream size (`maxW x maxH x maxFpsAtMax` pixels per second) when that is less; without `DisplayCaps`, the `refreshHz` of its `DeviceInfo`; a device that reported nothing sets no bound. `refreshAuto` asks for that maximum. `manualMaxFps` with `refreshCapHz` ("Set the maximum frame rate manually") uses the value as it is, also above the report. Rows carry the result in `streamEffective` (`refreshCapHz`, `requestedFps`, `deviceMaxHz`, `deviceMaxSource`, `fpsLimitedByDevice`, `manualMaxFps`, `refreshAuto`). The source display and the encoder may lower the rate further in the stream layer.

**Per-device settings (one override model).** Host values are defaults; a device record overrides any of them and a field that is absent or null follows the default. Behaviour always uses the effective value of the device concerned.
- *Remote input and pen* (`input` in the device record, `input_settings.json` for the defaults): `enableInput` (master), `keyboard`, `touch`, `pen`, `penPressure`, `penPressureCurve` (0.25 to 4), `penPressureMin`/`penPressureMax` (percent), `penTilt`, `penEraser`, `penBarrel` (`barrel`, `eraser`, `ignore`), `palmRejection`, `palmLingerMs` (0 to 5000). The defaults ship with the master switch on and keyboard, touch and pen off, so nothing is injected until the owner turns a kind on. Each packet is handled with the effective settings of the device it came from. Palm rejection: touch from a device is ignored while that device's own pen is in range and for `palmLingerMs` after it leaves; another device's pen has no effect on it. The earlier per-device `inputPermissions` (which could only narrow the host switches) are migrated: a kind that was off becomes an override `false`. Commands: `get_input_settings`, `set_input_settings(settings)` (partial objects allowed), `set_device_input_overrides(deviceId, overrides)`; rows carry `inputOverrides` and the effective `inputSettings`.
- *Display*: `targetDisplayId` (the display captured for the device and the one its touch and pen map onto; absent is the session's display) and `displayMode { width, height, refreshHz }` (absent follows what the device reports). `set_device_display(deviceId, displayId, mode)`. Two devices may be saved with the same display; rows then name the others in `displayConflicts` and the UI says so. Limits of this build: the virtual display driver is asked for a number of displays only, so the host cannot create one display per device, set a display's mode or read or set the arrangement; the saved mode sets the stream size and caps the frame rate.
- *Settings sync*: `syncEnabled` (off: no profile exchange) and `syncMode`, `shared` (default; the one shared profile, `profile.json`) or `separate`: the host stores that device's profile in `device_profiles/<record id>.json`, offers and restores only that profile to it, never sends it the shared profile, and never adopts its profile as the shared one or forwards it to other devices. `set_device_sync_mode(deviceId, mode)`.

**Network discovery (announced by the Android app; browsed by the host when switched on).** The host never scans address ranges. For devices on Wi‑Fi to appear under "Available devices" the app registers a DNS‑SD service while it listens: type `_uberdisplay._tcp`, port = its listening port, TXT `id` (the 32 hex digit `deviceId` of `DeviceInfo`), `name` (friendly name), `model`, `ver` (app version), `proto` (handshake version, `4`).

The host side (`net_discovery.rs`, with the pure-Rust `mdns-sd` crate) is **off by default**: the setting "Find devices on the network automatically" (`network_settings.json`, Settings and the first-run guide) must be switched on. While it is off the host opens no mDNS socket and sends and listens for nothing; while it is on it browses the service type on the local interfaces. A resolved service is checked before it is kept: `id` must be 32 hexadecimal digits, the port 1 to 65535, TXT values at most 255 bytes, names are stripped of control and direction-override characters and cut to 64 characters, loopback, multicast, unspecified and link-local addresses are dropped, at most 8 addresses per device and at most 64 devices are kept; anything else is ignored and counted. A found device is matched against the saved devices by device id, else by address and port: a match is not listed again, and when it matched by id and its saved address or port no longer lead to it they are refreshed. A found device that is also attached over USB (same device id, or one of the addresses the device reports over the cable) is one entry with both routes; adding it saves the address and the adb serial in one record. Entries are removed when the service goes away, are asked for again when not heard of for two minutes, and are all dropped when discovery is switched off. With "Connect saved devices when they are found" (`autoConnectSaved`, off by default) a saved device that appears and is not connected is dialed once per appearance. State, interfaces and last-seen times are shown in Diagnostics and in the diagnostics report; found, lost, refreshed, rejected and auto-connect events go to the event log (`discovery.*`).

The Android app implements the announcing side (`transport/Discovery.kt`, `transport/DiscoveryAdvertiser.kt`, through `NsdManager`; no permission beyond `INTERNET`). It is **off by default**: the setting "Announce this device on the network" (`discovery_enabled`, Settings → Connection and the setup guide; not part of the synced profile) must be switched on, because the announcement carries the device's name and model. While on, the service is registered whenever the TCP listener runs and the chosen connection is Wi‑Fi/Ethernet or USB tethering; it is not registered for USB debugging or direct USB, when nothing listens, or when the device has no network address. The service name is the device name (else the model), cut to 63 bytes of UTF‑8; if the name is taken the system's renamed one (for example `Name (2)`) is used and shown. TXT `name` is the device name, else the model; every TXT entry is cut to 255 bytes. The service is registered again when the name, the port or the device's addresses change, and removed when the listener stops or the setting is switched off.

### Protocol implications
- Introduce a **session id / display id** concept in the vNext control plane so the PC can target configuration and stream selection per display/session.

---

## 8.2) PC-to-PC “Use Another PC as a Display” (Target)

UberDisplay must support using a second PC as a display endpoint by integrating a full receiver path into the PC app.

### Receiver modes
- **Fullscreen receiver**: present the stream in a low-latency fullscreen window on the receiving PC.
- **Virtual-display receiver (Windows)**: optionally render the received stream into a virtual display instance so other apps can “see” it as a monitor.

### High refresh rate support
- Receiver endpoints (PC and Android) must support high refresh rate presentation when hardware allows (e.g., **90/120/144/165/240 Hz**).
- The effective refresh rate must be **capability-driven**:
  - detect the target display’s supported refresh rates and current mode,
  - negotiate a target FPS/refresh with the host,
  - clamp to encoder/capture limits and transport conditions.
- Provide user controls:
  - `Auto` (use highest stable refresh),
  - explicit caps (60/90/120/144/165/240 where available),
  - “latency mode” preset that prioritizes input-to-photon time over absolute visual quality.
- Adaptive behavior:
  - If bandwidth/latency worsens, drop refresh rate smoothly (e.g., 120→90→60) before dropping resolution where appropriate.
  - Prefer consistent frame pacing; avoid unstable oscillation by using hysteresis and minimum hold times.

### Input forwarding (optional but recommended)
- Receiver PC can capture local input (mouse/keyboard/pen) and forward it back to the host PC.
- Must include clear UX for:
  - “capture input” vs “view only”,
  - an emergency escape (hotkey) to release input capture.

### Discovery & pairing
- Receiver PC participates in the same discovery/pairing mechanisms as Android:
  - auto-find, QR/pin pairing, and previously paired device lists.

### Security and performance
- Receiver PC must support the same encryption and adaptive streaming features as Android.
- Include jitter buffer controls (especially for Wi‑Fi/UDP) and performance telemetry.

### Backward compatibility
- If connecting to an older host/client, fall back to the legacy parameter set and disable unsupported adaptive features.

---

## 8) Settings / Preferences (Reference Keys)

Settings surfaced in `superdisplayded/app/src/main/res/xml/root_preferences.xml` and `PrefsKt`:

### Video
- `orientation` (list): default `landscape`.

### Input
- `stylus_type` (list): default `0`; value `2` enables SonarPen.
- `stylus_calibrate` (action): opens calibration UI (shown when relevant).
- `button_func` (dialog): packed action id; default `201` (none/neutral mapping).

### Action menu
- `session_menu_show` (switch): default `true`.
- `session_menu_modes` (multi-select): default from array resource.
- `session_menu_customize` (action): opens action menu editor.
- internal: `session_menu_active_crop` (int), `session_menu_onboarded` (bool).

### Connection
- `autoconnect` (switch): default `true`.

### Diagnostics
- `allow_error_reports` (switch): default is defined by the preferences UI (reference `root_preferences.xml` sets `true`, while code paths may still treat a missing key as `false`).

### Advanced
- `sampling` (list): default `0`.
- `quality` (seekbar 0–100): default `80`.
- `resolution` (list): host-driven entries expected.
- `framerate` (list): default `60`.
- `pref_force_software_encoder` (switch): default `false`.
- `test_id` (number): default `0` (controls decoder selection in reference).
- `ip_address` (info): displays device Wi‑Fi IP.
- `remain_connected` (switch, referenced): default `true`.

---

## 10) Diagnostics, Privacy, and Data Handling

### Diagnostics
- Diagnostics are toggleable via preference.
- When enabled, the reference uses Sentry DSN and records breadcrumbs for trace logs.

### Screenshots
- Client can save GL frames to `Pictures/mirror-client/<timestamp>.png`.

### Network exposure
- Wi‑Fi transport listens on a fixed port (`1445`).
- No authentication is implied by the protocol; LAN attackers could potentially connect and control behavior.

Recommended hardening for UberDisplay:
- Add pairing/authentication (PIN, QR, or shared secret) for Wi‑Fi sessions.
- Consider restricting Wi‑Fi server to foreground-only or same-subnet checks.

---

## 11) Performance & Reliability Requirements

- Target framerate: up to 120 FPS by default (host refresh cap setting, up to 240), never above the refresh rate of the captured display.
- Latency: prioritize low-latency decode/render; disable vsync where possible for presentation timing.
- Robustness:
  - time out on broken sockets,
  - surface recreation should not crash decode pipeline,
  - prevent send buffer overflow and enforce maximum packet size.

---

## 12) Compatibility Constraints (Reference)

- Android:
  - `minSdkVersion 21`
  - `targetSdkVersion 34`
  - `compileSdkVersion 34`
- Requires OpenGL ES 2.0.
- SonarPen requires microphone permission (`RECORD_AUDIO`).

---

## 13) Open Questions / To‑Dos for UberDisplay

These items cannot be fully specified from the client code alone:
- **Host-side `State` and `TakeScreenshot` payload formats**: client has placeholders but does not define them.
- **Exact `sendStart` payload**: `MirrorSession.sendStart()` is not decompiled in the reference; host/client start negotiation fields (quality/framerate/resolution/sampling/orientation/etc.) need confirmation from host source.
- **Security model**: decide on authentication/encryption for Wi-Fi.
- **Resolution list population**: reference UI expects a set of supported resolutions, likely delivered from host.

Additional items introduced by the target architecture:
- **PC capture pipeline**: choose capture tech per OS (Windows-first) and define supported encoders (hardware/software fallback).
- **Driver integration**: decide the exact API/IPC surface between the PC app and the Windows virtual display driver.
- **Cross-platform parity**: define what “virtual display” means on macOS/Linux (or explicitly scope it to Windows initially).

---

## 14) Traceability (Source References)

Key reference files that informed this spec:
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/Transport.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/TransportKt.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/MirrorClient.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/MirrorSession.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/Input.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/CanvasScaler.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/Pointer.java`
- `superdisplayded/app/src/main/java/com/kelocube/mirrorclient/ActionMenu.java`
- `superdisplayded/app/src/main/res/xml/root_preferences.xml`
- `superdisplayded/app/src/main/res/xml/accessory_filter.xml`
