//! Datagram video mode ("UDP" in the settings): a frame is cut into QUIC
//! DATAGRAM fragments with Reed-Solomon parity; the receiver asks again for
//! what parity cannot rebuild, for as long as the frame can still be in
//! time, and otherwise gives the frame up.
//!
//! Both halves are state machines with the clock passed in, so they are
//! tested without sockets.

use std::collections::{BTreeMap, HashSet, VecDeque};

use crate::error::LinkError;
use crate::fec;
use crate::wire::{seq_after, FragmentHeader, FrameHeader, Nack, FRAGMENT_OVERHEAD, FRAME_HEADER_LEN};

/// Most data fragments in one frame.
pub const MAX_DATA_FRAGMENTS: usize = 16_384;

/// A frame cut into datagrams.
#[derive(Debug)]
pub struct FragmentedFrame {
    pub frame_seq: u32,
    /// Complete datagrams (kind byte, fragment header, body): the data
    /// fragments first, then the parity fragments.
    pub datagrams: Vec<Vec<u8>>,
    pub data_count: usize,
    pub parity_count: usize,
}

/// Cuts `header ‖ data` into fragments that fit `max_datagram` bytes and
/// adds `fec_percent` parity.
///
/// The frame bytes are split into `k` shards of one even length `S`; the
/// last is zero-padded for the parity computation but sent at its true
/// length.
pub fn fragment_frame(header: &FrameHeader, data: &[u8], max_datagram: usize, fec_percent: u8) -> Result<FragmentedFrame, LinkError> {
    if max_datagram < FRAGMENT_OVERHEAD + 2 {
        return Err(LinkError::TooLarge { size: data.len(), limit: 0 });
    }
    let room = (max_datagram - FRAGMENT_OVERHEAD) & !1;
    let total = FRAME_HEADER_LEN + data.len();
    let data_count = total.div_ceil(room);
    if data_count > MAX_DATA_FRAGMENTS {
        return Err(LinkError::TooLarge { size: data.len(), limit: MAX_DATA_FRAGMENTS * room - FRAME_HEADER_LEN });
    }
    // Spread the bytes evenly so the padding of the last shard stays small.
    let shard_len = (total.div_ceil(data_count) + 1) & !1;
    let parity_count = fec::parity_count(fec_percent, data_count);

    let mut blob = Vec::with_capacity(data_count * shard_len);
    blob.extend_from_slice(&header.encode());
    blob.extend_from_slice(data);
    let last_len = total - (data_count - 1) * shard_len;
    blob.resize(data_count * shard_len, 0);

    let mut datagrams = Vec::with_capacity(data_count + parity_count);
    let fragment = |index: usize, body: &[u8]| {
        let mut datagram = Vec::with_capacity(FRAGMENT_OVERHEAD + body.len());
        FragmentHeader {
            epoch: header.epoch as u16,
            frame_seq: header.frame_seq,
            frag_index: index as u16,
            frag_count: data_count as u16,
            parity_count: parity_count as u8,
        }
        .encode_into(&mut datagram);
        datagram.extend_from_slice(body);
        datagram
    };
    for (index, shard) in blob.chunks(shard_len).enumerate() {
        let body = if index == data_count - 1 { &shard[..last_len] } else { shard };
        datagrams.push(fragment(index, body));
    }
    if parity_count > 0 {
        let shards: Vec<Vec<u8>> = blob.chunks(shard_len).map(<[u8]>::to_vec).collect();
        for (index, shard) in fec::encode_parity(&shards, parity_count)?.iter().enumerate() {
            datagrams.push(fragment(data_count + index, shard));
        }
    }
    Ok(FragmentedFrame { frame_seq: header.frame_seq, datagrams, data_count, parity_count })
}

// ---------------------------------------------------------------------------
// Sender side: remember recent frames and answer NACKs
// ---------------------------------------------------------------------------

/// Tuning of [`DgramTx`].
#[derive(Debug, Clone, Copy)]
pub struct DgramTxConfig {
    /// A fragment is sent again only while its frame is younger than this.
    pub retransmit_deadline_us: u64,
    /// How often one fragment may be sent again.
    pub max_resends_per_fragment: u8,
    /// How many recent frames are kept for retransmission.
    pub keep_frames: usize,
}

impl Default for DgramTxConfig {
    fn default() -> Self {
        Self { retransmit_deadline_us: 100_000, max_resends_per_fragment: 8, keep_frames: 32 }
    }
}

struct SentFrame {
    frame_seq: u32,
    sent_at_us: u64,
    data: Vec<Vec<u8>>,
    resends: Vec<u8>,
}

/// The sender's memory of recent frames.
pub struct DgramTx {
    config: DgramTxConfig,
    frames: VecDeque<SentFrame>,
    /// Fragments sent again, NACKs honoured, NACKs that came too late.
    pub retransmits: u64,
    pub nacks: u64,
    pub nacks_too_late: u64,
    /// Parity fragments produced.
    pub fec_sent: u64,
}

