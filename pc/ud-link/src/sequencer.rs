//! Puts received frames back in order and keeps the decoder's reference
//! chain honest: after a frame is lost nothing is delivered until the next
//! keyframe. Used by both video modes. Pure logic.

use std::collections::HashMap;

use crate::wire::{seq_after, FrameHeader};

/// A complete frame, ready for the decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequencedFrame {
    pub header: FrameHeader,
    pub data: Vec<u8>,
}

/// What one sequencer call produced.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SequencerOutput {
    /// Frames to hand to the application, in order.
    pub frames: Vec<SequencedFrame>,
    /// The chain broke with this call: ask the sender for a keyframe.
    pub keyframe_needed: bool,
    /// Frames discarded by this call (lost, cancelled, undecodable after a
    /// gap, or from an old epoch).
    pub dropped: u32,
}

enum Slot {
    Frame(SequencedFrame),
    Lost,
}

/// See the module text.
pub struct FrameSequencer {
    epoch: Option<u32>,
    /// Next `frameSeq` to deliver; `None` until the first keyframe.
    next: Option<u32>,
    /// False while waiting for a keyframe.
    synced: bool,
    slots: HashMap<u32, Slot>,
    max_pending: usize,
}

impl FrameSequencer {
    /// `max_pending` bounds how many frames wait behind a missing one.
    pub fn new(max_pending: usize) -> Self {
        Self { epoch: None, next: None, synced: false, slots: HashMap::new(), max_pending: max_pending.max(1) }
    }

    /// True while nothing can be delivered until a keyframe arrives: after
    /// a break in the chain, or when frames came but the keyframe that
    /// starts the stream did not.
    pub fn waiting_for_keyframe(&self) -> bool {
        !self.synced && (self.next.is_some() || !self.slots.is_empty())
    }

    /// Frames held back behind a missing one.
    pub fn pending(&self) -> usize {
        self.slots.len()
    }

    /// A frame arrived complete.
    pub fn push(&mut self, header: FrameHeader, data: Vec<u8>) -> SequencerOutput {
        let mut out = SequencerOutput::default();
        match self.epoch {
            Some(epoch) if epoch == header.epoch => {}
            Some(epoch) if seq_after(epoch, header.epoch) => {
                // From a configuration that is already replaced.
                out.dropped += 1;
                return out;
            }
            _ => {
                // A new epoch starts over; it must begin with a keyframe.
                out.dropped += self.slots.values().filter(|slot| matches!(slot, Slot::Frame(_))).count() as u32;
                self.slots.clear();
                self.epoch = Some(header.epoch);
                self.next = None;
                self.synced = false;
            }
        }

        let seq = header.frame_seq;
        if let Some(next) = self.next {
            if seq != next && !seq_after(seq, next) {
                // Already delivered or given up on.
                out.dropped += 1;
                return out;
            }
        }

        if header.is_keyframe() && self.next != Some(seq) {
            // A keyframe needs nothing before it: jump to it.
            // Count only real frames that are thrown away.
            out.dropped +=
                self.slots.iter().filter(|(other, slot)| !seq_after(**other, seq) && matches!(slot, Slot::Frame(_))).count() as u32;
            self.slots.retain(|other, _| seq_after(*other, seq));
            self.next = Some(seq);
        }
        self.slots.insert(seq, Slot::Frame(SequencedFrame { header, data }));
        self.drain(&mut out);
        self.enforce_limit(&mut out);
        out
    }

    /// A frame will never arrive: its stream was reset, or its datagrams
    /// could not be completed in time.
    pub fn mark_lost(&mut self, frame_seq: u32) -> SequencerOutput {
        let mut out = SequencerOutput::default();
        if let Some(next) = self.next {
            if frame_seq != next && !seq_after(frame_seq, next) {
                return out;
            }
        }
        if matches!(self.slots.get(&frame_seq), Some(Slot::Frame(_))) {
            return out;
        }
        self.slots.insert(frame_seq, Slot::Lost);
        if self.next.is_none() {
            // Nothing delivered yet and a frame is already gone: the
            // keyframe that starts the stream may be the one.
            out.keyframe_needed = true;
        }
        self.drain(&mut out);
        out
    }

    fn drain(&mut self, out: &mut SequencerOutput) {
        let Some(mut next) = self.next else { return };
        while let Some(slot) = self.slots.remove(&next) {
            match slot {
                Slot::Frame(frame) => {
                    if frame.header.is_keyframe() {
                        self.synced = true;
                    }
                    if self.synced {
                        out.frames.push(frame);
                    } else {
                        out.dropped += 1;
                    }
                }
                Slot::Lost => {
                    out.dropped += 1;
                    if self.synced {
                        self.synced = false;
                        out.keyframe_needed = true;
                    }
                }
            }
            next = next.wrapping_add(1);
        }
        self.next = Some(next);
    }

