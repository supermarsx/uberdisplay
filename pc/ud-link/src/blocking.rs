//! The same link for callers without an async runtime: plain threads on the
//! host, and a JNI wrapper on Android.
//!
//! Every call here is an ordinary function on owned types with no generics
//! or lifetimes. Calls that wait take a timeout in milliseconds. The async
//! work runs on a small runtime owned by this crate ([`runtime`]). Do not
//! call the waiting functions from inside an async task.
//!
//! [`handle`] keeps objects in a table and hands out `u64` handles, for
//! wrappers that can only hold a number (a Java `long`).

use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::Duration;

use crate::config::{DialTarget, DialerConfig, ListenerConfig, VideoMode};
use crate::error::LinkError;
use crate::fec::FecLevel;
use crate::feedback::LinkFeedback;
use crate::link::{self, ChannelClass, LinkInfo, Received, Rejection};
use crate::wire::ReceiverReport;

/// The runtime behind the blocking API: two worker threads named
/// `ud-link`, started on first use and kept for the life of the process.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ud-link")
            .enable_all()
            .build()
            .expect("the ud-link runtime could not start")
    })
}

fn duration(timeout_ms: u32) -> Duration {
    Duration::from_millis(u64::from(timeout_ms))
}

/// The listening side (the device).
pub struct Listener {
    inner: link::Listener,
}

impl Listener {
    /// Binds the UDP socket and starts accepting.
    pub fn bind(config: ListenerConfig) -> Result<Self, LinkError> {
        let _guard = runtime().enter();
        Ok(Self { inner: link::Listener::bind(config)? })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, LinkError> {
        self.inner.local_addr()
    }

    /// Waits up to `timeout_ms` for the next authenticated link;
    /// `LinkError::Timeout` when none came.
    pub fn accept(&self, timeout_ms: u32) -> Result<Link, LinkError> {
        runtime().block_on(async {
            match tokio::time::timeout(duration(timeout_ms), self.inner.accept()).await {
                Ok(result) => result.map(|inner| Link { inner }),
                Err(_) => Err(LinkError::Timeout),
            }
        })
    }

    /// Connection attempts turned away since the last call.
    pub fn take_rejections(&self) -> Vec<Rejection> {
        self.inner.take_rejections()
    }

    /// Stops listening and closes the active link.
    pub fn close(&self) {
        self.inner.close();
    }
}

/// The dialing side (the host). One UDP socket for all devices.
pub struct Dialer {
    inner: link::Dialer,
}

impl Dialer {
    pub fn new(config: DialerConfig) -> Result<Self, LinkError> {
        let _guard = runtime().enter();
        Ok(Self { inner: link::Dialer::new(config)? })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, LinkError> {
        self.inner.local_addr()
    }

    /// Connects and authenticates within `timeout_ms`.
    pub fn dial(&self, target: &DialTarget, timeout_ms: u32) -> Result<Link, LinkError> {
        runtime().block_on(self.inner.dial(target, duration(timeout_ms))).map(|inner| Link { inner })
    }

    /// Tries the addresses in order, each for at most `per_attempt_ms`;
    /// returns the link and the address that answered.
    pub fn dial_any(&self, addrs: &[SocketAddr], target: &DialTarget, per_attempt_ms: u32) -> Result<(Link, SocketAddr), LinkError> {
        runtime().block_on(self.inner.dial_any(addrs, target, duration(per_attempt_ms))).map(|(inner, addr)| (Link { inner }, addr))
    }

    /// Closes every link of this dialer.
    pub fn close(&self) {
        self.inner.close();
    }
}

/// An established link. Clone it to use it from several threads (one
/// receiving, others sending).
#[derive(Clone, Debug)]
pub struct Link {
    inner: link::Link,
}

impl Link {
    /// The async link underneath.
    pub fn as_async(&self) -> &link::Link {
        &self.inner
    }