impl DgramTx {
    pub fn new(config: DgramTxConfig) -> Self {
        Self { config, frames: VecDeque::new(), retransmits: 0, nacks: 0, nacks_too_late: 0, fec_sent: 0 }
    }

    /// Restarts a frame's retransmit clock: call when its fragments really
    /// start to leave, if that can be later than `remember` (a queue in
    /// front of the wire). Without this a frame that waited in the queue
    /// would be refused retransmission while the receiver still wants it.
    pub fn mark_sent(&mut self, frame_seq: u32, now_us: u64) {
        if let Some(frame) = self.frames.iter_mut().find(|frame| frame.frame_seq == frame_seq) {
            frame.sent_at_us = now_us;
        }
    }

    /// Remembers a frame that is about to be sent.
    pub fn remember(&mut self, frame: &FragmentedFrame, now_us: u64) {
        self.fec_sent += frame.parity_count as u64;
        self.frames.push_back(SentFrame {
            frame_seq: frame.frame_seq,
            sent_at_us: now_us,
            data: frame.datagrams[..frame.data_count].to_vec(),
            resends: vec![0; frame.data_count],
        });
        while self.frames.len() > self.config.keep_frames.max(1) {
            self.frames.pop_front();
        }
    }

    /// Forgets everything (stale frames were cancelled).
    pub fn clear(&mut self) {
        self.frames.clear();
    }

    /// The datagrams to send again for a NACK; empty when the frame is too
    /// old to still be in time, or no longer remembered.
    pub fn on_nack(&mut self, nack: &Nack, now_us: u64) -> Vec<Vec<u8>> {
        self.nacks += 1;
        let Some(frame) = self.frames.iter_mut().find(|frame| frame.frame_seq == nack.frame_seq) else {
            self.nacks_too_late += 1;
            return Vec::new();
        };
        if now_us.saturating_sub(frame.sent_at_us) > self.config.retransmit_deadline_us {
            self.nacks_too_late += 1;
            return Vec::new();
        }
        let mut out = Vec::new();
        for index in nack.indices() {
            let index = usize::from(index);
            if index < frame.data.len() && frame.resends[index] < self.config.max_resends_per_fragment {
                frame.resends[index] += 1;
                out.push(frame.data[index].clone());
            }
        }
        self.retransmits += out.len() as u64;
        out
    }
}

// ---------------------------------------------------------------------------
// Receiver side: reassembly, parity, NACKs, deadlines
// ---------------------------------------------------------------------------

/// Tuning of [`DgramRx`].
#[derive(Debug, Clone, Copy)]
pub struct DgramRxConfig {
    /// A frame not complete this long after its first fragment is given up.
    pub frame_deadline_us: u64,
    /// Bounds of the reorder wait `RTT / 2`.
    pub min_reorder_wait_us: u64,
    pub max_reorder_wait_us: u64,
    /// Frames in reassembly at once; the oldest is given up beyond this.
    pub max_frames: usize,
    /// Largest access unit accepted.
    pub max_frame_bytes: usize,
}

impl Default for DgramRxConfig {
    fn default() -> Self {
        Self {
            frame_deadline_us: 100_000,
            min_reorder_wait_us: 1_000,
            max_reorder_wait_us: 5_000,
            max_frames: 32,
            max_frame_bytes: crate::wire::DEFAULT_MAX_PACKET,
        }
    }
}

struct Assembly {
    epoch: u16,
    data_count: usize,
    parity_count: usize,
    /// Length of every shard but the last data shard; known from any
    /// fragment other than that one.
    shard_len: Option<usize>,
    data: Vec<Option<Vec<u8>>>,
    parity: Vec<Option<Vec<u8>>>,
    have_data: usize,
    have_parity: usize,
    first_us: u64,
    last_us: u64,
    last_nack_us: Option<u64>,
    /// The end of the frame is known to have passed: its last fragment or a
    /// fragment of a later frame arrived.
    tail_seen: bool,
}

/// What the receiver wants done after a fragment or a clock tick.
#[derive(Debug, Default)]
pub struct DgramRxOutput {
    /// Frames that are whole (in completion order, not sequence order).
    pub completed: Vec<(FrameHeader, Vec<u8>)>,
    /// Frames given up on.
    pub lost: Vec<u32>,
    /// NACK datagrams to send.
    pub nacks: Vec<Nack>,
}

/// Running totals of the receiver.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DgramRxStats {
    pub fragments_received: u64,
    pub fragments_duplicate: u64,
    /// Data fragments rebuilt from parity.
    pub fec_recovered: u64,
    /// Frames completed only thanks to parity.
    pub frames_fec: u64,
    pub nacks_sent: u64,
    pub frames_completed: u64,
    pub frames_lost: u64,
}

/// A frame known only from the gap it left: no fragment of it arrived.
struct Missing {
    noticed_us: u64,
    last_nack_us: Option<u64>,
}

