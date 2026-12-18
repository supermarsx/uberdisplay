//! The accessory byte stream: bulk IN and bulk OUT as one duplex.
//!
//! Rules this module enforces, all of them consequences of how Android's
//! accessory gadget hands data to the app (see `PROTOCOL.md`):
//!
//! * No transfer to the tablet is larger than [`MAX_TRANSFER`] (16,384) bytes.
//!   The tablet's accessory driver hands the app at most 16,384 bytes per read.
//! * A transfer that is an exact multiple of the endpoint's packet size and
//!   shorter than 16,384 bytes is followed by a zero-length packet. Without
//!   it the tablet's read does not complete until more data arrives.
//! * Reads from the tablet always ask for 16,384 bytes.
//! * Every transfer to the tablet has a timeout. A timeout or any other write
//!   error closes the link: part of a packet may be on the wire, so the
//!   stream cannot be continued.
//! * [`LinkShutdown::shutdown`] cancels blocked reads and writes.
//!
//! The I/O itself is behind [`BulkIn`] and [`BulkOut`], so the chunking is
//! tested without hardware. `usb` implements them over the system USB stack.

use std::io::{self, Read, Write};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Largest transfer in either direction, in bytes.
pub const MAX_TRANSFER: usize = 16_384;

/// Default time allowed for one transfer to the tablet.
pub const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_millis(3000);

/// How often a blocked back end must look at the [`CancelFlag`].
pub const CANCEL_POLL: Duration = Duration::from_millis(100);

/// How a write that ends on a packet boundary is terminated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Termination {
    /// Send a zero-length packet after a transfer that is a multiple of the
    /// packet size and shorter than 16,384 bytes. A full 16,384-byte transfer
    /// needs none: it fills the tablet's read request exactly.
    #[default]
    ZeroLengthPacket,
    /// Send a zero-length packet after every transfer that is a multiple of
    /// the packet size, full 16,384-byte transfers included. This is what
    /// WinUSB's `SHORT_PACKET_TERMINATE` does.
    ZeroLengthPacketAlways,
    /// Never send a zero-length packet: hold back the last byte of such a
    /// transfer and send it on its own. For a device that turns out not to
    /// ignore zero-length packets.
    SplitShort,
}

/// One step of a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteStep {
    /// Send this range of the caller's buffer as one transfer.
    Data(Range<usize>),
    /// Send a zero-length packet.
    ZeroLengthPacket,
}

/// Splits a write of `len` bytes into transfers.
///
/// `max_packet` is the OUT endpoint's packet size (512 at high speed, 1024 at
/// SuperSpeed). An empty write produces no steps.
pub fn plan_write(len: usize, max_packet: usize, termination: Termination) -> Vec<WriteStep> {
    let max_packet = max_packet.max(1);
    let mut steps = Vec::with_capacity(len / MAX_TRANSFER + 2);
    let mut at = 0;
    while at < len {
        let n = (len - at).min(MAX_TRANSFER);
        let on_boundary = n.is_multiple_of(max_packet);
        let full = n == MAX_TRANSFER;
        match termination {
            Termination::SplitShort if on_boundary && !full && n > 1 => {
                steps.push(WriteStep::Data(at..at + n - 1));
                steps.push(WriteStep::Data(at + n - 1..at + n));
            }
            _ => {
                steps.push(WriteStep::Data(at..at + n));
                let zlp = match termination {
                    Termination::ZeroLengthPacket => on_boundary && !full,
                    Termination::ZeroLengthPacketAlways => on_boundary,
                    Termination::SplitShort => false,
                };
                if zlp {
                    steps.push(WriteStep::ZeroLengthPacket);
                }
            }
        }
        at += n;
    }
    steps
}

/// Shared "this link is closing" flag, handed to every blocking call.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// The bulk OUT endpoint (host to tablet).
pub trait BulkOut: Send {
    /// Packet size of the endpoint.
    fn max_packet_size(&self) -> usize;

