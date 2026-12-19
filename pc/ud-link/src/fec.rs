//! Reed-Solomon parity per frame for the datagram video mode, on
//! `reed-solomon-simd` (MIT AND BSD-3-Clause).
//!
//! A frame of `k` data fragments gets `m` parity fragments; any `k` of the
//! `k + m` rebuild the frame. All shards of one frame have the same even
//! length.

use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};

use crate::error::LinkError;

/// Most parity fragments one frame can carry (`parityCount` is a `u8`).
pub const MAX_PARITY: usize = 255;

/// How much parity the sender adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FecLevel {
    #[default]
    Off,
    Percent10,
    Percent20,
    Percent40,
    /// Chosen from RTT and loss, see [`auto_percent`].
    Auto,
}

impl FecLevel {
    /// The level for a settings value: 0 = off, 10, 20, 40, 255 = auto.
    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Off,
            10 => Self::Percent10,
            20 => Self::Percent20,
            40 => Self::Percent40,
            255 => Self::Auto,
            _ => return None,
        })
    }

    pub fn code(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Percent10 => 10,
            Self::Percent20 => 20,
            Self::Percent40 => 40,
            Self::Auto => 255,
        }
    }

    /// Parity percentage for the present link state.
    pub fn percent(self, rtt_us: u32, loss_ratio: f32) -> u8 {
        match self {
            Self::Off => 0,
            Self::Percent10 => 10,
            Self::Percent20 => 20,
            Self::Percent40 => 40,
            Self::Auto => auto_percent(rtt_us, loss_ratio),
        }
    }
}

/// Automatic parity: off while RTT is at most 20 ms and loss at most 1 %
/// (a retransmit round is cheap and rare there); 10 % when only the RTT is
/// high; 20 % up to 5 % loss; 40 % above.
pub fn auto_percent(rtt_us: u32, loss_ratio: f32) -> u8 {
    if loss_ratio > 0.05 {
        40
    } else if loss_ratio > 0.01 {
        20
    } else if rtt_us > 20_000 {
        10
    } else {
        0
    }
}

/// Parity fragments for `data_count` data fragments at `percent`: rounded
/// up, at least one when parity is on, at most 255.
pub fn parity_count(percent: u8, data_count: usize) -> usize {
    if percent == 0 || data_count == 0 {
        return 0;
    }
    (data_count * usize::from(percent)).div_ceil(100).clamp(1, MAX_PARITY)
}

/// Parity shards for equal-length data shards. The shard length must be
/// even and not zero.
pub fn encode_parity(data: &[Vec<u8>], parity_count: usize) -> Result<Vec<Vec<u8>>, LinkError> {
    if parity_count == 0 {
        return Ok(Vec::new());
    }
    let shard_len = data.first().map_or(0, Vec::len);
    let mut encoder =
        ReedSolomonEncoder::new(data.len(), parity_count, shard_len).map_err(|e| LinkError::Invalid(format!("FEC: {e}")))?;
    for shard in data {
        encoder.add_original_shard(shard).map_err(|e| LinkError::Invalid(format!("FEC: {e}")))?;
    }
    let result = encoder.encode().map_err(|e| LinkError::Invalid(format!("FEC: {e}")))?;
    Ok(result.recovery_iter().map(<[u8]>::to_vec).collect())
}