    pub fn info(&self) -> LinkInfo {
        self.inner.info()
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    pub fn close_reason(&self) -> Option<LinkError> {
        self.inner.close_reason()
    }

    pub fn close(&self, code: u32, reason: &str) {
        self.inner.close(code, reason);
    }

    /// Queues a packet on a channel; never waits. See
    /// [`link::Link::send`].
    pub fn send(&self, class: ChannelClass, packet: &[u8]) -> Result<(), LinkError> {
        self.inner.send(class, packet)
    }

    /// Hands a frame to the link; never waits. Returns its `frameSeq`.
    pub fn send_frame(&self, flags: u8, epoch: u32, capture_ts_100ns: u64, data: &[u8]) -> Result<u32, LinkError> {
        self.inner.send_frame(flags, epoch, capture_ts_100ns, data)
    }

    /// Waits up to `timeout_ms` for the next packet. `Ok(None)` when none
    /// came in time; an error once the link is closed.
    pub fn recv(&self, timeout_ms: u32) -> Result<Option<Received>, LinkError> {
        runtime().block_on(async {
            match tokio::time::timeout(duration(timeout_ms), self.inner.recv()).await {
                Ok(result) => result.map(Some),
                Err(_) => Ok(None),
            }
        })
    }

    pub fn cancel_stale_frames(&self) -> u32 {
        self.inner.cancel_stale_frames()
    }

    pub fn set_video_mode(&self, mode: VideoMode) {
        self.inner.set_video_mode(mode);
    }

    pub fn set_fec(&self, level: FecLevel) {
        self.inner.set_fec(level);
    }

    pub fn report_decoder(&self, queue_depth: u16, late_frames_total: u32) {
        self.inner.report_decoder(queue_depth, late_frames_total);
    }

    pub fn feedback(&self) -> LinkFeedback {
        self.inner.feedback()
    }

    pub fn receiver_report(&self) -> ReceiverReport {
        self.inner.receiver_report()
    }

    pub fn max_datagram_packet(&self) -> usize {
        self.inner.max_datagram_packet()
    }
}

/// Objects by number, for wrappers that cannot hold a Rust value. Handles
/// are never 0 and never reused within a process.
pub mod handle {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};

    use super::{Dialer, Link, Listener};
    use crate::config::{DialTarget, DialerConfig, ListenerConfig};
    use crate::error::LinkError;

    enum Entry {
        Listener(Arc<Listener>),
        Dialer(Arc<Dialer>),
        Link(Link),
    }

    fn table() -> &'static Mutex<HashMap<u64, Entry>> {
        static TABLE: OnceLock<Mutex<HashMap<u64, Entry>>> = OnceLock::new();
        TABLE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn insert(entry: Entry) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        table().lock().unwrap().insert(id, entry);
        id
    }

    fn unknown() -> LinkError {
        LinkError::Invalid("unknown handle".into())
    }

    /// Opens a listener and returns its handle.
    pub fn open_listener(config: ListenerConfig) -> Result<u64, LinkError> {
        Ok(insert(Entry::Listener(Arc::new(Listener::bind(config)?))))
    }

    /// Opens a dialer and returns its handle.
    pub fn open_dialer(config: DialerConfig) -> Result<u64, LinkError> {
        Ok(insert(Entry::Dialer(Arc::new(Dialer::new(config)?))))
    }

    /// Waits for the next link on a listener and returns the link's handle.
    pub fn accept(listener: u64, timeout_ms: u32) -> Result<u64, LinkError> {
        let listener = self::listener(listener).ok_or_else(unknown)?;
        Ok(insert(Entry::Link(listener.accept(timeout_ms)?)))
    }

    /// Dials a device and returns the link's handle.
    pub fn dial(dialer: u64, target: &DialTarget, timeout_ms: u32) -> Result<u64, LinkError> {
        let dialer = self::dialer(dialer).ok_or_else(unknown)?;
        Ok(insert(Entry::Link(dialer.dial(target, timeout_ms)?)))
    }

    pub fn listener(handle: u64) -> Option<Arc<Listener>> {
        match table().lock().unwrap().get(&handle) {
            Some(Entry::Listener(listener)) => Some(listener.clone()),
            _ => None,
        }
    }

    pub fn dialer(handle: u64) -> Option<Arc<Dialer>> {
        match table().lock().unwrap().get(&handle) {
            Some(Entry::Dialer(dialer)) => Some(dialer.clone()),
            _ => None,
        }
    }

    /// The link behind a handle; call its methods directly.
    pub fn link(handle: u64) -> Option<Link> {
        match table().lock().unwrap().get(&handle) {
            Some(Entry::Link(link)) => Some(link.clone()),
            _ => None,
        }
    }

    /// Closes and forgets whatever the handle names. False when it names
    /// nothing.
    pub fn close(handle: u64) -> bool {
        let entry = table().lock().unwrap().remove(&handle);
        match entry {
            Some(Entry::Listener(listener)) => listener.close(),
            Some(Entry::Dialer(dialer)) => dialer.close(),
            Some(Entry::Link(link)) => link.close(crate::error::close_code::NORMAL, "closed"),
            None => return false,
        }
        true
    }
}