/// Most frames of one gap that are tracked as missing.
const MAX_GAP: u32 = 64;

/// The receiver's reassembly state.
pub struct DgramRx {
    config: DgramRxConfig,
    frames: BTreeMap<u32, Assembly>,
    /// Frames skipped over by a later frame's fragment.
    missing: BTreeMap<u32, Missing>,
    /// Frames already completed or given up, so late fragments are ignored.
    finished: HashSet<u32>,
    finished_order: VecDeque<u32>,
    highest_seen: Option<u32>,
    pub stats: DgramRxStats,
}

impl DgramRx {
    pub fn new(config: DgramRxConfig) -> Self {
        Self {
            config,
            frames: BTreeMap::new(),
            missing: BTreeMap::new(),
            finished: HashSet::new(),
            finished_order: VecDeque::new(),
            highest_seen: None,
            stats: DgramRxStats::default(),
        }
    }

    /// True while a frame is in reassembly, i.e. [`DgramRx::poll`] should
    /// keep being called.
    pub fn has_pending(&self) -> bool {
        !self.frames.is_empty() || !self.missing.is_empty()
    }

    fn reorder_wait(&self, rtt_us: u64) -> u64 {
        (rtt_us / 2).clamp(self.config.min_reorder_wait_us, self.config.max_reorder_wait_us)
    }

    fn finish(&mut self, frame_seq: u32) {
        self.frames.remove(&frame_seq);
        self.missing.remove(&frame_seq);
        if self.finished.insert(frame_seq) {
            self.finished_order.push_back(frame_seq);
            if self.finished_order.len() > 512 {
                if let Some(old) = self.finished_order.pop_front() {
                    self.finished.remove(&old);
                }
            }
        }
    }

    /// One fragment datagram arrived.
    pub fn on_fragment(&mut self, header: FragmentHeader, body: &[u8], now_us: u64, rtt_us: u64) -> DgramRxOutput {
        let mut out = DgramRxOutput::default();
        self.stats.fragments_received += 1;
        let seq = header.frame_seq;
        if self.finished.contains(&seq) {
            self.stats.fragments_duplicate += 1;
            return out;
        }

        // A fragment of a later frame means every earlier frame has been
        // sent in full.
        if self.highest_seen.is_none_or(|highest| seq_after(seq, highest)) {
            // Frames between the last one seen and this one left no
            // fragment at all (so far). Nothing is assumed about frames
            // before the first one seen: they may have travelled on streams.
            let gap = self.highest_seen.map_or(0, |highest| seq.wrapping_sub(highest.wrapping_add(1)).min(MAX_GAP));
            for back in 1..=gap {
                let skipped = seq.wrapping_sub(back);
                if !self.frames.contains_key(&skipped) && !self.finished.contains(&skipped) {
                    self.missing.entry(skipped).or_insert(Missing { noticed_us: now_us, last_nack_us: None });
                }
            }
            self.highest_seen = Some(seq);
            for (other, assembly) in self.frames.iter_mut() {
                if seq_after(seq, *other) {
                    assembly.tail_seen = true;
                }
            }
        }
        // A fragment after all: the frame is in reassembly from here on, on
        // the clock that started when the gap was noticed.
        let noticed_us = self.missing.remove(&seq).map(|missing| missing.noticed_us);

        let data_count = usize::from(header.frag_count);
        let parity_count = usize::from(header.parity_count);
        let index = usize::from(header.frag_index);
        if data_count > MAX_DATA_FRAGMENTS || body.is_empty() {
            return out;
        }
        let tail_seen = self.highest_seen.is_some_and(|highest| seq_after(highest, seq));
        let assembly = self.frames.entry(seq).or_insert_with(|| Assembly {
            epoch: header.epoch,
            data_count,
            parity_count,
            shard_len: None,
            data: vec![None; data_count],
            parity: vec![None; parity_count],
            have_data: 0,
            have_parity: 0,
            first_us: noticed_us.unwrap_or(now_us),
            last_us: now_us,
            last_nack_us: None,
            tail_seen,
        });
        if assembly.data_count != data_count || assembly.parity_count != parity_count || assembly.epoch != header.epoch {
            // Does not belong to the frame the first fragment described.
            return out;
        }

        let is_last_data = index == data_count - 1;
        if !is_last_data {
            match assembly.shard_len {
                None => assembly.shard_len = Some(body.len()),
                Some(len) if len != body.len() => return out,
                Some(_) => {}
            }
        }
        if assembly.shard_len.is_some_and(|len| body.len() > len || len % 2 != 0) {
            return out;
        }
        if index < data_count {
            if assembly.data[index].is_some() {
                self.stats.fragments_duplicate += 1;
                return out;
            }
            assembly.data[index] = Some(body.to_vec());
            assembly.have_data += 1;
        } else {
            let parity_index = index - data_count;
            if assembly.parity[parity_index].is_some() {
                self.stats.fragments_duplicate += 1;
                return out;
            }
            assembly.parity[parity_index] = Some(body.to_vec());
            assembly.have_parity += 1;
        }
        assembly.last_us = now_us;
        if index == data_count + parity_count - 1 {
            assembly.tail_seen = true;
        }

        self.try_complete(seq, &mut out);
        self.poll_into(now_us, rtt_us, &mut out);
        out
    }