    /// Sends `data` as exactly one transfer; an empty slice sends a
    /// zero-length packet. `data` is never longer than [`MAX_TRANSFER`].
    ///
    /// Must return `TimedOut` after `timeout`, and `ConnectionAborted` within
    /// about [`CANCEL_POLL`] of `cancel` being set, cancelling the transfer in
    /// both cases.
    fn write_transfer(
        &mut self,
        data: &[u8],
        timeout: Duration,
        cancel: &CancelFlag,
    ) -> io::Result<()>;
}

/// The bulk IN endpoint (tablet to host).
pub trait BulkIn: Send {
    /// Receives one transfer into `buf`, which is [`MAX_TRANSFER`] bytes long,
    /// and returns its length. Zero is a zero-length packet, not end of
    /// stream.
    ///
    /// With a `timeout`, returns `TimedOut` when nothing arrived; the request
    /// stays pending so that no data is lost, and the next call picks it up.
    /// Must return `ConnectionAborted` within about [`CANCEL_POLL`] of
    /// `cancel` being set.
    fn read_transfer(
        &mut self,
        buf: &mut [u8],
        timeout: Option<Duration>,
        cancel: &CancelFlag,
    ) -> io::Result<usize>;
}

impl<T: BulkOut + ?Sized> BulkOut for Box<T> {
    fn max_packet_size(&self) -> usize {
        (**self).max_packet_size()
    }
    fn write_transfer(&mut self, data: &[u8], timeout: Duration, cancel: &CancelFlag) -> io::Result<()> {
        (**self).write_transfer(data, timeout, cancel)
    }
}

impl<T: BulkIn + ?Sized> BulkIn for Box<T> {
    fn read_transfer(
        &mut self,
        buf: &mut [u8],
        timeout: Option<Duration>,
        cancel: &CancelFlag,
    ) -> io::Result<usize> {
        (**self).read_transfer(buf, timeout, cancel)
    }
}

fn closed_error() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "the accessory link is closed")
}

/// Reading half.
pub struct LinkReader<I: BulkIn> {
    pipe: I,
    cancel: CancelFlag,
    buf: Box<[u8]>,
    pos: usize,
    len: usize,
    timeout: Option<Duration>,
}

impl<I: BulkIn> LinkReader<I> {
    /// `None` (the default) blocks until data arrives or the link closes.
    /// A read that times out returns `TimedOut` and loses nothing.
    pub fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        self.timeout = timeout;
    }

    /// Bytes already received and not yet handed out.
    pub fn buffered(&self) -> usize {
        self.len - self.pos
    }
}