/// Fills the missing data shards from parity. Returns how many were
/// rebuilt, or an error when fewer than `data.len()` shards are present.
pub fn reconstruct(data: &mut [Option<Vec<u8>>], parity: &[Option<Vec<u8>>], shard_len: usize) -> Result<usize, LinkError> {
    let missing = data.iter().filter(|shard| shard.is_none()).count();
    if missing == 0 {
        return Ok(0);
    }
    let mut decoder =
        ReedSolomonDecoder::new(data.len(), parity.len(), shard_len).map_err(|e| LinkError::Protocol(format!("FEC: {e}")))?;
    for (index, shard) in data.iter().enumerate() {
        if let Some(shard) = shard {
            decoder.add_original_shard(index, shard).map_err(|e| LinkError::Protocol(format!("FEC: {e}")))?;
        }
    }
    for (index, shard) in parity.iter().enumerate() {
        if let Some(shard) = shard {
            decoder.add_recovery_shard(index, shard).map_err(|e| LinkError::Protocol(format!("FEC: {e}")))?;
        }
    }
    let result = decoder.decode().map_err(|e| LinkError::Protocol(format!("FEC: {e}")))?;
    let restored: Vec<(usize, Vec<u8>)> = result.restored_original_iter().map(|(index, shard)| (index, shard.to_vec())).collect();
    for (index, shard) in restored {
        data[index] = Some(shard);
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shards(count: usize, len: usize) -> Vec<Vec<u8>> {
        (0..count).map(|i| (0..len).map(|j| (i * 31 + j * 7) as u8).collect()).collect()
    }

    #[test]
    fn parity_counts() {
        assert_eq!(parity_count(0, 100), 0);
        assert_eq!(parity_count(10, 1), 1, "at least one parity fragment");
        assert_eq!(parity_count(10, 100), 10);
        assert_eq!(parity_count(20, 7), 2);
        assert_eq!(parity_count(40, 194), 78);
        assert_eq!(parity_count(40, 5000), 255);
    }

    #[test]
    fn auto_level_follows_rtt_and_loss() {
        assert_eq!(auto_percent(2_000, 0.0), 0);
        assert_eq!(auto_percent(25_000, 0.0), 10);
        assert_eq!(auto_percent(2_000, 0.02), 20);
        assert_eq!(auto_percent(2_000, 0.08), 40);
        assert_eq!(FecLevel::Auto.percent(2_000, 0.02), 20);
        assert_eq!(FecLevel::Percent40.percent(0, 0.0), 40);
        for level in [FecLevel::Off, FecLevel::Percent10, FecLevel::Percent20, FecLevel::Percent40, FecLevel::Auto] {
            assert_eq!(FecLevel::from_code(level.code()), Some(level));
        }
        assert_eq!(FecLevel::from_code(30), None);
    }

    #[test]
    fn any_k_of_k_plus_m_rebuild_the_data() {
        for (k, m, len) in [(1usize, 1usize, 2usize), (5, 2, 1188), (194, 39, 1188), (20, 8, 64)] {
            let data = shards(k, len);
            let parity = encode_parity(&data, m).unwrap();
            assert_eq!(parity.len(), m);
            assert!(parity.iter().all(|p| p.len() == len));

            // Lose exactly m data shards (the first ones).
            let mut have: Vec<Option<Vec<u8>>> = data.iter().cloned().map(Some).collect();
            for slot in have.iter_mut().take(m.min(k)) {
                *slot = None;
            }
            let parity: Vec<Option<Vec<u8>>> = parity.into_iter().map(Some).collect();
            let rebuilt = reconstruct(&mut have, &parity, len).unwrap();
            assert_eq!(rebuilt, m.min(k));
            let have: Vec<Vec<u8>> = have.into_iter().map(Option::unwrap).collect();
            assert_eq!(have, data, "k={k} m={m}");
        }
    }

    /// The vector of PROTOCOL.md 8.6: another implementation of the code
    /// must produce these bytes.
    #[test]
    fn parity_bytes_are_pinned() {
        let data = vec![vec![0x00, 0x01, 0x02, 0x03], vec![0x10, 0x11, 0x12, 0x13], vec![0x20, 0x21, 0x22, 0x23]];
        let parity = encode_parity(&data, 2).unwrap();
        let hex: Vec<String> = parity.iter().map(|shard| shard.iter().map(|byte| format!("{byte:02x}")).collect()).collect();
        assert_eq!(hex, ["c669b8bc", "f6588a8f"]);
    }

    #[test]
    fn too_many_losses_are_reported_not_invented() {
        let data = shards(10, 100);
        let parity = encode_parity(&data, 2).unwrap();
        let mut have: Vec<Option<Vec<u8>>> = data.iter().cloned().map(Some).collect();
        have[0] = None;
        have[1] = None;
        have[2] = None;
        let parity: Vec<Option<Vec<u8>>> = parity.into_iter().map(Some).collect();
        assert!(reconstruct(&mut have, &parity, 100).is_err());
    }

    #[test]
    fn odd_shard_length_is_refused() {
        assert!(encode_parity(&shards(4, 101), 1).is_err());
    }
}