    fn try_complete(&mut self, seq: u32, out: &mut DgramRxOutput) {
        let Some(assembly) = self.frames.get_mut(&seq) else { return };
        if assembly.have_data + assembly.have_parity < assembly.data_count {
            return;
        }
        let mut rebuilt = 0;
        if assembly.have_data < assembly.data_count {
            // Parity shards all have the full length, so it is known here.
            let Some(shard_len) = assembly.shard_len else { return };
            for shard in assembly.data.iter_mut().flatten() {
                shard.resize(shard_len, 0);
            }
            match fec::reconstruct(&mut assembly.data, &assembly.parity, shard_len) {
                Ok(count) => rebuilt = count,
                Err(_) => {
                    self.stats.frames_lost += 1;
                    out.lost.push(seq);
                    self.finish(seq);
                    return;
                }
            }
        }

        let mut blob = Vec::with_capacity(assembly.data.iter().flatten().map(Vec::len).sum());
        for shard in assembly.data.iter().flatten() {
            blob.extend_from_slice(shard);
        }
        let header = FrameHeader::decode(&blob).filter(|header| {
            let total = FRAME_HEADER_LEN + header.len as usize;
            header.frame_seq == seq
                && header.epoch as u16 == assembly.epoch
                && header.len as usize <= self.config.max_frame_bytes
                && total <= blob.len()
        });
        match header {
            Some(header) => {
                blob.truncate(FRAME_HEADER_LEN + header.len as usize);
                blob.drain(..FRAME_HEADER_LEN);
                self.stats.frames_completed += 1;
                self.stats.fec_recovered += rebuilt as u64;
                if rebuilt > 0 {
                    self.stats.frames_fec += 1;
                }
                out.completed.push((header, blob));
            }
            None => {
                self.stats.frames_lost += 1;
                out.lost.push(seq);
            }
        }
        self.finish(seq);
    }

    /// Advances the clock: sends NACKs that are due and gives up frames
    /// past their deadline. Call every few milliseconds while
    /// [`DgramRx::has_pending`].
    pub fn poll(&mut self, now_us: u64, rtt_us: u64) -> DgramRxOutput {
        let mut out = DgramRxOutput::default();
        self.poll_into(now_us, rtt_us, &mut out);
        out
    }