impl<I: BulkIn> Read for LinkReader<I> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        while self.pos == self.len {
            if self.cancel.is_cancelled() {
                return Err(closed_error());
            }
            // A zero-length transfer is not end of stream: go round again.
            self.len = self.pipe.read_transfer(&mut self.buf, self.timeout, &self.cancel)?;
            self.pos = 0;
        }
        let n = out.len().min(self.len - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Writing half.
///
/// Each `write` call is sent at once, as one or more transfers, and reports
/// the whole buffer as written. There is no internal buffering, so callers
/// should hand over whole protocol chunks, not single fields.
pub struct LinkWriter<O: BulkOut> {
    pipe: O,
    cancel: CancelFlag,
    timeout: Duration,
    termination: Termination,
}

impl<O: BulkOut> LinkWriter<O> {
    /// Time allowed for each transfer. Reaching it closes the link.
    pub fn set_write_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub fn set_termination(&mut self, termination: Termination) {
        self.termination = termination;
    }
}

impl<O: BulkOut> Write for LinkWriter<O> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(closed_error());
        }
        for step in plan_write(data.len(), self.pipe.max_packet_size(), self.termination) {
            let chunk: &[u8] = match &step {
                WriteStep::Data(range) => &data[range.clone()],
                WriteStep::ZeroLengthPacket => &[],
            };
            if let Err(e) = self.pipe.write_transfer(chunk, self.timeout, &self.cancel) {
                // Part of the buffer may be on the wire: the stream is over.
                self.cancel.cancel();
                return Err(e);
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Closes the link from any thread.
#[derive(Debug, Clone)]
pub struct LinkShutdown(CancelFlag);

impl LinkShutdown {
    /// Cancels blocked reads and writes; both halves then fail with
    /// `ConnectionAborted`. The USB interface is released when both halves
    /// are dropped. This does not take the tablet out of accessory mode:
    /// only unplugging does.
    pub fn shutdown(&self) {
        self.0.cancel();
    }

    pub fn is_shut_down(&self) -> bool {
        self.0.is_cancelled()
    }
}

/// The duplex. Use it whole as `Read + Write`, or [`split`](Self::split) it.
pub struct AccessoryLink<I: BulkIn, O: BulkOut> {
    reader: LinkReader<I>,
    writer: LinkWriter<O>,
}

/// A link whose back end is chosen at run time.
pub type DynLink = AccessoryLink<Box<dyn BulkIn>, Box<dyn BulkOut>>;

impl<I: BulkIn, O: BulkOut> AccessoryLink<I, O> {
    pub fn new(input: I, output: O) -> Self {
        Self::with_cancel(input, output, CancelFlag::new())
    }

    /// As [`new`](Self::new), sharing a flag the back end already watches.
    pub fn with_cancel(input: I, output: O, cancel: CancelFlag) -> Self {
        AccessoryLink {
            reader: LinkReader {
                pipe: input,
                cancel: cancel.clone(),
                buf: vec![0u8; MAX_TRANSFER].into_boxed_slice(),
                pos: 0,
                len: 0,
                timeout: None,
            },
            writer: LinkWriter {
                pipe: output,
                cancel,
                timeout: DEFAULT_WRITE_TIMEOUT,
                termination: Termination::default(),
            },
        }
    }

    pub fn shutdown_handle(&self) -> LinkShutdown {
        LinkShutdown(self.reader.cancel.clone())
    }

    pub fn reader(&mut self) -> &mut LinkReader<I> {
        &mut self.reader
    }

    pub fn writer(&mut self) -> &mut LinkWriter<O> {
        &mut self.writer
    }

    /// Separate halves for a reader thread and a writer thread.
    pub fn split(self) -> (LinkReader<I>, LinkWriter<O>, LinkShutdown) {
        let shutdown = LinkShutdown(self.reader.cancel.clone());
        (self.reader, self.writer, shutdown)
    }

    /// Erases the back end types.
    pub fn into_dyn(self) -> DynLink
    where
        I: 'static,
        O: 'static,
    {
        let AccessoryLink { reader, writer } = self;
        AccessoryLink {
            reader: LinkReader {
                pipe: Box::new(reader.pipe),
                cancel: reader.cancel,
                buf: reader.buf,
                pos: reader.pos,
                len: reader.len,
                timeout: reader.timeout,
            },
            writer: LinkWriter {
                pipe: Box::new(writer.pipe),
                cancel: writer.cancel,
                timeout: writer.timeout,
                termination: writer.termination,
            },
        }
    }
}

impl<I: BulkIn, O: BulkOut> Read for AccessoryLink<I, O> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.reader.read(out)
    }
}

impl<I: BulkIn, O: BulkOut> Write for AccessoryLink<I, O> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.writer.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

