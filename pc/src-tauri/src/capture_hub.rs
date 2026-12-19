//! One capture per source, shared by every stream that shows it.
//!
//! A source (a display, or a synthetic pattern) is captured by one thread, however many
//! devices watch it. The thread publishes the latest picture - a BGRA texture that stays on
//! the GPU, or BGRA bytes on the fallback path - and wakes its subscribers; each stream then
//! scales and encodes that picture for its own device. The capture starts with the first
//! subscriber and its thread is joined when the last one leaves.
//!
//! Display capture is DXGI desktop duplication kept on the GPU: the desktop image is copied
//! texture to texture, and only the few pixels under the mouse pointer are read back to draw
//! the pointer in. Duplication hands out a frame when the desktop changes, so the capture is
//! driven by the display at whatever rate it presents (a 240 Hz display gives up to 240
//! pictures a second; nothing is ever produced faster than the compositor presents).
//! Rotated outputs and outputs duplication cannot serve go through GDI as BGRA bytes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::timing::Signal;

/// What is captured.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceKey {
    /// A display by device name (`\\.\DISPLAY2`); `None` is the primary display.
    Display(Option<String>),
    /// A moving pattern made on the GPU at a fixed rate, for measuring the video path
    /// without depending on desktop activity.
    GpuPattern { width: u32, height: u32, hz: u32 },
    /// A source supplied by the caller of `subscribe_with` (tests).
    Named(String),
}

/// A captured picture.
#[derive(Clone)]
pub enum Picture {
    /// A BGRA texture on `gpu`. It is not written again for the next two pictures.
    #[cfg(windows)]
    Gpu {
        gpu: Arc<crate::gpu::GpuDevice>,
        texture: crate::gpu::Shared<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D>,
    },
    /// Tightly packed top-down BGRA.
    Cpu(Arc<Vec<u8>>),
}