    fn poll_into(&mut self, now_us: u64, rtt_us: u64, out: &mut DgramRxOutput) {
        let reorder_wait = self.reorder_wait(rtt_us);
        let renack_after = (rtt_us + 2 * reorder_wait).max(4_000);
        let mut expired = Vec::new();

        for (seq, assembly) in self.frames.iter_mut() {
            if now_us.saturating_sub(assembly.first_us) >= self.config.frame_deadline_us {
                expired.push(*seq);
                continue;
            }
            let quiet_for = now_us.saturating_sub(assembly.last_us);
            // Without a sign that the frame's end has passed, wait longer:
            // a sender held by its congestion window resumes within about
            // one round trip.
            let wait = if assembly.tail_seen { reorder_wait } else { (2 * reorder_wait).max(rtt_us + reorder_wait) };
            if quiet_for < wait {
                continue;
            }
            if assembly.last_nack_us.is_some_and(|last| now_us.saturating_sub(last) < renack_after) {
                continue;
            }
            let need = assembly.data_count.saturating_sub(assembly.have_data + assembly.have_parity);
            if need == 0 {
                continue;
            }
            // Ask for exactly as many data fragments as are still needed.
            let wanted: Vec<u16> =
                assembly.data.iter().enumerate().filter(|(_, shard)| shard.is_none()).map(|(index, _)| index as u16).take(need).collect();
            let mut rest = wanted.as_slice();
            while let Some(nack) = Nack::for_indices(assembly.epoch, *seq, rest) {
                let covered = nack.indices().len();
                out.nacks.push(nack);
                self.stats.nacks_sent += 1;
                rest = &rest[covered.min(rest.len())..];
                if rest.is_empty() || covered == 0 {
                    break;
                }
            }
            assembly.last_nack_us = Some(now_us);
        }

        // Frames nothing arrived of: ask for their first fragment, which
        // tells the rest; give up at the same deadline.
        for (seq, missing) in self.missing.iter_mut() {
            let waited = now_us.saturating_sub(missing.noticed_us);
            if waited >= self.config.frame_deadline_us {
                expired.push(*seq);
            } else if waited >= reorder_wait && missing.last_nack_us.is_none_or(|last| now_us.saturating_sub(last) >= renack_after) {
                if let Some(nack) = Nack::for_indices(0, *seq, &[0]) {
                    out.nacks.push(nack);
                    self.stats.nacks_sent += 1;
                }
                missing.last_nack_us = Some(now_us);
            }
        }

        for seq in expired {
            self.stats.frames_lost += 1;
            out.lost.push(seq);
            self.finish(seq);
        }
        while self.frames.len() > self.config.max_frames.max(1) {
            // BTreeMap order is numeric, which is the age order except
            // across the 2^32 wrap; either way one frame goes.
            let Some(seq) = self.frames.keys().next().copied() else { break };
            self.stats.frames_lost += 1;
            out.lost.push(seq);
            self.finish(seq);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Impairment, LinkModel, Verdict};
    use crate::wire::{FRAME_FLAG_KEYFRAME, DG_FRAGMENT};

    const MTU: usize = 1200;

    fn payload(seq: u32, len: usize) -> Vec<u8> {
        (0..len).map(|i| (i as u32).wrapping_mul(2_654_435_761).wrapping_add(seq) as u8).collect()
    }

    fn header(seq: u32, len: usize) -> FrameHeader {
        FrameHeader {
            flags: if seq == 0 { FRAME_FLAG_KEYFRAME } else { 0 },
            epoch: 3,
            frame_seq: seq,
            capture_ts_100ns: u64::from(seq) * 166_667,
            send_ts_us: seq * 16_667,
            len: len as u32,
        }
    }

    fn parse(datagram: &[u8]) -> (FragmentHeader, &[u8]) {
        FragmentHeader::decode(datagram).expect("a fragment")
    }

    #[test]
    fn fragments_fit_the_datagram_and_carry_the_documented_header() {
        let data = payload(7, 5000);
        let frame = fragment_frame(&header(7, 5000), &data, MTU, 20).unwrap();
        // 5025 bytes in 1188-byte bodies: 5 data fragments, 1 parity.
        assert_eq!((frame.data_count, frame.parity_count), (5, 1));
        assert_eq!(frame.datagrams.len(), 6);
        for (index, datagram) in frame.datagrams.iter().enumerate() {
            assert!(datagram.len() <= MTU);
            assert_eq!(datagram[0], DG_FRAGMENT);
            let (fragment, body) = parse(datagram);
            assert_eq!(fragment, FragmentHeader { epoch: 3, frame_seq: 7, frag_index: index as u16, frag_count: 5, parity_count: 1 });
            // 5025 / 5 = 1005, rounded up to even.
            let expected = if index == 4 { 5025 - 4 * 1006 } else { 1006 };
            assert_eq!(body.len(), expected, "fragment {index}");
        }
    }

    #[test]
    fn a_frame_without_loss_reassembles_from_data_alone() {
        for len in [0usize, 1, 1162, 1163, 1164, 5000, 230_000] {
            let data = payload(1, len);
            let frame = fragment_frame(&header(1, len), &data, MTU, 0).unwrap();
            let mut rx = DgramRx::new(DgramRxConfig::default());
            let mut done = Vec::new();
            for (i, datagram) in frame.datagrams.iter().enumerate() {
                let (fragment, body) = parse(datagram);
                done.extend(rx.on_fragment(fragment, body, i as u64 * 10, 2_000).completed);
            }
            assert_eq!(done.len(), 1, "len {len}");
            assert_eq!(done[0].0, header(1, len));
            assert_eq!(done[0].1, data);
            assert!(!rx.has_pending());
        }
    }

    #[test]
    fn parity_rebuilds_up_to_its_share_of_lost_fragments_in_any_order() {
        let len = 60_000;
        let data = payload(2, len);
        let frame = fragment_frame(&header(2, len), &data, MTU, 20).unwrap();
        assert_eq!((frame.data_count, frame.parity_count), (51, 11));
        // Lose 11 fragments, the last data fragment among them, and deliver
        // the rest back to front.
        let lost: HashSet<usize> = [0, 3, 4, 10, 11, 12, 30, 44, 50, 55, 61].into_iter().collect();
        let mut rx = DgramRx::new(DgramRxConfig::default());
        let mut done = Vec::new();
        for (index, datagram) in frame.datagrams.iter().enumerate().rev() {
            if lost.contains(&index) {
                continue;
            }
            let (fragment, body) = parse(datagram);
            let out = rx.on_fragment(fragment, body, 0, 2_000);
            assert!(out.nacks.is_empty());
            done.extend(out.completed);
        }
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].1, data);
        assert_eq!(rx.stats.fec_recovered, 9, "nine of the lost fragments were data");
        assert_eq!(rx.stats.frames_fec, 1);
    }

    #[test]
    fn nack_asks_for_exactly_what_parity_cannot_cover_and_retransmission_completes_the_frame() {
        let len = 20_000;
        let data = payload(4, len);
        let frame = fragment_frame(&header(4, len), &data, MTU, 10).unwrap();
        assert_eq!((frame.data_count, frame.parity_count), (17, 2));
        let mut tx = DgramTx::new(DgramTxConfig::default());
        tx.remember(&frame, 0);
        let mut rx = DgramRx::new(DgramRxConfig::default());

        // Four data fragments lost; parity covers two.
        let lost = [1usize, 5, 9, 13];
        for (index, datagram) in frame.datagrams.iter().enumerate() {
            if lost.contains(&index) {
                continue;
            }
            let (fragment, body) = parse(datagram);
            let out = rx.on_fragment(fragment, body, 100, 4_000);
            assert!(out.completed.is_empty() && out.nacks.is_empty());
        }
        // Before the reorder wait (RTT/2 = 2 ms) nothing is asked.
        assert!(rx.poll(1_500, 4_000).nacks.is_empty());
        let out = rx.poll(2_200, 4_000);
        assert_eq!(out.nacks.len(), 1);
        assert_eq!(out.nacks[0].indices(), vec![1, 5], "two more fragments are enough");
        // Not repeated before a round trip has passed.
        assert!(rx.poll(3_000, 4_000).nacks.is_empty());

        let resent = tx.on_nack(&Nack::decode(&out.nacks[0].encode()).unwrap(), 4_000);
        assert_eq!(resent.len(), 2);
        assert_eq!(tx.retransmits, 2);
        let mut done = Vec::new();
        for datagram in &resent {
            let (fragment, body) = parse(datagram);
            done.extend(rx.on_fragment(fragment, body, 6_000, 4_000).completed);
        }
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].1, data);
        assert_eq!(rx.stats.fec_recovered, 2);
        assert_eq!(rx.stats.nacks_sent, 1);
    }

    #[test]
    fn a_lost_retransmission_is_asked_for_again_then_the_frame_is_given_up_at_its_deadline() {
        let len = 5_000;
        let frame = fragment_frame(&header(5, len), &payload(5, len), MTU, 0).unwrap();
        let mut rx = DgramRx::new(DgramRxConfig::default());
        for datagram in &frame.datagrams[1..] {
            let (fragment, body) = parse(datagram);
            rx.on_fragment(fragment, body, 0, 4_000);
        }
        let mut nacks = 0;
        let mut lost = Vec::new();
        for now in (1_000..=120_000).step_by(1_000) {
            let out = rx.poll(now, 4_000);
            nacks += out.nacks.len();
            lost.extend(out.lost);
        }
        // Reorder wait 2 ms, then one NACK every RTT + 2 * wait = 8 ms until
        // the 100 ms deadline.
        assert!((10..=14).contains(&nacks), "{nacks}");
        assert_eq!(lost, vec![5]);
        assert!(!rx.has_pending());
        assert_eq!(rx.stats.frames_lost, 1);
        // What arrives afterwards is ignored.
        let (fragment, body) = parse(&frame.datagrams[0]);
        assert!(rx.on_fragment(fragment, body, 130_000, 4_000).completed.is_empty());
        assert!(!rx.has_pending());
    }

    #[test]
    fn the_sender_refuses_nacks_past_the_deadline_and_limits_resends() {
        let frame = fragment_frame(&header(6, 3000), &payload(6, 3000), MTU, 0).unwrap();
        let mut tx = DgramTx::new(DgramTxConfig { max_resends_per_fragment: 3, ..Default::default() });
        tx.remember(&frame, 1_000);
        let nack = Nack::for_indices(3, 6, &[0, 2]).unwrap();
        for _ in 0..3 {
            assert_eq!(tx.on_nack(&nack, 50_000).len(), 2);
        }
        assert!(tx.on_nack(&nack, 60_000).is_empty(), "each fragment is resent at most three times");
        assert!(tx.on_nack(&Nack::for_indices(3, 6, &[1]).unwrap(), 101_001).is_empty(), "too old");
        assert!(tx.on_nack(&Nack::for_indices(3, 99, &[0]).unwrap(), 2_000).is_empty(), "unknown frame");
        assert_eq!(tx.retransmits, 6);
        assert_eq!(tx.nacks_too_late, 2);
        // A frame that left the queue late is timed from when it left.
        tx.mark_sent(6, 90_000);
        assert_eq!(tx.on_nack(&Nack::for_indices(3, 6, &[1]).unwrap(), 101_001).len(), 1);
    }

    #[test]
    fn without_a_sign_of_the_tail_the_receiver_waits_longer_before_asking() {
        let len = 10_000;
        let frame = fragment_frame(&header(8, len), &payload(8, len), MTU, 0).unwrap();
        let mut rx = DgramRx::new(DgramRxConfig::default());
        // Only the first half arrived so far; the sender may be paced.
        for datagram in &frame.datagrams[..4] {
            let (fragment, body) = parse(datagram);
            rx.on_fragment(fragment, body, 0, 4_000);
        }
        // RTT 4 ms: reorder wait 2 ms, and RTT + wait = 6 ms without a sign
        // of the tail.
        assert!(rx.poll(5_000, 4_000).nacks.is_empty());
        assert_eq!(rx.poll(6_000, 4_000).nacks.len(), 1);
    }

    #[test]
    fn a_later_frame_reveals_the_loss_of_an_earlier_tail() {
        let first = fragment_frame(&header(10, 3000), &payload(10, 3000), MTU, 0).unwrap();
        let second = fragment_frame(&header(11, 3000), &payload(11, 3000), MTU, 0).unwrap();
        let mut rx = DgramRx::new(DgramRxConfig::default());
        // The last fragment of frame 10 is lost.
        for datagram in &first.datagrams[..first.datagrams.len() - 1] {
            let (fragment, body) = parse(datagram);
            rx.on_fragment(fragment, body, 0, 4_000);
        }
        let mut nacks = Vec::new();
        for datagram in &second.datagrams {
            let (fragment, body) = parse(datagram);
            nacks.extend(rx.on_fragment(fragment, body, 2_500, 4_000).nacks);
        }
        assert_eq!(nacks.len(), 1);
        assert_eq!(nacks[0].frame_seq, 10);
        assert_eq!(nacks[0].indices(), vec![2]);
    }

    #[test]
    fn a_frame_that_vanished_whole_is_asked_for_by_its_first_fragment_or_given_up() {
        let frames: Vec<FragmentedFrame> =
            (0..3).map(|seq| fragment_frame(&header(seq, 3000), &payload(seq, 3000), MTU, 0).unwrap()).collect();
        let mut tx = DgramTx::new(DgramTxConfig::default());
        let mut rx = DgramRx::new(DgramRxConfig::default());
        for frame in &frames {
            tx.remember(frame, 0);
        }
        // Frames 0 and 2 arrive; every fragment of frame 1 is lost.
        for frame in [&frames[0], &frames[2]] {
            for datagram in &frame.datagrams {
                let (fragment, body) = parse(datagram);
                let out = rx.on_fragment(fragment, body, 0, 4_000);
                assert!(out.nacks.is_empty());
            }
        }
        assert!(rx.has_pending(), "the gap is being watched");
        let out = rx.poll(2_000, 4_000);
        assert_eq!(out.nacks.len(), 1);
        assert_eq!((out.nacks[0].frame_seq, out.nacks[0].indices()), (1, vec![0]));

        // The first fragment comes back and reveals the frame's size; the
        // next NACK asks for the rest.
        let resent = tx.on_nack(&out.nacks[0], 3_000);
        assert_eq!(resent.len(), 1);
        let (fragment, body) = parse(&resent[0]);
        rx.on_fragment(fragment, body, 5_000, 4_000);
        let out = rx.poll(7_000, 4_000);
        assert_eq!(out.nacks.len(), 1);
        assert_eq!(out.nacks[0].indices(), vec![1, 2]);
        let mut done = Vec::new();
        for datagram in tx.on_nack(&out.nacks[0], 8_000) {
            let (fragment, body) = parse(&datagram);
            done.extend(rx.on_fragment(fragment, body, 9_000, 4_000).completed);
        }
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].1, payload(1, 3000));
        assert!(!rx.has_pending());

        // Without an answer the frame is given up at the deadline.
        let mut rx = DgramRx::new(DgramRxConfig::default());
        for frame in [&frames[0], &frames[2]] {
            for datagram in &frame.datagrams {
                let (fragment, body) = parse(datagram);
                rx.on_fragment(fragment, body, 0, 4_000);
            }
        }
        let mut lost = Vec::new();
        for now in (1_000..=110_000).step_by(1_000) {
            lost.extend(rx.poll(now, 4_000).lost);
        }
        assert_eq!(lost, vec![1]);
        assert!(!rx.has_pending());
    }

    #[test]
    fn garbage_fragments_do_not_complete_or_poison_a_frame() {
        let len = 4_000;
        let data = payload(12, len);
        let frame = fragment_frame(&header(12, len), &data, MTU, 0).unwrap();
        let mut rx = DgramRx::new(DgramRxConfig::default());
        // Same frame number, different geometry.
        let (first, body) = parse(&frame.datagrams[0]);
        rx.on_fragment(first, body, 0, 2_000);
        let alien = FragmentHeader { frag_count: 9, ..first };
        assert!(rx.on_fragment(alien, &[1, 2], 0, 2_000).completed.is_empty());
        let mut done = Vec::new();
        for datagram in &frame.datagrams[1..] {
            let (fragment, body) = parse(datagram);
            done.extend(rx.on_fragment(fragment, body, 0, 2_000).completed);
        }
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].1, data);
    }

    /// End to end through the lossy-link model, with the clock simulated:
    /// 300 frames at 60 fps over a link that loses 5 % at random plus
    /// bursts, with 20 % parity and NACKs. FEC must rebuild most of the
    /// damaged frames, NACKs the rest, and every frame must come out
    /// bit-exact.
    #[test]
    fn fec_and_nack_together_recover_a_lossy_link() {
        let impairment = Impairment { loss: 0.05, burst_enter: 0.002, burst_len: 6.0, delay_us: 2_000, jitter_us: 500, ..Default::default() };
        let mut down = LinkModel::new(impairment, 0xD06);
        let mut up = LinkModel::new(Impairment { delay_us: 2_000, ..Default::default() }, 0xCA7);
        let mut tx = DgramTx::new(DgramTxConfig::default());
        let mut rx = DgramRx::new(DgramRxConfig::default());

        // (arrival time, datagram) queues in each direction.
        let mut to_rx: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut to_tx: Vec<(u64, Vec<u8>)> = Vec::new();
        let frames = 300u32;
        let sizes = |seq: u32| if seq.is_multiple_of(60) { 120_000 } else { 9_000 + (seq as usize * 37) % 4_000 };
        let mut completed: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
        let mut lost = Vec::new();

        let mut now = 0u64;
        let mut next_frame = 0u32;
        let end = u64::from(frames) * 16_667 + 300_000;
        while now < end {
            if next_frame < frames && now >= u64::from(next_frame) * 16_667 {
                let len = sizes(next_frame);
                let frame = fragment_frame(&header(next_frame, len), &payload(next_frame, len), MTU, 20).unwrap();
                tx.remember(&frame, now);
                for (i, datagram) in frame.datagrams.into_iter().enumerate() {
                    // 20 µs apart, as a paced sender would.
                    let at = now + i as u64 * 20;
                    if let Verdict::Deliver { at_us } = down.decide(at, datagram.len()) {
                        to_rx.push((at_us, datagram));
                    }
                }
                next_frame += 1;
            }

            to_rx.sort_by_key(|(at, _)| *at);
            let due = to_rx.partition_point(|(at, _)| *at <= now);
            let mut out = DgramRxOutput::default();
            for (at, datagram) in to_rx.drain(..due) {
                let (fragment, body) = parse(&datagram);
                let step = rx.on_fragment(fragment, body, at, 4_000);
                out.completed.extend(step.completed);
                out.lost.extend(step.lost);
                out.nacks.extend(step.nacks);
            }
            let step = rx.poll(now, 4_000);
            out.completed.extend(step.completed);
            out.lost.extend(step.lost);
            out.nacks.extend(step.nacks);
            for (frame_header, data) in out.completed {
                completed.insert(frame_header.frame_seq, data);
            }
            lost.extend(out.lost);
            for nack in out.nacks {
                let bytes = nack.encode();
                if let Verdict::Deliver { at_us } = up.decide(now, bytes.len()) {
                    to_tx.push((at_us, bytes));
                }
            }

            to_tx.sort_by_key(|(at, _)| *at);
            let due = to_tx.partition_point(|(at, _)| *at <= now);
            for (_, bytes) in to_tx.drain(..due).collect::<Vec<_>>() {
                let nack = Nack::decode(&bytes).unwrap();
                for datagram in tx.on_nack(&nack, now) {
                    if let Verdict::Deliver { at_us } = down.decide(now, datagram.len()) {
                        to_rx.push((at_us, datagram));
                    }
                }
            }
            now += 250;
        }

        let stats = rx.stats;
        assert!(down.dropped() > 150, "the link really lost packets: {}", down.dropped());
        assert!(stats.frames_fec > 30, "FEC completed frames: {stats:?}");
        assert!(tx.retransmits > 0, "NACK was needed for some frames: {}", tx.retransmits);
        assert!(lost.is_empty(), "frames given up: {lost:?}, {stats:?}");
        assert_eq!(completed.len(), frames as usize);
        for (seq, data) in &completed {
            assert_eq!(data, &payload(*seq, sizes(*seq)), "frame {seq}");
        }
    }

    /// The same link without any repair loses frames: the test above is not
    /// passing by accident.
    #[test]
    fn the_same_link_without_fec_or_nack_loses_frames() {
        let impairment = Impairment { loss: 0.05, burst_enter: 0.002, burst_len: 6.0, delay_us: 2_000, ..Default::default() };
        let mut down = LinkModel::new(impairment, 0xD06);
        let mut rx = DgramRx::new(DgramRxConfig::default());
        let mut completed = 0;
        let mut lost = 0;
        for seq in 0..100u32 {
            let now = u64::from(seq) * 16_667;
            let frame = fragment_frame(&header(seq, 9_000), &payload(seq, 9_000), MTU, 0).unwrap();
            for datagram in &frame.datagrams {
                if let Verdict::Deliver { .. } = down.decide(now, datagram.len()) {
                    let (fragment, body) = parse(datagram);
                    let out = rx.on_fragment(fragment, body, now, 4_000);
                    completed += out.completed.len();
                    lost += out.lost.len();
                }
            }
            // NACKs are produced but never answered.
            lost += rx.poll(now + 16_000, 4_000).lost.len();
        }
        lost += rx.poll(100 * 16_667 + 200_000, 4_000).lost.len();
        assert!(lost >= 20, "lost {lost}");
        assert_eq!(completed + lost, 100);
    }
}