    fn enforce_limit(&mut self, out: &mut SequencerOutput) {
        while self.slots.len() > self.max_pending {
            match self.next {
                Some(next) => {
                    // Too much is waiting behind one missing frame: give up
                    // on it.
                    self.slots.insert(next, Slot::Lost);
                    self.drain(out);
                }
                None => {
                    // No keyframe yet and the buffer is full of frames that
                    // cannot be decoded without one.
                    out.dropped += self.slots.len() as u32;
                    self.slots.clear();
                    out.keyframe_needed = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::FRAME_FLAG_KEYFRAME;

    fn frame(seq: u32, key: bool) -> FrameHeader {
        FrameHeader { flags: if key { FRAME_FLAG_KEYFRAME } else { 0 }, epoch: 1, frame_seq: seq, len: 1, ..Default::default() }
    }

    fn seqs(out: &SequencerOutput) -> Vec<u32> {
        out.frames.iter().map(|f| f.header.frame_seq).collect()
    }

    #[test]
    fn delivers_in_order_whatever_the_arrival_order() {
        let mut sequencer = FrameSequencer::new(16);
        assert_eq!(seqs(&sequencer.push(frame(0, true), vec![0])), vec![0]);
        assert!(seqs(&sequencer.push(frame(2, false), vec![2])).is_empty());
        assert!(seqs(&sequencer.push(frame(3, false), vec![3])).is_empty());
        let out = sequencer.push(frame(1, false), vec![1]);
        assert_eq!(seqs(&out), vec![1, 2, 3]);
        assert!(!out.keyframe_needed);
        assert_eq!(sequencer.pending(), 0);
    }

    #[test]
    fn frames_before_the_first_keyframe_wait_for_it() {
        let mut sequencer = FrameSequencer::new(16);
        assert!(seqs(&sequencer.push(frame(6, false), vec![])).is_empty());
        let out = sequencer.push(frame(5, true), vec![]);
        assert_eq!(seqs(&out), vec![5, 6]);
    }

    #[test]
    fn a_lost_frame_stops_delivery_until_the_next_keyframe() {
        let mut sequencer = FrameSequencer::new(16);
        sequencer.push(frame(0, true), vec![]);
        sequencer.push(frame(2, false), vec![]);
        let out = sequencer.mark_lost(1);
        assert!(out.keyframe_needed);
        assert!(out.frames.is_empty());
        assert_eq!(out.dropped, 2, "the lost frame and the one that depended on it");
        assert!(sequencer.waiting_for_keyframe());

        let out = sequencer.push(frame(3, false), vec![]);
        assert!(out.frames.is_empty());
        assert_eq!(out.dropped, 1);
        assert!(!out.keyframe_needed, "asked once per break");

        let out = sequencer.push(frame(4, true), vec![]);
        assert_eq!(seqs(&out), vec![4]);
        assert!(!sequencer.waiting_for_keyframe());
    }

    #[test]
    fn a_keyframe_jumps_over_frames_that_never_came() {
        let mut sequencer = FrameSequencer::new(16);
        sequencer.push(frame(0, true), vec![]);
        // 1 and 2 were cancelled before any byte left the sender.
        sequencer.push(frame(4, false), vec![]);
        let out = sequencer.push(frame(3, true), vec![]);
        assert_eq!(seqs(&out), vec![3, 4]);
        // A straggler from before the jump is discarded.
        let out = sequencer.push(frame(2, false), vec![]);
        assert!(out.frames.is_empty());
        assert_eq!(out.dropped, 1);
    }

    #[test]
    fn a_full_buffer_gives_up_on_the_missing_frame() {
        let mut sequencer = FrameSequencer::new(3);
        sequencer.push(frame(0, true), vec![]);
        let mut asked = false;
        for seq in 2..=5 {
            asked |= sequencer.push(frame(seq, false), vec![]).keyframe_needed;
        }
        assert!(asked);
        assert!(sequencer.waiting_for_keyframe());
        assert_eq!(sequencer.pending(), 0);
    }

    #[test]
    fn a_new_epoch_restarts_and_an_old_one_is_dropped() {
        let mut sequencer = FrameSequencer::new(16);
        sequencer.push(frame(0, true), vec![]);
        let mut next_epoch = frame(1, true);
        next_epoch.epoch = 2;
        assert_eq!(seqs(&sequencer.push(next_epoch, vec![])), vec![1]);
        // A late frame of epoch 1.
        let out = sequencer.push(frame(2, false), vec![]);
        assert!(out.frames.is_empty());
        assert_eq!(out.dropped, 1);
    }

    #[test]
    fn works_across_the_sequence_wrap() {
        let mut sequencer = FrameSequencer::new(16);
        sequencer.push(frame(u32::MAX - 1, true), vec![]);
        assert!(seqs(&sequencer.push(frame(0, false), vec![])).is_empty());
        assert_eq!(seqs(&sequencer.push(frame(u32::MAX, false), vec![])), vec![u32::MAX, 0]);
    }

    #[test]
    fn losing_the_very_first_frame_asks_for_a_keyframe() {
        let mut sequencer = FrameSequencer::new(16);
        assert!(sequencer.mark_lost(0).keyframe_needed);
        let out = sequencer.push(frame(1, false), vec![]);
        assert!(out.frames.is_empty());
        assert_eq!(seqs(&sequencer.push(frame(2, true), vec![])), vec![2]);
    }
}