pub mod sim {
    //! A software stand-in for the tablet end of the cable, for tests here
    //! and in the host. It models the behaviour the rules above exist for:
    //! a tablet-side read completes on a short packet or when 16,384 bytes
    //! have arrived, zero-length packets carry no data, and an app read with a
    //! buffer smaller than what arrived loses the rest.

    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex};
    use std::time::Instant;

    #[derive(Default)]
    struct State {
        /// Bytes received for the tablet's current, not yet completed read.
        partial: Vec<u8>,
        /// Completed tablet-side reads, oldest first.
        completed: VecDeque<Vec<u8>>,
        /// Bytes dropped by app reads with too small a buffer.
        lost: usize,
        /// Every OUT transfer length, zero-length packets included.
        transfers: Vec<usize>,
        /// Transfers queued from the tablet to the host.
        to_host: VecDeque<Vec<u8>>,
        /// When set, OUT transfers block as if the tablet stopped reading.
        stalled: bool,
        detached: bool,
    }

    struct Shared {
        state: Mutex<State>,
        wake: Condvar,
        max_packet: usize,
    }

    /// The tablet side of a simulated link.
    #[derive(Clone)]
    pub struct SimTablet(Arc<Shared>);

    pub struct SimOut(Arc<Shared>);
    pub struct SimIn(Arc<Shared>);

    /// A simulated cable: the host's link and the tablet at the other end.
    pub fn pair(max_packet: usize) -> (AccessoryLink<SimIn, SimOut>, SimTablet) {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            max_packet,
        });
        (
            AccessoryLink::new(SimIn(shared.clone()), SimOut(shared.clone())),
            SimTablet(shared),
        )
    }

    impl SimTablet {
        /// The next completed tablet-side read, as the app would get it with
        /// a 16 KiB buffer. `None` when no read has completed.
        pub fn read(&self) -> Option<Vec<u8>> {
            self.0.state.lock().unwrap().completed.pop_front()
        }

        /// Everything the app could have read so far, concatenated.
        pub fn read_all(&self) -> Vec<u8> {
            let mut s = self.0.state.lock().unwrap();
            s.completed.drain(..).flatten().collect()
        }

        /// Bytes that arrived but sit in a read that has not completed: the
        /// app cannot see them until more data comes.
        pub fn stuck_bytes(&self) -> usize {
            self.0.state.lock().unwrap().partial.len()
        }

        /// As [`read`](Self::read) with an app buffer of `len` bytes: what does
        /// not fit is dropped, as on a real tablet.
        pub fn read_with_buffer(&self, len: usize) -> Option<Vec<u8>> {
            let mut s = self.0.state.lock().unwrap();
            let mut data = s.completed.pop_front()?;
            if data.len() > len {
                s.lost += data.len() - len;
                data.truncate(len);
            }
            Some(data)
        }

        /// Bytes dropped by reads with too small a buffer.
        pub fn lost_bytes(&self) -> usize {
            self.0.state.lock().unwrap().lost
        }

        /// Lengths of all transfers the host sent.
        pub fn transfer_lengths(&self) -> Vec<usize> {
            self.0.state.lock().unwrap().transfers.clone()
        }

        /// One write by the tablet app; it reaches the host as one transfer.
        pub fn write(&self, data: &[u8]) {
            assert!(data.len() <= MAX_TRANSFER);
            self.0.state.lock().unwrap().to_host.push_back(data.to_vec());
            self.0.wake.notify_all();
        }

        /// Makes host writes block, as when the app stops reading.
        pub fn set_stalled(&self, stalled: bool) {
            self.0.state.lock().unwrap().stalled = stalled;
            self.0.wake.notify_all();
        }

        /// Unplugs the cable.
        pub fn detach(&self) {
            self.0.state.lock().unwrap().detached = true;
            self.0.wake.notify_all();
        }
    }

    fn detached_error() -> io::Error {
        io::Error::new(io::ErrorKind::BrokenPipe, "the device disconnected")
    }

    impl BulkOut for SimOut {
        fn max_packet_size(&self) -> usize {
            self.0.max_packet
        }

        fn write_transfer(
            &mut self,
            data: &[u8],
            timeout: Duration,
            cancel: &CancelFlag,
        ) -> io::Result<()> {
            let deadline = Instant::now() + timeout;
            let mut s = self.0.state.lock().unwrap();
            loop {
                if s.detached {
                    return Err(detached_error());
                }
                if cancel.is_cancelled() {
                    return Err(closed_error());
                }
                if !s.stalled {
                    break;
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "write timed out"));
                }
                let wait = (deadline - now).min(Duration::from_millis(5));
                s = self.0.wake.wait_timeout(s, wait).unwrap().0;
            }
            s.transfers.push(data.len());
            let mps = self.0.max_packet;
            let mut packets: Vec<&[u8]> = data.chunks(mps).collect();
            if data.is_empty() {
                packets.push(&[]);
            }
            for packet in packets {
                s.partial.extend_from_slice(packet);
                if packet.len() < mps || s.partial.len() >= MAX_TRANSFER {
                    let done = std::mem::take(&mut s.partial);
                    // A zero-length packet on an empty read is thrown back.
                    if !done.is_empty() {
                        s.completed.push_back(done);
                    }
                }
            }
            Ok(())
        }
    }

    impl BulkIn for SimIn {
        fn read_transfer(
            &mut self,
            buf: &mut [u8],
            timeout: Option<Duration>,
            cancel: &CancelFlag,
        ) -> io::Result<usize> {
            let deadline = timeout.map(|t| Instant::now() + t);
            let mut s = self.0.state.lock().unwrap();
            loop {
                if let Some(t) = s.to_host.pop_front() {
                    buf[..t.len()].copy_from_slice(&t);
                    return Ok(t.len());
                }
                if s.detached {
                    return Err(detached_error());
                }
                if cancel.is_cancelled() {
                    return Err(closed_error());
                }
                if let Some(d) = deadline {
                    if Instant::now() >= d {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out"));
                    }
                }
                s = self
                    .0
                    .wake
                    .wait_timeout(s, Duration::from_millis(5))
                    .unwrap()
                    .0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn data_len(steps: &[WriteStep]) -> usize {
        steps
            .iter()
            .map(|s| match s {
                WriteStep::Data(r) => r.len(),
                WriteStep::ZeroLengthPacket => 0,
            })
            .sum()
    }

    fn any_termination() -> impl Strategy<Value = Termination> {
        prop_oneof![
            Just(Termination::ZeroLengthPacket),
            Just(Termination::ZeroLengthPacketAlways),
            Just(Termination::SplitShort),
        ]
    }

    fn any_packet_size() -> impl Strategy<Value = usize> {
        prop_oneof![Just(64usize), Just(512usize), Just(1024usize)]
    }

    /// Lengths that favour the interesting places: packet and transfer
    /// boundaries and their neighbours.
    fn any_len() -> impl Strategy<Value = usize> {
        prop_oneof![
            0usize..200_000,
            (0usize..200, 0usize..3).prop_map(|(k, d)| (k * 512 + d).saturating_sub(1)),
            (0usize..12, 0usize..3).prop_map(|(k, d)| (k * MAX_TRANSFER + d).saturating_sub(1)),
        ]
    }

    proptest! {
        #[test]
        fn plan_covers_the_buffer_in_order(len in any_len(), mps in any_packet_size(), t in any_termination()) {
            let steps = plan_write(len, mps, t);
            let mut at = 0;
            for step in &steps {
                if let WriteStep::Data(r) = step {
                    prop_assert_eq!(r.start, at);
                    prop_assert!(r.end > r.start, "empty data transfer");
                    at = r.end;
                }
            }
            prop_assert_eq!(at, len);
            prop_assert_eq!(data_len(&steps), len);
        }

        #[test]
        fn no_transfer_exceeds_16384(len in any_len(), mps in any_packet_size(), t in any_termination()) {
            for step in plan_write(len, mps, t) {
                if let WriteStep::Data(r) = step {
                    prop_assert!(r.len() <= MAX_TRANSFER);
                }
            }
        }

        #[test]
        fn zero_length_packets_follow_exact_multiples_only(len in any_len(), mps in any_packet_size(), t in any_termination()) {
            let steps = plan_write(len, mps, t);
            for (i, step) in steps.iter().enumerate() {
                let next_is_zlp = matches!(steps.get(i + 1), Some(WriteStep::ZeroLengthPacket));
                match step {
                    WriteStep::ZeroLengthPacket => {
                        prop_assert!(i > 0, "write starts with a zero-length packet");
                        match &steps[i - 1] {
                            WriteStep::Data(r) => prop_assert_eq!(r.len() % mps, 0),
                            WriteStep::ZeroLengthPacket => prop_assert!(false, "two in a row"),
                        }
                        prop_assert_ne!(t, Termination::SplitShort);
                    }
                    WriteStep::Data(r) => {
                        let on_boundary = r.len() % mps == 0;
                        let full = r.len() == MAX_TRANSFER;
                        match t {
                            Termination::ZeroLengthPacket =>
                                prop_assert_eq!(next_is_zlp, on_boundary && !full),
                            Termination::ZeroLengthPacketAlways =>
                                prop_assert_eq!(next_is_zlp, on_boundary),
                            Termination::SplitShort => {
                                prop_assert!(!next_is_zlp);
                                prop_assert!(!on_boundary || full, "unterminated {} bytes", r.len());
                            }
                        }
                    }
                }
            }
        }

        #[test]
        fn only_the_last_data_transfer_is_short(len in any_len(), mps in any_packet_size(), t in any_termination()) {
            let lens: Vec<usize> = plan_write(len, mps, t)
                .into_iter()
                .filter_map(|s| match s { WriteStep::Data(r) => Some(r.len()), _ => None })
                .collect();
            let full = len / MAX_TRANSFER;
            prop_assert!(lens.iter().take(full).all(|&n| n == MAX_TRANSFER));
            // At most two more: the remainder, split in two under SplitShort.
            prop_assert!(lens.len() - full <= 2);
        }

        /// The property the rules exist for: after every write, the simulated
        /// tablet app can read every byte, nothing waits for more data and
        /// nothing is lost.
        #[test]
        fn every_write_is_fully_readable_by_the_tablet(
            writes in proptest::collection::vec(any_len().prop_map(|n| n % 70_000), 1..6),
            mps in prop_oneof![Just(512usize), Just(1024usize)],
            t in any_termination(),
        ) {
            let (mut link, tablet) = sim::pair(mps);
            link.writer().set_termination(t);
            let mut expected = Vec::new();
            let mut seed = 7u8;
            for len in writes {
                let data: Vec<u8> = (0..len).map(|i| { seed = seed.wrapping_mul(31).wrapping_add(i as u8); seed }).collect();
                prop_assert_eq!(link.write(&data).unwrap(), len);
                expected.extend_from_slice(&data);
                prop_assert_eq!(tablet.stuck_bytes(), 0, "tablet read left waiting after {} bytes", len);
            }
            prop_assert!(tablet.transfer_lengths().iter().all(|&n| n <= MAX_TRANSFER));
            prop_assert_eq!(tablet.read_all(), expected);
        }
    }

    #[test]
    fn plan_examples() {
        use Termination as T;
        use WriteStep::{Data, ZeroLengthPacket as Zlp};
        assert_eq!(plan_write(0, 512, T::ZeroLengthPacket), vec![]);
        assert_eq!(plan_write(100, 512, T::ZeroLengthPacket), vec![Data(0..100)]);
        assert_eq!(
            plan_write(512, 512, T::ZeroLengthPacket),
            vec![Data(0..512), Zlp]
        );
        // 512 is not a packet multiple at SuperSpeed.
        assert_eq!(plan_write(512, 1024, T::ZeroLengthPacket), vec![Data(0..512)]);
        assert_eq!(plan_write(16_384, 512, T::ZeroLengthPacket), vec![Data(0..16_384)]);
        assert_eq!(
            plan_write(16_384, 512, T::ZeroLengthPacketAlways),
            vec![Data(0..16_384), Zlp]
        );
        assert_eq!(
            plan_write(16_385, 512, T::ZeroLengthPacket),
            vec![Data(0..16_384), Data(16_384..16_385)]
        );
        assert_eq!(
            plan_write(16_384 + 1024, 1024, T::ZeroLengthPacket),
            vec![Data(0..16_384), Data(16_384..17_408), Zlp]
        );
        assert_eq!(
            plan_write(1024, 512, T::SplitShort),
            vec![Data(0..1023), Data(1023..1024)]
        );
    }

    #[test]
    fn the_simulated_tablet_shows_why_the_rules_exist() {
        struct Raw(sim::SimOut);
        let (link, tablet) = sim::pair(512);
        let (_r, w, _s) = link.split();
        let mut raw = Raw(w.pipe);
        let cancel = CancelFlag::new();
        let t = Duration::from_secs(1);
        // An exact packet multiple with no zero-length packet: the app sees
        // nothing.
        raw.0.write_transfer(&[1u8; 1024], t, &cancel).unwrap();
        assert_eq!(tablet.read(), None);
        assert_eq!(tablet.stuck_bytes(), 1024);
        // The zero-length packet completes the read.
        raw.0.write_transfer(&[], t, &cancel).unwrap();
        assert_eq!(tablet.read().unwrap().len(), 1024);
        // A stray zero-length packet is not delivered as an empty read.
        raw.0.write_transfer(&[], t, &cancel).unwrap();
        assert_eq!(tablet.read(), None);
        // An app read with a small buffer loses the rest of what arrived.
        raw.0.write_transfer(&[2u8; 10], t, &cancel).unwrap();
        assert_eq!(tablet.read_with_buffer(4).unwrap(), vec![2u8; 4]);
        assert_eq!(tablet.lost_bytes(), 6);
        assert_eq!(tablet.read(), None);
    }

    #[test]
    fn reads_are_buffered_across_small_callers() {
        let (mut link, tablet) = sim::pair(512);
        tablet.write(&[1, 2, 3, 4, 5]);
        tablet.write(&[]); // zero-length packet from the tablet
        tablet.write(&[6, 7]);
        let mut two = [0u8; 2];
        link.read_exact(&mut two).unwrap();
        assert_eq!(two, [1, 2]);
        assert_eq!(link.reader().buffered(), 3);
        let mut five = [0u8; 5];
        link.read_exact(&mut five).unwrap();
        assert_eq!(five, [3, 4, 5, 6, 7]);
    }

    #[test]
    fn read_timeout_loses_nothing() {
        let (mut link, tablet) = sim::pair(512);
        link.reader().set_read_timeout(Some(Duration::from_millis(20)));
        let mut b = [0u8; 8];
        assert_eq!(link.read(&mut b).unwrap_err().kind(), io::ErrorKind::TimedOut);
        tablet.write(b"late");
        assert_eq!(link.read(&mut b).unwrap(), 4);
        assert_eq!(&b[..4], b"late");
    }

    #[test]
    fn write_timeout_closes_the_link() {
        let (link, tablet) = sim::pair(512);
        let (mut reader, mut writer, shutdown) = link.split();
        writer.set_write_timeout(Duration::from_millis(30));
        tablet.set_stalled(true);
        let err = writer.write(&[0u8; 100]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(shutdown.is_shut_down());
        tablet.set_stalled(false);
        assert_eq!(
            writer.write(&[0u8; 1]).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        assert_eq!(
            reader.read(&mut [0u8; 1]).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
    }

    #[test]
    fn shutdown_cancels_a_blocked_read_and_a_blocked_write() {
        let (link, tablet) = sim::pair(512);
        let (mut reader, mut writer, shutdown) = link.split();
        tablet.set_stalled(true);
        writer.set_write_timeout(Duration::from_secs(30));
        let r = std::thread::spawn(move || reader.read(&mut [0u8; 16]).map_err(|e| e.kind()));
        let w = std::thread::spawn(move || writer.write(&[0u8; 16]).map_err(|e| e.kind()));
        std::thread::sleep(Duration::from_millis(30));
        shutdown.shutdown();
        assert_eq!(r.join().unwrap(), Err(io::ErrorKind::ConnectionAborted));
        assert_eq!(w.join().unwrap(), Err(io::ErrorKind::ConnectionAborted));
    }

    #[test]
    fn detach_fails_both_halves() {
        let (mut link, tablet) = sim::pair(1024);
        tablet.detach();
        assert!(link.write(&[1]).is_err());
        assert!(link.read(&mut [0u8; 1]).is_err());
    }

    #[test]
    fn dyn_link_is_usable_as_read_write() {
        let (link, tablet) = sim::pair(512);
        let mut link: DynLink = link.into_dyn();
        fn takes_rw<T: Read + Write>(_: &mut T) {}
        takes_rw(&mut link);
        link.write_all(&[9u8; 2048]).unwrap();
        assert_eq!(tablet.transfer_lengths(), vec![2048, 0]);
        assert_eq!(tablet.read_all(), vec![9u8; 2048]);
    }
}