#[derive(Clone)]
pub struct Frame {
    /// Counts the source's pictures from 1; two frames with the same number are the same
    /// picture.
    pub seq: u64,
    pub picture: Picture,
    pub width: u32,
    pub height: u32,
    pub captured_at: Instant,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceInfo {
    pub width: u32,
    pub height: u32,
    /// The rate the source produces pictures at; 0 when it has none of its own.
    pub refresh_hz: u32,
    /// "DXGI (GPU)", "GDI", "GPU pattern", ...
    pub path: String,
    /// Name of the graphics adapter the source is on, when it is on one.
    pub adapter: String,
}

#[derive(Debug, Clone, Default)]
pub struct HubStats {
    /// Pictures published since the capture started.
    pub frames: u64,
    pub timeouts: u32,
    pub access_lost: u32,
    pub failures: u32,
    /// Time the latest picture took to capture, in milliseconds.
    pub capture_ms: f32,
    pub subscribers: usize,
}

/// Makes a source's pictures. Lives on the capture thread only.
pub trait Producer {
    fn info(&self) -> SourceInfo;
    /// Waits up to `timeout` for a picture that differs from the previous one.
    fn produce(&mut self, timeout: Duration) -> Result<Option<Picture>, String>;
    /// Times the capture was lost and reopened.
    fn access_lost(&self) -> u32 {
        0
    }
}

struct State {
    frame: Option<Frame>,
    info: SourceInfo,
    error: Option<String>,
    listeners: Vec<(u64, Arc<Signal>)>,
    next_listener: u64,
    stats: HubStats,
}

struct Capture {
    state: Mutex<State>,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

fn registry() -> &'static Mutex<HashMap<SourceKey, Weak<Capture>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<SourceKey, Weak<Capture>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

static LIVE_CAPTURES: AtomicUsize = AtomicUsize::new(0);

/// Capture threads running right now.
pub fn live_captures() -> usize {
    LIVE_CAPTURES.load(Ordering::SeqCst)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A stream's hold on a capture. Dropping the last one stops the capture.
pub struct Subscription {
    key: SourceKey,
    capture: Arc<Capture>,
    id: u64,
}

impl Subscription {
    /// The newest picture, if the source has produced one.
    pub fn latest(&self) -> Option<Frame> {
        lock(&self.capture.state).frame.clone()
    }

    pub fn info(&self) -> SourceInfo {
        lock(&self.capture.state).info.clone()
    }

    /// Why the capture is not producing pictures at the moment, if it is not.
    pub fn error(&self) -> Option<String> {
        lock(&self.capture.state).error.clone()
    }

    pub fn stats(&self) -> HubStats {
        let state = lock(&self.capture.state);
        HubStats { subscribers: state.listeners.len(), ..state.stats.clone() }
    }

    /// Waits for the source's first picture.
    pub fn wait_first(&self, timeout: Duration) -> Result<Frame, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(frame) = self.latest() {
                return Ok(frame);
            }
            if Instant::now() >= deadline {
                return Err(self
                    .error()
                    .unwrap_or_else(|| "the source produced no picture in time".to_string()));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let thread = {
            let mut registry = lock(registry());
            let mut state = lock(&self.capture.state);
            state.listeners.retain(|(id, _)| *id != self.id);
            if !state.listeners.is_empty() {
                return;
            }
            self.capture.stop.store(true, Ordering::SeqCst);
            let is_this = registry
                .get(&self.key)
                .is_some_and(|entry| std::ptr::eq(entry.as_ptr(), Arc::as_ptr(&self.capture)));
            if is_this {
                registry.remove(&self.key);
            }
            lock(&self.capture.thread).take()
        };
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

/// Subscribes to a display or pattern source, starting its capture if nobody watches it yet.
/// `signal` is set whenever a new picture (or an error) is published.
pub fn subscribe(key: &SourceKey, signal: Arc<Signal>) -> Result<Subscription, String> {
    let source = key.clone();
    subscribe_with(key, signal, move || open_producer(&source))
}

/// As `subscribe`, with the producer made by `factory` (on the capture thread) when the
/// source is not being captured yet.
pub fn subscribe_with<F>(key: &SourceKey, signal: Arc<Signal>, factory: F) -> Result<Subscription, String>
where
    F: FnOnce() -> Result<Box<dyn Producer>, String> + Send + 'static,
{
    let mut registry = lock(registry());
    if let Some(capture) = registry.get(key).and_then(Weak::upgrade) {
        if !capture.stop.load(Ordering::SeqCst) {
            let id = {
                let mut state = lock(&capture.state);
                state.next_listener += 1;
                let id = state.next_listener;
                state.listeners.push((id, signal.clone()));
                id
            };
            // The picture that is already there is news to this subscriber.
            signal.set();
            return Ok(Subscription { key: key.clone(), capture, id });
        }
    }

    let capture = Arc::new(Capture {
        state: Mutex::new(State {
            frame: None,
            info: SourceInfo::default(),
            error: None,
            listeners: vec![(1, signal)],
            next_listener: 1,
            stats: HubStats::default(),
        }),
        stop: AtomicBool::new(false),
        thread: Mutex::new(None),
    });
    let (ready_tx, ready_rx) = mpsc::channel::<Result<SourceInfo, String>>();
    let shared = capture.clone();
    let thread = std::thread::Builder::new()
        .name("uberdisplay-capture".to_string())
        .spawn(move || {
            LIVE_CAPTURES.fetch_add(1, Ordering::SeqCst);
            let _resolution = crate::timing::TimerResolution::acquire();
            crate::timing::raise_thread_priority();
            match factory() {
                Ok(producer) => {
                    let _ = ready_tx.send(Ok(producer.info()));
                    run_capture(&shared, producer);
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                }
            }
            LIVE_CAPTURES.fetch_sub(1, Ordering::SeqCst);
        })
        .map_err(|err| format!("could not start the capture thread: {err}"))?;
    match ready_rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(info)) => {
            lock(&capture.state).info = info;
            *lock(&capture.thread) = Some(thread);
            registry.insert(key.clone(), Arc::downgrade(&capture));
            Ok(Subscription { key: key.clone(), capture, id: 1 })
        }
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            capture.stop.store(true, Ordering::SeqCst);
            Err("the capture did not start in time".to_string())
        }
    }
}

fn run_capture(capture: &Capture, mut producer: Box<dyn Producer>) {
    let mut seq = 0u64;
    while !capture.stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        match producer.produce(Duration::from_millis(100)) {
            Ok(Some(picture)) => {
                let now = Instant::now();
                let info = producer.info();
                seq += 1;
                let mut state = lock(&capture.state);
                state.frame = Some(Frame {
                    seq,
                    picture,
                    width: info.width,
                    height: info.height,
                    captured_at: now,
                });
                state.info = info;
                state.error = None;
                state.stats.frames = seq;
                state.stats.access_lost = producer.access_lost();
                state.stats.capture_ms = (now - started).as_secs_f32() * 1000.0;
                for (_, listener) in &state.listeners {
                    listener.set();
                }
            }
            Ok(None) => {
                let mut state = lock(&capture.state);
                state.stats.timeouts = state.stats.timeouts.saturating_add(1);
                state.error = None;
            }
            Err(err) => {
                {
                    let mut state = lock(&capture.state);
                    state.stats.failures = state.stats.failures.saturating_add(1);
                    state.stats.access_lost = producer.access_lost();
                    state.error = Some(err);
                    for (_, listener) in &state.listeners {
                        listener.set();
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(not(windows))]
fn open_producer(_key: &SourceKey) -> Result<Box<dyn Producer>, String> {
    Err("screen capture is only available on Windows".to_string())
}

#[cfg(windows)]
fn open_producer(key: &SourceKey) -> Result<Box<dyn Producer>, String> {
    match key {
        SourceKey::Display(target) => Ok(Box::new(imp::DisplayProducer::open(target.clone())?)),
        SourceKey::GpuPattern { width, height, hz } => {
            Ok(Box::new(imp::PatternProducer::open(*width, *height, *hz)?))
        }
        SourceKey::Named(name) => Err(format!("source {name} has no producer")),
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
    use windows::Win32::Graphics::Dxgi::{
        IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_DESC, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO,
        DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR,
        DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
    };

    use super::{Picture, Producer, SourceInfo};
    use crate::capture::{current_mode, grab_display, open_output, CursorOverlay};
    use crate::gpu::{GpuDevice, Shared};

    /// Pictures a subscriber may still be reading while newer ones are made.
    const RING: usize = 3;
    /// Failed reopen attempts before a display is captured through GDI instead.
    const REOPEN_ATTEMPTS_BEFORE_GDI: u32 = 20;
    /// GDI copies are expensive; they are not made faster than this.
    const GDI_MAX_HZ: u32 = 60;

    fn hr(context: &str, err: windows::core::Error) -> String {
        format!("{context} failed: 0x{:08x}", err.code().0 as u32)
    }

    struct GpuCapture {
        gpu: Arc<GpuDevice>,
        duplication: IDXGIOutputDuplication,
        ring: Vec<ID3D11Texture2D>,
        next: usize,
        /// The ring texture that was published last.
        current: Option<usize>,
        /// The desktop pixels the pointer covers in the published texture, and where.
        under_pointer: Option<((u32, u32, u32, u32), Vec<u8>)>,
        staging: ID3D11Texture2D,
        staging_size: (u32, u32),
        width: u32,
        height: u32,
        refresh_hz: u32,
        has_image: bool,
        pointer_visible: bool,
        pointer_at: (i32, i32),
        pointer_shape: Option<CursorOverlay>,
        shape_buffer: Vec<u8>,
        patch: Vec<u8>,
    }

    impl GpuCapture {
        fn open(target: Option<&str>) -> Result<Self, String> {
            let (adapter, output, info) = open_output(target)?;
            if info.rotated {
                return Err("rotated outputs are captured through GDI".to_string());
            }
            let gpu = GpuDevice::for_adapter(&adapter)?;
            if !gpu.has_video_processor() {
                return Err("the display's adapter has no video processor".to_string());
            }
            let output1: IDXGIOutput1 = output.cast().map_err(|err| hr("IDXGIOutput1", err))?;
            let duplication = unsafe { output1.DuplicateOutput(&gpu.device) }
                .map_err(|err| hr("DuplicateOutput", err))?;
            let mut desc = DXGI_OUTDUPL_DESC::default();
            unsafe { duplication.GetDesc(&mut desc) };
            let (width, height) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
            if width == 0 || height == 0 {
                return Err("duplicated output has no size".to_string());
            }
            let rate = desc.ModeDesc.RefreshRate;
            let refresh_hz = if rate.Denominator > 0 {
                ((rate.Numerator as f64 / rate.Denominator as f64).round() as u32).max(1)
            } else {
                info.refresh_hz
            };
            let mut ring = Vec::with_capacity(RING);
            for _ in 0..RING {
                ring.push(gpu.bgra_texture(width, height)?);
            }
            Ok(Self {
                current: None,
                under_pointer: None,
                staging: gpu.bgra_staging(64, 64)?,
                staging_size: (64, 64),
                gpu,
                duplication,
                ring,
                next: 0,
                width,
                height,
                refresh_hz,
                has_image: false,
                pointer_visible: false,
                pointer_at: (0, 0),
                pointer_shape: None,
                shape_buffer: Vec::new(),
                patch: Vec::new(),
            })
        }

        fn read_pointer_shape(&mut self, size: u32) {
            self.shape_buffer.resize(size as usize, 0);
            let mut required = 0u32;
            let mut info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            let ok = unsafe {
                self.duplication.GetFramePointerShape(
                    size,
                    self.shape_buffer.as_mut_ptr() as *mut _,
                    &mut required,
                    &mut info,
                )
            }
            .is_ok();
            if !ok {
                return;
            }
            let pitch = info.Pitch as usize;
            let data = &self.shape_buffer;
            let kind = info.Type as i32;
            self.pointer_shape = if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 {
                CursorOverlay::from_color(info.Width, info.Height, pitch, data)
            } else if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 {
                CursorOverlay::from_masked_color(info.Width, info.Height, pitch, data)
            } else if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 {
                CursorOverlay::from_monochrome(info.Width, info.Height, pitch, data)
            } else {
                None
            };
        }

        /// Draws the pointer into `target`, which holds the desktop image without it, and
        /// remembers the pixels it covers.
        fn draw_pointer(&mut self, target: &ID3D11Texture2D) {
            self.under_pointer = None;
            if !self.pointer_visible {
                return;
            }
            let Some(mut overlay) = self.pointer_shape.clone() else { return };
            overlay.x = self.pointer_at.0;
            overlay.y = self.pointer_at.1;
            let Some(rect) = overlay.visible_rect(self.width, self.height) else { return };
            let (x, y, w, h) = rect;
            if w > self.staging_size.0 || h > self.staging_size.1 {
                let size = (w.max(self.staging_size.0), h.max(self.staging_size.1));
                match self.gpu.bgra_staging(size.0, size.1) {
                    Ok(staging) => {
                        self.staging = staging;
                        self.staging_size = size;
                    }
                    Err(_) => return,
                }
            }
            // Only the pixels under the pointer leave the GPU.
            if self.gpu.read_bgra(target, &self.staging, x, y, w, h, &mut self.patch).is_ok() {
                self.under_pointer = Some((rect, self.patch.clone()));
                overlay.draw_into(&mut self.patch, rect);
                self.gpu.write_bgra(target, x, y, w, h, &self.patch);
            }
        }

        fn produce(&mut self, timeout: Duration) -> windows::core::Result<Option<ID3D11Texture2D>> {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let timeout_ms = timeout.as_millis().clamp(1, 500) as u32;
            match unsafe { self.duplication.AcquireNextFrame(timeout_ms, &mut info, &mut resource) } {
                Ok(()) => {}
                Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(err) => return Err(err),
            }
            let mut changed = false;
            if info.LastMouseUpdateTime != 0 {
                let position = info.PointerPosition;
                let visible = position.Visible.as_bool();
                let at = (position.Position.x, position.Position.y);
                if visible != self.pointer_visible || (visible && at != self.pointer_at) {
                    changed = true;
                }
                self.pointer_visible = visible;
                if visible {
                    self.pointer_at = at;
                }
            }
            if info.PointerShapeBufferSize > 0 {
                self.read_pointer_shape(info.PointerShapeBufferSize);
                changed |= self.pointer_visible;
            }
            // One copy per picture: the desktop image goes straight into the texture that
            // is published. When only the pointer moved, the published picture is copied
            // and the pixels the pointer covered are put back first.
            let index = self.next;
            let target = self.ring[index].clone();
            let mut copy_error = None;
            let mut copied = false;
            if info.LastPresentTime != 0 || !self.has_image {
                match resource.as_ref().map(|resource| resource.cast::<ID3D11Texture2D>()) {
                    Some(Ok(texture)) => {
                        unsafe { self.gpu.context.CopyResource(&target, &texture) };
                        self.has_image = true;
                        self.under_pointer = None;
                        copied = true;
                        changed = true;
                    }
                    Some(Err(err)) => copy_error = Some(err),
                    None => {}
                }
            }
            drop(resource);
            unsafe {
                let _ = self.duplication.ReleaseFrame();
            }
            if let Some(err) = copy_error {
                return Err(err);
            }
            if !changed || !self.has_image {
                return Ok(None);
            }
            if !copied {
                let Some(current) = self.current else { return Ok(None) };
                unsafe { self.gpu.context.CopyResource(&target, &self.ring[current]) };
                if let Some(((x, y, w, h), pixels)) = self.under_pointer.take() {
                    self.gpu.write_bgra(&target, x, y, w, h, &pixels);
                }
            }
            self.current = Some(index);
            self.next = (index + 1) % self.ring.len();
            self.draw_pointer(&target);
            Ok(Some(target))
        }
    }

    struct GdiCapture {
        target: Option<String>,
        size: (u32, u32),
        refresh_hz: u32,
        buffer: Vec<u8>,
        published: Option<Arc<Vec<u8>>>,
        next_at: Instant,
    }

    impl GdiCapture {
        fn open(target: Option<&str>) -> Result<Self, String> {
            let (width, height, hz) =
                current_mode(target).ok_or_else(|| "the display has no current mode".to_string())?;
            if width == 0 || height == 0 {
                return Err("the display has no size".to_string());
            }
            Ok(Self {
                target: target.map(str::to_string),
                size: (width, height),
                refresh_hz: hz.clamp(1, GDI_MAX_HZ),
                buffer: Vec::new(),
                published: None,
                next_at: Instant::now(),
            })
        }

        fn produce(&mut self, timeout: Duration) -> Result<Option<Picture>, String> {
            let deadline = Instant::now() + timeout;
            if self.next_at > deadline {
                crate::timing::sleep_until(deadline);
                return Ok(None);
            }
            crate::timing::sleep_until(self.next_at);
            self.next_at = Instant::now() + Duration::from_secs_f64(1.0 / self.refresh_hz as f64);
            if let Some((width, height, _)) = current_mode(self.target.as_deref()) {
                if (width, height) != self.size && width > 0 && height > 0 {
                    self.size = (width, height);
                    self.published = None;
                }
            }
            grab_display(self.target.as_deref(), self.size.0, self.size.1, &mut self.buffer)?;
            if self.published.as_ref().is_some_and(|published| **published == self.buffer) {
                return Ok(None);
            }
            let picture = Arc::new(self.buffer.clone());
            self.published = Some(picture.clone());
            Ok(Some(Picture::Cpu(picture)))
        }
    }

    enum Backend {
        Gpu(GpuCapture),
        Gdi(GdiCapture),
        Lost { attempts: u32 },
    }

    /// Captures one display, reopening the capture when the system takes it away (mode
    /// changes, the secure desktop, a driver reset).
    pub struct DisplayProducer {
        target: Option<String>,
        backend: Backend,
        access_lost: u32,
        info: SourceInfo,
    }

    impl DisplayProducer {
        pub fn open(target: Option<String>) -> Result<Self, String> {
            let adapter = open_output(target.as_deref()).map(|(_, _, info)| info.adapter)?;
            let backend = match GpuCapture::open(target.as_deref()) {
                Ok(capture) => Backend::Gpu(capture),
                Err(_) => Backend::Gdi(GdiCapture::open(target.as_deref())?),
            };
            let mut producer = Self {
                target,
                backend,
                access_lost: 0,
                info: SourceInfo { adapter, ..SourceInfo::default() },
            };
            producer.refresh_info();
            Ok(producer)
        }

        fn refresh_info(&mut self) {
            match &self.backend {
                Backend::Gpu(capture) => {
                    self.info.width = capture.width;
                    self.info.height = capture.height;
                    self.info.refresh_hz = capture.refresh_hz;
                    self.info.path = "DXGI (GPU)".to_string();
                    self.info.adapter = capture.gpu.adapter_name.clone();
                }
                Backend::Gdi(capture) => {
                    self.info.width = capture.size.0;
                    self.info.height = capture.size.1;
                    self.info.refresh_hz = capture.refresh_hz;
                    self.info.path = "GDI".to_string();
                }
                Backend::Lost { .. } => {}
            }
        }
    }

    impl Producer for DisplayProducer {
        fn info(&self) -> SourceInfo {
            self.info.clone()
        }

        fn access_lost(&self) -> u32 {
            self.access_lost
        }

        fn produce(&mut self, timeout: Duration) -> Result<Option<Picture>, String> {
            let result = match &mut self.backend {
                Backend::Gpu(capture) => match capture.produce(timeout) {
                    Ok(Some(texture)) => Ok(Some(Picture::Gpu {
                        gpu: capture.gpu.clone(),
                        texture: Shared(texture),
                    })),
                    Ok(None) => Ok(None),
                    Err(err) => {
                        // Access lost, a mode change, a removed device: all are answered by
                        // opening the duplication again.
                        self.access_lost = self.access_lost.saturating_add(1);
                        self.backend = Backend::Lost { attempts: 0 };
                        Err(hr("desktop duplication", err))
                    }
                },
                Backend::Gdi(capture) => capture.produce(timeout),
                Backend::Lost { attempts } => {
                    let attempts = *attempts + 1;
                    match GpuCapture::open(self.target.as_deref()) {
                        Ok(capture) => {
                            self.backend = Backend::Gpu(capture);
                            Ok(None)
                        }
                        Err(err) if attempts >= REOPEN_ATTEMPTS_BEFORE_GDI => {
                            match GdiCapture::open(self.target.as_deref()) {
                                Ok(capture) => {
                                    self.backend = Backend::Gdi(capture);
                                    Ok(None)
                                }
                                Err(_) => {
                                    self.backend = Backend::Lost { attempts };
                                    Err(err)
                                }
                            }
                        }
                        Err(err) => {
                            self.backend = Backend::Lost { attempts };
                            Err(err)
                        }
                    }
                }
            };
            self.refresh_info();
            result
        }
    }

    /// A moving pattern drawn into GPU textures at a fixed rate.
    pub struct PatternProducer {
        gpu: Arc<GpuDevice>,
        base: ID3D11Texture2D,
        ring: Vec<ID3D11Texture2D>,
        next: usize,
        width: u32,
        height: u32,
        hz: u32,
        tick: u64,
        next_at: Instant,
        band: Vec<u8>,
        seed: u32,
    }

    impl PatternProducer {
        pub fn open(width: u32, height: u32, hz: u32) -> Result<Self, String> {
            if width < 64 || height < 64 {
                return Err("the pattern needs at least 64x64 pixels".to_string());
            }
            let gpu = GpuDevice::default_adapter()?;
            if !gpu.has_video_processor() {
                return Err("the graphics adapter has no video processor".to_string());
            }
            let base = gpu.bgra_texture(width, height)?;
            // A desktop-like still: flat panels with a few gradients.
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            for y in 0..height as usize {
                let row = &mut pixels[y * width as usize * 4..][..width as usize * 4];
                for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                    let panel = (x * 6 / width as usize + y * 4 / height as usize) as u8;
                    pixel[0] = 40 + panel * 17;
                    pixel[1] = (x * 200 / width as usize) as u8 + 20;
                    pixel[2] = (y * 200 / height as usize) as u8 + 20;
                    pixel[3] = 255;
                }
            }
            gpu.write_bgra(&base, 0, 0, width, height, &pixels);
            let mut ring = Vec::with_capacity(RING);
            for _ in 0..RING {
                ring.push(gpu.bgra_texture(width, height)?);
            }
            Ok(Self {
                gpu,
                base,
                ring,
                next: 0,
                width,
                height,
                hz: hz.max(1),
                tick: 0,
                next_at: Instant::now(),
                band: Vec::new(),
                seed: 0x1234_5678,
            })
        }
    }

    impl Producer for PatternProducer {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                width: self.width,
                height: self.height,
                refresh_hz: self.hz,
                path: "GPU pattern".to_string(),
                adapter: self.gpu.adapter_name.clone(),
            }
        }

        fn produce(&mut self, timeout: Duration) -> Result<Option<Picture>, String> {
            let deadline = Instant::now() + timeout;
            if self.next_at > deadline {
                crate::timing::sleep_until(deadline);
                return Ok(None);
            }
            crate::timing::sleep_until(self.next_at);
            let period = Duration::from_secs_f64(1.0 / self.hz as f64);
            // Keep the cadence; after a stall start again from now.
            self.next_at = (self.next_at + period).max(Instant::now() - period);
            self.tick += 1;

            let target = self.ring[self.next].clone();
            self.next = (self.next + 1) % self.ring.len();
            unsafe { self.gpu.context.CopyResource(&target, &self.base) };
            // A bar that sweeps down the picture, and a block of noise that moves with it:
            // motion for the encoder to work on, like a window being dragged.
            let band_height = 48u32.min(self.height / 4);
            let band_width = (self.width / 2) & !1;
            self.band.resize(band_width as usize * band_height as usize * 4, 255);
            for pixel in self.band.chunks_exact_mut(4) {
                self.seed ^= self.seed << 13;
                self.seed ^= self.seed >> 17;
                self.seed ^= self.seed << 5;
                pixel[0] = self.seed as u8;
                pixel[1] = (self.seed >> 8) as u8;
                pixel[2] = (self.seed >> 16) as u8;
            }
            let travel = (self.height - band_height) as u64;
            let y = ((self.tick * 6) % travel.max(1)) as u32;
            let x = ((self.tick * 10) % (self.width - band_width).max(1) as u64) as u32;
            self.gpu.write_bgra(&target, x, y, band_width, band_height, &self.band);
            Ok(Some(Picture::Gpu { gpu: self.gpu.clone(), texture: Shared(target) }))
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A producer that makes a small CPU picture every `period`, counting how many exist.
    pub struct FakeProducer {
        pub width: u32,
        pub height: u32,
        pub period: Duration,
        pub made: Arc<AtomicUsize>,
        pub alive: Arc<AtomicUsize>,
        pub fail_after: Option<usize>,
    }

    impl FakeProducer {
        pub fn new(period: Duration, made: Arc<AtomicUsize>, alive: Arc<AtomicUsize>) -> Self {
            alive.fetch_add(1, Ordering::SeqCst);
            Self { width: 64, height: 32, period, made, alive, fail_after: None }
        }
    }

    impl Drop for FakeProducer {
        fn drop(&mut self) {
            self.alive.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl Producer for FakeProducer {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                width: self.width,
                height: self.height,
                refresh_hz: (1.0 / self.period.as_secs_f64()).round() as u32,
                path: "Fake".to_string(),
                adapter: String::new(),
            }
        }

        fn produce(&mut self, _timeout: Duration) -> Result<Option<Picture>, String> {
            crate::timing::sleep_until(Instant::now() + self.period);
            let count = self.made.fetch_add(1, Ordering::SeqCst) + 1;
            if self.fail_after.is_some_and(|limit| count > limit) {
                return Err("the fake source broke".to_string());
            }
            let mut pixels = vec![0u8; (self.width * self.height * 4) as usize];
            for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                let value = (index + count * 7) as u8;
                pixel.copy_from_slice(&[value, value.wrapping_mul(3), value.wrapping_add(90), 255]);
            }
            Ok(Some(Picture::Cpu(Arc::new(pixels))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::FakeProducer;
    use super::*;

    fn fake(
        name: &str,
        signal: &Arc<Signal>,
        made: &Arc<AtomicUsize>,
        alive: &Arc<AtomicUsize>,
    ) -> Subscription {
        let (made, alive) = (made.clone(), alive.clone());
        subscribe_with(&SourceKey::Named(name.to_string()), signal.clone(), move || {
            Ok(Box::new(FakeProducer::new(Duration::from_millis(2), made, alive)) as Box<dyn Producer>)
        })
        .unwrap()
    }

    #[test]
    fn two_subscribers_share_one_capture() {
        let made = Arc::new(AtomicUsize::new(0));
        let alive = Arc::new(AtomicUsize::new(0));
        let (first_signal, second_signal) = (Arc::new(Signal::new()), Arc::new(Signal::new()));
        let first = fake("hub-shared", &first_signal, &made, &alive);
        let second = fake("hub-shared", &second_signal, &made, &alive);
        assert_eq!(alive.load(Ordering::SeqCst), 1, "one producer for both");
        assert_eq!(first.stats().subscribers, 2);

        // Both are woken for the same picture.
        let frame = first.wait_first(Duration::from_secs(2)).unwrap();
        assert!(first_signal.wait_until(Instant::now() + Duration::from_secs(1)));
        assert!(second_signal.wait_until(Instant::now() + Duration::from_secs(1)));
        std::thread::sleep(Duration::from_millis(30));
        let (a, b) = (first.latest().unwrap(), second.latest().unwrap());
        assert!(a.seq >= frame.seq && a.seq.abs_diff(b.seq) <= 20);
        if let (Picture::Cpu(a_pixels), Picture::Cpu(b_pixels), true) = (&a.picture, &b.picture, a.seq == b.seq) {
            assert!(Arc::ptr_eq(a_pixels, b_pixels), "the same picture, not a copy each");
        }
        assert_eq!((a.width, a.height), (64, 32));

        // The capture outlives the first subscriber and ends with the last.
        drop(first);
        assert_eq!(alive.load(Ordering::SeqCst), 1);
        let before = made.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(30));
        assert!(made.load(Ordering::SeqCst) > before, "still capturing for the second");
        drop(second);
        assert_eq!(alive.load(Ordering::SeqCst), 0, "producer dropped with the last subscriber");
    }

    #[test]
    fn different_sources_get_their_own_capture_and_restart_cleanly() {
        let made = Arc::new(AtomicUsize::new(0));
        let alive = Arc::new(AtomicUsize::new(0));
        let signal = Arc::new(Signal::new());
        let one = fake("hub-one", &signal, &made, &alive);
        let two = fake("hub-two", &signal, &made, &alive);
        assert_eq!(alive.load(Ordering::SeqCst), 2);
        drop(one);
        drop(two);
        assert_eq!(alive.load(Ordering::SeqCst), 0);
        // Start and stop over and over: every capture thread is joined.
        for _ in 0..25 {
            let subscription = fake("hub-cycle", &signal, &made, &alive);
            subscription.wait_first(Duration::from_secs(2)).unwrap();
            drop(subscription);
            assert_eq!(alive.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn a_failing_source_reports_its_error_and_a_failed_start_leaves_nothing() {
        let signal = Arc::new(Signal::new());
        let failed = subscribe_with(&SourceKey::Named("hub-nostart".to_string()), signal.clone(), || {
            Err("no such display".to_string())
        });
        assert_eq!(failed.err().as_deref(), Some("no such display"));

        let made = Arc::new(AtomicUsize::new(0));
        let alive = Arc::new(AtomicUsize::new(0));
        let (made_in, alive_in) = (made.clone(), alive.clone());
        let subscription = subscribe_with(&SourceKey::Named("hub-breaks".to_string()), signal, move || {
            let mut producer = FakeProducer::new(Duration::from_millis(1), made_in, alive_in);
            producer.fail_after = Some(3);
            Ok(Box::new(producer) as Box<dyn Producer>)
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while subscription.error().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(subscription.error().as_deref(), Some("the fake source broke"));
        assert!(subscription.latest().is_some(), "the last good picture is kept");
        assert!(subscription.stats().failures >= 1);
        drop(subscription);
        assert_eq!(alive.load(Ordering::SeqCst), 0);
    }
}
