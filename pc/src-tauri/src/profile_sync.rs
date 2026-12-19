//! Host half of profile sync: the user's setup follows them from tablet to tablet.
//!
//! A profile is an opaque JSON document owned by the client app (macro pad, keyboard layout
//! and frame, pen settings, appearance). The host never interprets it; it keeps the newest
//! copy and hands it to the other tablets. Video settings are not part of it.
//!
//! Which copy is newest: the higher `schemaVersion` wins, then the later `timestampMs`
//! (last writer wins). Two copies with equal version and timestamp are the same copy when
//! their CRC matches; when it does not, the device's copy replaces the stored one.
//!
//! `ProfileStore` is the stored copy and `SyncSession` the per-connection protocol state. Both
//! are free of I/O apart from saving the store, so the exchange is unit-tested against an
//! in-memory peer.

#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::protocol::device::{
    build_profile_ack_packet, build_profile_chunk_packet, build_profile_push_packet,
    build_profile_request_packet, crc32, ProfileAckPacket, ProfileChunkPacket, ProfileHeader,
    PROFILE_ACK_NEWER_AVAILABLE, PROFILE_ACK_REJECTED, PROFILE_ACK_SEND, PROFILE_ACK_STORED,
    PROFILE_ACK_SYNC_DISABLED, PROFILE_ACK_UP_TO_DATE, PROFILE_CHUNK_BYTES,
};

pub const PROFILE_FILE: &str = "profile.json";
/// Largest profile the host stores or sends.
pub const MAX_PROFILE_BYTES: usize = 1024 * 1024;
/// A timestamp further ahead of the host clock than this is taken as "now", so a device with
/// a wrong clock cannot pin its profile as the newest forever.
pub const MAX_CLOCK_LEAD_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProfile {
    /// Counts every profile the host has stored; grows by one per accepted profile.
    pub revision: u64,
    pub schema_version: u16,
    pub timestamp_ms: u64,
    pub crc32: u32,
    /// Registry id of the device the profile came from.
    #[serde(default)]
    pub source_device_id: Option<String>,
    /// Host clock when the profile was stored.
    #[serde(default)]
    pub stored_at_ms: u64,
    /// The profile document, exactly as the device sent it.
    pub blob: String,
}

/// The stored profile without its document, for status displays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub revision: u64,
    pub schema_version: u16,
    pub timestamp_ms: u64,
    pub size_bytes: usize,
    pub source_device_id: Option<String>,
    pub stored_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Both sides hold the same profile, or neither holds one.
    Same,
    IncomingNewer,
    StoredNewer,
}

#[derive(Debug, Default)]
pub struct ProfileStore {
    path: Option<PathBuf>,
    profile: Option<StoredProfile>,
    /// Highest revision ever stored, kept when the profile itself is cleared.
    last_revision: u64,
}

impl ProfileStore {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn load(dir: &Path) -> Self {
        Self::load_file(dir.join(PROFILE_FILE))
    }

    /// Loads the profile kept in `path`; the store writes back to the same file.
    pub fn load_file(path: PathBuf) -> Self {
        let profile = match crate::store_io::read_json::<StoredProfile>(&path) {
            // A file edited by hand must still match its checksum to be handed out.
            crate::store_io::Loaded::Value(profile) if crc32(profile.blob.as_bytes()) == profile.crc32 => Some(profile),
            crate::store_io::Loaded::Value(_) => {
                let backup = crate::store_io::set_aside(&path);
                crate::store_io::note_recovered("Synced settings profile", &path, "its checksum does not match its content", backup.as_deref());
                None
            }
            crate::store_io::Loaded::Missing => None,
            crate::store_io::Loaded::Recovered { reason, backup } => {
                crate::store_io::note_recovered("Synced settings profile", &path, &reason, backup.as_deref());
                None
            }
        };
        Self {
            last_revision: profile.as_ref().map_or(0, |profile| profile.revision),
            path: Some(path),
            profile,
        }
    }

    pub fn current(&self) -> Option<&StoredProfile> {
        self.profile.as_ref()
    }

    pub fn summary(&self) -> Option<ProfileSummary> {
        self.profile.as_ref().map(|profile| ProfileSummary {
            revision: profile.revision,
            schema_version: profile.schema_version,
            timestamp_ms: profile.timestamp_ms,
            size_bytes: profile.blob.len(),
            source_device_id: profile.source_device_id.clone(),
            stored_at_ms: profile.stored_at_ms,
        })
    }

    /// Compares an offered profile with the stored one.
    pub fn verdict(&self, schema_version: u16, timestamp_ms: u64, total_len: u32, crc: u32) -> Verdict {
        match (&self.profile, total_len) {
            (None, 0) => Verdict::Same,
            (None, _) => Verdict::IncomingNewer,
            (Some(_), 0) => Verdict::StoredNewer,
            (Some(stored), _) => {
                let incoming = (schema_version, timestamp_ms);
                let held = (stored.schema_version, stored.timestamp_ms);
                if incoming > held {
                    Verdict::IncomingNewer
                } else if incoming < held {
                    Verdict::StoredNewer
                } else if stored.crc32 == crc && stored.blob.len() == total_len as usize {
                    Verdict::Same
                } else {
                    Verdict::IncomingNewer
                }
            }
        }
    }

    fn store(
        &mut self,
        schema_version: u16,
        timestamp_ms: u64,
        blob: String,
        source_device_id: Option<&str>,
        now_ms: u64,
    ) -> Result<&StoredProfile, String> {
        let profile = StoredProfile {
            revision: self.last_revision + 1,
            schema_version,
            timestamp_ms,
            crc32: crc32(blob.as_bytes()),
            source_device_id: source_device_id.map(str::to_string),
            stored_at_ms: now_ms,
            blob,
        };
        if let Some(path) = &self.path {
            let payload = serde_json::to_vec(&profile).map_err(|err| err.to_string())?;
            crate::store_io::write_atomic(path, &payload)?;
        }
        self.last_revision = profile.revision;
        Ok(self.profile.insert(profile))
    }

    /// Stores a profile document the host itself changed (its macro pads merged in). The
    /// timestamp is newer than the stored one, so devices adopt it. Returns the timestamp.
    pub fn store_host_edit(&mut self, blob: String, now_ms: u64) -> Result<u64, String> {
        if blob.len() > MAX_PROFILE_BYTES {
            return Err(format!("The profile would be {} bytes; the limit is {MAX_PROFILE_BYTES}.", blob.len()));
        }
        let (schema_version, newer_than) = self.profile.as_ref().map_or((1, 0), |profile| (profile.schema_version, profile.timestamp_ms));
        let timestamp_ms = now_ms.max(newer_than + 1);
        self.store(schema_version, timestamp_ms, blob, None, now_ms).map(|profile| profile.timestamp_ms)
    }
}

/// Where a connection stands with profile sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncStatus {
    /// Nothing has been exchanged on this connection yet.
    Idle,
    /// Sync with this device is switched off on the host.
    Disabled,
    /// The device switched sync off.
    DeviceDisabled,
    /// The device is sending its profile.
    Receiving,
    /// The host is sending the stored profile.
    Sending,
    /// The device asked to be sent an offer and has not answered yet.
    Requested,
    InSync,
    /// The last transfer was refused; `SyncSession::last_error` says why.
    Rejected,
}

struct Incoming {
    header: ProfileHeader,
    /// `header.timestamp_ms`, capped to the host clock.
    timestamp_ms: u64,
    data: Vec<u8>,
}

struct Outgoing {
    transfer_id: u32,
    timestamp_ms: u64,
}

/// What handling one packet produced.
#[derive(Debug, Default)]
pub struct SyncOutput {
    /// Packets to send to the device, in order.
    pub packets: Vec<Vec<u8>>,
    /// A profile from this device replaced the stored one; other devices should be pushed it.
    pub stored_new: bool,
    /// The device is now known to hold the profile with this timestamp.
    pub peer_timestamp_ms: Option<u64>,
}

impl SyncOutput {
    fn ack(transfer_id: u32, status: u8, timestamp_ms: u64) -> Self {
        Self {
            packets: vec![build_profile_ack_packet(&ProfileAckPacket {
                transfer_id,
                status,
                timestamp_ms,
            })],
            ..Self::default()
        }
    }
}

/// Profile sync state of one connection.
pub struct SyncSession {
    enabled: bool,
    status: SyncStatus,
    incoming: Option<Incoming>,
    outgoing: Option<Outgoing>,
    next_transfer_id: u32,
    last_error: Option<String>,
}

impl SyncSession {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            status: if enabled { SyncStatus::Idle } else { SyncStatus::Disabled },
            incoming: None,
            outgoing: None,
            // Host transfers use the upper half, so ids never collide with the device's.
            next_transfer_id: 0x8000_0000,
            last_error: None,
        }
    }

    pub fn status(&self) -> SyncStatus {
        self.status
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Switches sync with this device on or off. Switching off drops a transfer in progress.
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        self.incoming = None;
        self.outgoing = None;
        self.status = if enabled { SyncStatus::Idle } else { SyncStatus::Disabled };
    }

    fn reject(&mut self, transfer_id: u32, store: &ProfileStore, reason: String) -> SyncOutput {
        self.incoming = None;
        self.status = SyncStatus::Rejected;
        self.last_error = Some(reason);
        SyncOutput::ack(
            transfer_id,
            PROFILE_ACK_REJECTED,
            store.current().map_or(0, |profile| profile.timestamp_ms),
        )
    }

    /// The device offers its profile (or, with `total_len` 0, says it has none).
    pub fn on_offer(&mut self, store: &ProfileStore, header: ProfileHeader, now_ms: u64) -> SyncOutput {
        self.incoming = None;
        if !self.enabled {
            return SyncOutput::ack(header.transfer_id, PROFILE_ACK_SYNC_DISABLED, 0);
        }
        if header.total_len as usize > MAX_PROFILE_BYTES {
            return self.reject(
                header.transfer_id,
                store,
                format!(
                    "The device's profile is {} bytes; the limit is {MAX_PROFILE_BYTES}.",
                    header.total_len
                ),
            );
        }
        let timestamp_ms = clamp_timestamp(header.timestamp_ms, now_ms);
        match store.verdict(header.schema_version, timestamp_ms, header.total_len, header.crc32) {
            Verdict::Same => {
                self.status = SyncStatus::InSync;
                self.last_error = None;
                let held = store.current().map_or(0, |profile| profile.timestamp_ms);
                SyncOutput {
                    peer_timestamp_ms: store.current().map(|profile| profile.timestamp_ms),
                    ..SyncOutput::ack(header.transfer_id, PROFILE_ACK_UP_TO_DATE, held)
                }
            }
            Verdict::IncomingNewer => {
                self.incoming = Some(Incoming {
                    header,
                    timestamp_ms,
                    data: Vec::with_capacity(header.total_len as usize),
                });
                self.status = SyncStatus::Receiving;
                SyncOutput::ack(header.transfer_id, PROFILE_ACK_SEND, 0)
            }
            Verdict::StoredNewer => {
                let held = store.current().map_or(0, |profile| profile.timestamp_ms);
                let mut output =
                    SyncOutput::ack(header.transfer_id, PROFILE_ACK_NEWER_AVAILABLE, held);
                output.packets.extend(self.push(store).packets);
                output
            }
        }
    }

    /// One piece of the profile the device is sending. `source_device_id` is recorded with the
    /// stored profile.
    pub fn on_chunk(
        &mut self,
        store: &mut ProfileStore,
        source_device_id: Option<&str>,
        chunk: ProfileChunkPacket,
        now_ms: u64,
    ) -> SyncOutput {
        let Some(incoming) = self.incoming.as_mut() else {
            // A chunk of a transfer that was refused or dropped; the ack already said so.
            return SyncOutput::default();
        };
        if incoming.header.transfer_id != chunk.transfer_id {
            return SyncOutput::default();
        }
        let total = incoming.header.total_len as usize;
        if chunk.offset as usize != incoming.data.len()
            || chunk.data.is_empty()
            || incoming.data.len() + chunk.data.len() > total
        {
            return self.reject(
                chunk.transfer_id,
                store,
                "The device sent profile data out of order.".to_string(),
            );
        }
        incoming.data.extend_from_slice(&chunk.data);
        if incoming.data.len() < total {
            return SyncOutput::default();
        }

        let Some(incoming) = self.incoming.take() else {
            return SyncOutput::default();
        };
        let header = incoming.header;
        if crc32(&incoming.data) != header.crc32 {
            return self.reject(
                header.transfer_id,
                store,
                "The device's profile arrived damaged (checksum mismatch).".to_string(),
            );
        }
        let blob = match String::from_utf8(incoming.data) {
            Ok(blob) if serde_json::from_str::<serde_json::Value>(&blob).is_ok() => blob,
            _ => {
                return self.reject(
                    header.transfer_id,
                    store,
                    "The device's profile is not a JSON document.".to_string(),
                )
            }
        };
        // Another device may have stored a newer profile while this one was arriving.
        let verdict = store.verdict(
            header.schema_version,
            incoming.timestamp_ms,
            header.total_len,
            header.crc32,
        );
        if verdict == Verdict::StoredNewer {
            let held = store.current().map_or(0, |profile| profile.timestamp_ms);
            let mut output = SyncOutput::ack(header.transfer_id, PROFILE_ACK_NEWER_AVAILABLE, held);
            output.packets.extend(self.push(store).packets);
            return output;
        }
        let stored_new = verdict == Verdict::IncomingNewer;
        if stored_new {
            if let Err(error) = store.store(
                header.schema_version,
                incoming.timestamp_ms,
                blob,
                source_device_id,
                now_ms,
            ) {
                return self.reject(
                    header.transfer_id,
                    store,
                    format!("The profile could not be saved: {error}"),
                );
            }
        }
        self.status = SyncStatus::InSync;
        self.last_error = None;
        SyncOutput {
            stored_new,
            peer_timestamp_ms: Some(incoming.timestamp_ms),
            ..SyncOutput::ack(header.transfer_id, PROFILE_ACK_STORED, incoming.timestamp_ms)
        }
    }

    /// The device answers a push or a request.
    pub fn on_ack(&mut self, ack: ProfileAckPacket) -> SyncOutput {
        if ack.status == PROFILE_ACK_SYNC_DISABLED {
            self.outgoing = None;
            self.status = if self.enabled {
                SyncStatus::DeviceDisabled
            } else {
                SyncStatus::Disabled
            };
            return SyncOutput::default();
        }
        let Some(outgoing) = self.outgoing.as_ref() else {
            return SyncOutput::default();
        };
        if outgoing.transfer_id != ack.transfer_id {
            return SyncOutput::default();
        }
        let timestamp_ms = outgoing.timestamp_ms;
        self.outgoing = None;
        match ack.status {
            PROFILE_ACK_STORED | PROFILE_ACK_UP_TO_DATE => {
                self.status = SyncStatus::InSync;
                self.last_error = None;
                SyncOutput {
                    peer_timestamp_ms: Some(timestamp_ms),
                    ..SyncOutput::default()
                }
            }
            _ => {
                self.status = SyncStatus::Rejected;
                self.last_error = Some("The device refused the profile.".to_string());
                SyncOutput::default()
            }
        }
    }

    /// Sends the stored profile to the device: a `ProfilePush` header and its chunks. Nothing
    /// when sync is off or no profile is stored.
    pub fn push(&mut self, store: &ProfileStore) -> SyncOutput {
        let Some(profile) = store.current().filter(|_| self.enabled) else {
            return SyncOutput::default();
        };
        let transfer_id = self.next_transfer_id;
        self.next_transfer_id = self.next_transfer_id.wrapping_add(1) | 0x8000_0000;
        let bytes = profile.blob.as_bytes();
        let mut packets = Vec::with_capacity(1 + bytes.len() / PROFILE_CHUNK_BYTES + 1);
        packets.push(build_profile_push_packet(&ProfileHeader {
            transfer_id,
            schema_version: profile.schema_version,
            flags: 0,
            timestamp_ms: profile.timestamp_ms,
            total_len: bytes.len() as u32,
            crc32: profile.crc32,
        }));
        for (index, chunk) in bytes.chunks(PROFILE_CHUNK_BYTES).enumerate() {
            packets.push(build_profile_chunk_packet(
                transfer_id,
                (index * PROFILE_CHUNK_BYTES) as u32,
                chunk,
            ));
        }
        self.outgoing = Some(Outgoing {
            transfer_id,
            timestamp_ms: profile.timestamp_ms,
        });
        self.status = SyncStatus::Sending;
        SyncOutput {
            packets,
            ..SyncOutput::default()
        }
    }

    /// Asks the device to send a `ProfileOffer` now ("sync now").
    pub fn request_offer(&mut self) -> SyncOutput {
        if !self.enabled {
            return SyncOutput::default();
        }
        self.status = SyncStatus::Requested;
        SyncOutput {
            packets: vec![build_profile_request_packet(0)],
            ..SyncOutput::default()
        }
    }
}

fn clamp_timestamp(timestamp_ms: u64, now_ms: u64) -> u64 {
    if timestamp_ms > now_ms.saturating_add(MAX_CLOCK_LEAD_MS) {
        now_ms
    } else {
        timestamp_ms
    }
}

// ---------------------------------------------------------------------------------------------
// The process-wide store
// ---------------------------------------------------------------------------------------------

static STORE: OnceLock<Mutex<ProfileStore>> = OnceLock::new();

fn store() -> &'static Mutex<ProfileStore> {
    STORE.get_or_init(|| Mutex::new(ProfileStore::in_memory()))
}

/// Runs `action` on the process-wide profile store.
pub fn with_store<T>(action: impl FnOnce(&mut ProfileStore) -> T) -> T {
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(&mut guard)
}

/// Folder, under the app data folder, of the profiles kept for single devices.
pub const DEVICE_PROFILE_DIR: &str = "device_profiles";

struct DeviceStores {
    dir: Option<PathBuf>,
    stores: std::collections::HashMap<String, ProfileStore>,
}

static DEVICE_STORES: OnceLock<Mutex<DeviceStores>> = OnceLock::new();

fn device_stores() -> &'static Mutex<DeviceStores> {
    DEVICE_STORES.get_or_init(|| {
        Mutex::new(DeviceStores {
            dir: None,
            stores: std::collections::HashMap::new(),
        })
    })
}

/// The file a device's own profile is kept in: its registry id, reduced to safe characters.
pub fn device_profile_path(dir: &Path, device_id: &str) -> PathBuf {
    let name: String = device_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(64)
        .collect();
    dir.join(DEVICE_PROFILE_DIR).join(format!("{name}.json"))
}

/// Runs `action` on the store a device syncs with: the shared store for `None`, or the store
/// kept for that device alone (`Some(registry id)`), which is a file of its own and is never
/// read for, or written from, any other device.
pub fn with_store_of<T>(device_id: Option<&str>, action: impl FnOnce(&mut ProfileStore) -> T) -> T {
    let Some(device_id) = device_id else {
        return with_store(action);
    };
    let mut guard = device_stores().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = guard.dir.clone();
    let store = guard.stores.entry(device_id.to_string()).or_insert_with(|| match &dir {
        Some(dir) => ProfileStore::load_file(device_profile_path(dir, device_id)),
        None => ProfileStore::in_memory(),
    });
    action(store)
}

/// The profile kept for one device alone, without its contents.
pub fn device_summary(device_id: &str) -> Option<ProfileSummary> {
    with_store_of(Some(device_id), |store| store.summary())
}

/// Loads the stored profile from the app data folder.
pub fn init(dir: &Path) {
    let loaded = ProfileStore::load(dir);
    with_store(|store| *store = loaded);
    let mut guard = device_stores().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.dir = Some(dir.to_path_buf());
    guard.stores.clear();
}

pub fn summary() -> Option<ProfileSummary> {
    with_store(|store| store.summary())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::device::{
        build_profile_offer_packet, parse_host_device_packet, HostDevicePacket,
    };
    use crate::protocol::packets::{parse_client_packet, ClientPacket};

    const NOW: u64 = 1_800_000_000_000;

    /// The device half of the protocol, as the Android app is specified to behave.
    struct FakeTablet {
        id: &'static str,
        schema_version: u16,
        timestamp_ms: u64,
        blob: String,
        sync_enabled: bool,
        next_transfer_id: u32,
        /// Transfer id of the offer whose data the host may still ask for.
        offered: Option<u32>,
        /// A push being received from the host.
        receiving: Option<(ProfileHeader, Vec<u8>)>,
        acks: Vec<ProfileAckPacket>,
        /// Corrupts the next upload, to exercise the checksum.
        corrupt_upload: bool,
    }

    impl FakeTablet {
        fn new(id: &'static str, timestamp_ms: u64, blob: &str) -> Self {
            Self {
                id,
                schema_version: 1,
                timestamp_ms,
                blob: blob.to_string(),
                sync_enabled: true,
                next_transfer_id: 1,
                offered: None,
                receiving: None,
                acks: Vec::new(),
                corrupt_upload: false,
            }
        }

        fn offer(&mut self) -> Vec<Vec<u8>> {
            if !self.sync_enabled {
                return Vec::new();
            }
            let transfer_id = self.next_transfer_id;
            self.next_transfer_id += 1;
            self.offered = Some(transfer_id);
            vec![build_profile_offer_packet(&ProfileHeader {
                transfer_id,
                schema_version: self.schema_version,
                flags: 0,
                timestamp_ms: self.timestamp_ms,
                total_len: self.blob.len() as u32,
                crc32: crc32(self.blob.as_bytes()),
            })]
        }

        /// Handles one host packet and returns the packets the tablet answers with.
        fn receive(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
            match parse_host_device_packet(bytes).expect("host packet parses") {
                HostDevicePacket::ProfileAck(ack) => {
                    self.acks.push(ack);
                    match ack.status {
                        PROFILE_ACK_SEND if self.offered == Some(ack.transfer_id) => {
                            let mut data = self.blob.clone().into_bytes();
                            if self.corrupt_upload {
                                self.corrupt_upload = false;
                                data[0] ^= 0xFF;
                            }
                            data.chunks(PROFILE_CHUNK_BYTES)
                                .enumerate()
                                .map(|(index, chunk)| {
                                    build_profile_chunk_packet(
                                        ack.transfer_id,
                                        (index * PROFILE_CHUNK_BYTES) as u32,
                                        chunk,
                                    )
                                })
                                .collect()
                        }
                        PROFILE_ACK_STORED => {
                            // The host may have capped the timestamp; adopt what it stored.
                            self.timestamp_ms = ack.timestamp_ms;
                            Vec::new()
                        }
                        _ => Vec::new(),
                    }
                }
                HostDevicePacket::ProfilePush(header) => {
                    if !self.sync_enabled {
                        return vec![build_profile_ack_packet(&ProfileAckPacket {
                            transfer_id: header.transfer_id,
                            status: PROFILE_ACK_SYNC_DISABLED,
                            timestamp_ms: 0,
                        })];
                    }
                    self.receiving = Some((header, Vec::new()));
                    Vec::new()
                }
                HostDevicePacket::ProfileChunk(chunk) => {
                    let Some((header, data)) = self.receiving.as_mut() else {
                        return Vec::new();
                    };
                    assert_eq!(chunk.transfer_id, header.transfer_id);
                    assert_eq!(chunk.offset as usize, data.len());
                    assert!(chunk.data.len() <= PROFILE_CHUNK_BYTES);
                    data.extend_from_slice(&chunk.data);
                    if data.len() < header.total_len as usize {
                        return Vec::new();
                    }
                    let (header, data) = self.receiving.take().unwrap();
                    assert_eq!(crc32(&data), header.crc32);
                    self.blob = String::from_utf8(data).unwrap();
                    self.timestamp_ms = header.timestamp_ms;
                    self.schema_version = header.schema_version;
                    vec![build_profile_ack_packet(&ProfileAckPacket {
                        transfer_id: header.transfer_id,
                        status: PROFILE_ACK_STORED,
                        timestamp_ms: header.timestamp_ms,
                    })]
                }
                HostDevicePacket::ProfileRequest(_) => {
                    if self.sync_enabled {
                        self.offer()
                    } else {
                        vec![build_profile_ack_packet(&ProfileAckPacket {
                            transfer_id: 0,
                            status: PROFILE_ACK_SYNC_DISABLED,
                            timestamp_ms: 0,
                        })]
                    }
                }
                HostDevicePacket::SetName(_) => Vec::new(),
            }
        }
    }

    /// The host side of one connection: a session plus the shared store.
    struct Link {
        session: SyncSession,
        stored_new: bool,
        peer_timestamp_ms: Option<u64>,
    }

    impl Link {
        fn new(enabled: bool) -> Self {
            Self {
                session: SyncSession::new(enabled),
                stored_new: false,
                peer_timestamp_ms: None,
            }
        }

        fn host_receive(&mut self, store: &mut ProfileStore, tablet: &FakeTablet, bytes: &[u8]) -> Vec<Vec<u8>> {
            let output = match parse_client_packet(bytes).expect("client packet parses") {
                ClientPacket::ProfileOffer(header) => self.session.on_offer(store, header, NOW),
                ClientPacket::ProfileChunk(chunk) => {
                    self.session.on_chunk(store, Some(tablet.id), chunk, NOW)
                }
                ClientPacket::ProfileAck(ack) => self.session.on_ack(ack),
                other => panic!("unexpected packet {other:?}"),
            };
            self.stored_new |= output.stored_new;
            if output.peer_timestamp_ms.is_some() {
                self.peer_timestamp_ms = output.peer_timestamp_ms;
            }
            output.packets
        }

        /// Delivers packets back and forth until both sides are quiet.
        fn run(
            &mut self,
            store: &mut ProfileStore,
            tablet: &mut FakeTablet,
            mut to_host: Vec<Vec<u8>>,
            mut to_tablet: Vec<Vec<u8>>,
        ) {
            for _ in 0..10_000 {
                if to_host.is_empty() && to_tablet.is_empty() {
                    return;
                }
                let mut next_to_tablet = Vec::new();
                for packet in to_host.drain(..) {
                    next_to_tablet.extend(self.host_receive(store, tablet, &packet));
                }
                let mut next_to_host = Vec::new();
                for packet in to_tablet.drain(..).chain(next_to_tablet) {
                    next_to_host.extend(tablet.receive(&packet));
                }
                to_host = next_to_host;
            }
            panic!("the exchange did not settle");
        }

        fn connect(&mut self, store: &mut ProfileStore, tablet: &mut FakeTablet) {
            let offer = tablet.offer();
            self.run(store, tablet, offer, Vec::new());
        }
    }

    #[test]
    fn first_offer_is_stored() {
        let mut store = ProfileStore::in_memory();
        let mut tablet = FakeTablet::new("a", NOW - 5_000, r#"{"macros":[1,2,3]}"#);
        let mut link = Link::new(true);
        link.connect(&mut store, &mut tablet);

        let profile = store.current().expect("stored");
        assert_eq!(profile.blob, r#"{"macros":[1,2,3]}"#);
        assert_eq!(profile.revision, 1);
        assert_eq!(profile.timestamp_ms, NOW - 5_000);
        assert_eq!(profile.source_device_id.as_deref(), Some("a"));
        assert!(link.stored_new);
        assert_eq!(link.session.status(), SyncStatus::InSync);
        assert_eq!(link.peer_timestamp_ms, Some(NOW - 5_000));
        let statuses: Vec<u8> = tablet.acks.iter().map(|ack| ack.status).collect();
        assert_eq!(statuses, vec![PROFILE_ACK_SEND, PROFILE_ACK_STORED]);
    }

    #[test]
    fn the_setup_follows_the_user_to_a_second_tablet() {
        let mut store = ProfileStore::in_memory();
        let mut first = FakeTablet::new("a", NOW - 1_000, r#"{"theme":"dusk"}"#);
        Link::new(true).connect(&mut store, &mut first);

        // The second tablet still holds an older setup.
        let mut second = FakeTablet::new("b", NOW - 90_000, r#"{"theme":"day"}"#);
        let mut link = Link::new(true);
        link.connect(&mut store, &mut second);

        assert_eq!(second.blob, r#"{"theme":"dusk"}"#);
        assert_eq!(second.timestamp_ms, NOW - 1_000);
        assert!(!link.stored_new);
        assert_eq!(store.current().unwrap().revision, 1);
        assert_eq!(link.session.status(), SyncStatus::InSync);
        assert_eq!(link.peer_timestamp_ms, Some(NOW - 1_000));
        assert_eq!(second.acks[0].status, PROFILE_ACK_NEWER_AVAILABLE);
    }

    #[test]
    fn a_tablet_without_a_profile_receives_the_stored_one() {
        let mut store = ProfileStore::in_memory();
        Link::new(true).connect(&mut store, &mut FakeTablet::new("a", NOW, r#"{"k":1}"#));
        let mut fresh = FakeTablet::new("b", 0, "");
        Link::new(true).connect(&mut store, &mut fresh);
        assert_eq!(fresh.blob, r#"{"k":1}"#);
    }

    #[test]
    fn two_empty_sides_have_nothing_to_do() {
        let mut store = ProfileStore::in_memory();
        let mut tablet = FakeTablet::new("a", 0, "");
        let mut link = Link::new(true);
        link.connect(&mut store, &mut tablet);
        assert!(store.current().is_none());
        assert_eq!(tablet.acks[0].status, PROFILE_ACK_UP_TO_DATE);
        assert_eq!(link.session.status(), SyncStatus::InSync);
    }

    #[test]
    fn the_last_writer_wins() {
        let mut store = ProfileStore::in_memory();
        let mut first = FakeTablet::new("a", NOW - 10_000, r#"{"v":"old"}"#);
        Link::new(true).connect(&mut store, &mut first);
        let mut second = FakeTablet::new("b", NOW - 2_000, r#"{"v":"new"}"#);
        let mut link = Link::new(true);
        link.connect(&mut store, &mut second);

        let profile = store.current().unwrap();
        assert_eq!(profile.blob, r#"{"v":"new"}"#);
        assert_eq!(profile.revision, 2);
        assert_eq!(profile.source_device_id.as_deref(), Some("b"));
        assert!(link.stored_new);

        // The first tablet catches up when the host pushes to it.
        let mut first_link = Link::new(true);
        let push = first_link.session.push(&store).packets;
        first_link.run(&mut store, &mut first, Vec::new(), push);
        assert_eq!(first.blob, r#"{"v":"new"}"#);
        assert_eq!(first_link.session.status(), SyncStatus::InSync);
    }

    #[test]
    fn an_unchanged_profile_is_not_transferred_again() {
        let mut store = ProfileStore::in_memory();
        let mut tablet = FakeTablet::new("a", NOW, r#"{"k":1}"#);
        Link::new(true).connect(&mut store, &mut tablet);
        tablet.acks.clear();
        let mut link = Link::new(true);
        link.connect(&mut store, &mut tablet);
        let statuses: Vec<u8> = tablet.acks.iter().map(|ack| ack.status).collect();
        assert_eq!(statuses, vec![PROFILE_ACK_UP_TO_DATE]);
        assert_eq!(store.current().unwrap().revision, 1);
        assert!(!link.stored_new);
    }

    #[test]
    fn equal_timestamps_with_different_content_take_the_devices_copy() {
        let mut store = ProfileStore::in_memory();
        Link::new(true).connect(&mut store, &mut FakeTablet::new("a", NOW, r#"{"k":1}"#));
        Link::new(true).connect(&mut store, &mut FakeTablet::new("b", NOW, r#"{"k":2}"#));
        assert_eq!(store.current().unwrap().blob, r#"{"k":2}"#);
    }

    #[test]
    fn a_newer_schema_is_not_replaced_by_an_older_one() {
        let mut store = ProfileStore::in_memory();
        let mut modern = FakeTablet::new("a", NOW - 50_000, r#"{"v":2}"#);
        modern.schema_version = 2;
        Link::new(true).connect(&mut store, &mut modern);
        let mut old_app = FakeTablet::new("b", NOW - 1_000, r#"{"v":1}"#);
        Link::new(true).connect(&mut store, &mut old_app);
        assert_eq!(store.current().unwrap().blob, r#"{"v":2}"#);
        assert_eq!(store.current().unwrap().schema_version, 2);
    }

    #[test]
    fn large_profiles_travel_in_chunks_both_ways() {
        let body = "x".repeat(3 * PROFILE_CHUNK_BYTES + 123);
        let blob = format!(r#"{{"data":"{body}"}}"#);
        let mut store = ProfileStore::in_memory();
        let mut source = FakeTablet::new("a", NOW, &blob);
        Link::new(true).connect(&mut store, &mut source);
        assert_eq!(store.current().unwrap().blob, blob);

        let mut link = Link::new(true);
        let push = link.session.push(&store).packets;
        // Header plus four chunks, none over the chunk limit.
        assert_eq!(push.len(), 5);
        assert!(push.iter().all(|packet| packet.len() <= 9 + PROFILE_CHUNK_BYTES));
        let mut target = FakeTablet::new("b", 0, "");
        link.run(&mut store, &mut target, Vec::new(), push);
        assert_eq!(target.blob, blob);
    }

    #[test]
    fn host_opt_out_refuses_and_never_pushes() {
        let mut store = ProfileStore::in_memory();
        Link::new(true).connect(&mut store, &mut FakeTablet::new("a", NOW, r#"{"k":1}"#));
        let mut tablet = FakeTablet::new("b", NOW + 1, r#"{"k":2}"#);
        let mut link = Link::new(false);
        link.connect(&mut store, &mut tablet);
        assert_eq!(tablet.acks[0].status, PROFILE_ACK_SYNC_DISABLED);
        assert_eq!(store.current().unwrap().blob, r#"{"k":1}"#);
        assert_eq!(tablet.blob, r#"{"k":2}"#);
        assert!(link.session.push(&store).packets.is_empty());
        assert!(link.session.request_offer().packets.is_empty());
        assert_eq!(link.session.status(), SyncStatus::Disabled);
    }

    #[test]
    fn device_opt_out_is_respected() {
        let mut store = ProfileStore::in_memory();
        Link::new(true).connect(&mut store, &mut FakeTablet::new("a", NOW, r#"{"k":1}"#));
        let mut tablet = FakeTablet::new("b", 0, r#"{"own":true}"#);
        tablet.sync_enabled = false;
        let mut link = Link::new(true);
        let push = link.session.push(&store).packets;
        link.run(&mut store, &mut tablet, Vec::new(), push);
        assert_eq!(tablet.blob, r#"{"own":true}"#);
        assert_eq!(link.session.status(), SyncStatus::DeviceDisabled);
    }

    #[test]
    fn sync_now_asks_the_device_for_an_offer() {
        let mut store = ProfileStore::in_memory();
        let mut tablet = FakeTablet::new("a", NOW, r#"{"k":1}"#);
        let mut link = Link::new(true);
        let request = link.session.request_offer().packets;
        assert_eq!(link.session.status(), SyncStatus::Requested);
        link.run(&mut store, &mut tablet, Vec::new(), request);
        assert_eq!(store.current().unwrap().blob, r#"{"k":1}"#);
        assert_eq!(link.session.status(), SyncStatus::InSync);
    }

    #[test]
    fn a_damaged_upload_is_rejected_and_nothing_is_stored() {
        let mut store = ProfileStore::in_memory();
        let mut tablet = FakeTablet::new("a", NOW, r#"{"k":1}"#);
        tablet.corrupt_upload = true;
        let mut link = Link::new(true);
        link.connect(&mut store, &mut tablet);
        assert!(store.current().is_none());
        assert_eq!(tablet.acks.last().unwrap().status, PROFILE_ACK_REJECTED);
        assert_eq!(link.session.status(), SyncStatus::Rejected);
        assert!(link.session.last_error().unwrap().contains("checksum"));
    }

    #[test]
    fn a_profile_that_is_not_json_is_rejected() {
        let mut store = ProfileStore::in_memory();
        let mut tablet = FakeTablet::new("a", NOW, "not json at all");
        let mut link = Link::new(true);
        link.connect(&mut store, &mut tablet);
        assert!(store.current().is_none());
        assert_eq!(tablet.acks.last().unwrap().status, PROFILE_ACK_REJECTED);
    }

    #[test]
    fn an_oversized_offer_is_refused_before_any_data() {
        let store = ProfileStore::in_memory();
        let mut session = SyncSession::new(true);
        let output = session.on_offer(
            &store,
            ProfileHeader {
                transfer_id: 1,
                schema_version: 1,
                flags: 0,
                timestamp_ms: NOW,
                total_len: MAX_PROFILE_BYTES as u32 + 1,
                crc32: 0,
            },
            NOW,
        );
        match parse_host_device_packet(&output.packets[0]).unwrap() {
            HostDevicePacket::ProfileAck(ack) => assert_eq!(ack.status, PROFILE_ACK_REJECTED),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(session.status(), SyncStatus::Rejected);
    }

    #[test]
    fn out_of_order_chunks_abort_the_transfer() {
        let mut store = ProfileStore::in_memory();
        let mut session = SyncSession::new(true);
        let blob = br#"{"k":1}"#;
        let header = ProfileHeader {
            transfer_id: 3,
            schema_version: 1,
            flags: 0,
            timestamp_ms: NOW,
            total_len: blob.len() as u32,
            crc32: crc32(blob),
        };
        session.on_offer(&store, header, NOW);
        let output = session.on_chunk(
            &mut store,
            None,
            ProfileChunkPacket {
                transfer_id: 3,
                offset: 4,
                data: blob[4..].to_vec(),
            },
            NOW,
        );
        match parse_host_device_packet(&output.packets[0]).unwrap() {
            HostDevicePacket::ProfileAck(ack) => assert_eq!(ack.status, PROFILE_ACK_REJECTED),
            other => panic!("unexpected {other:?}"),
        }
        assert!(store.current().is_none());
    }

    #[test]
    fn a_clock_far_in_the_future_is_capped_to_now() {
        let mut store = ProfileStore::in_memory();
        let mut wrong_clock = FakeTablet::new("a", NOW + 400 * 24 * 60 * 60 * 1000, r#"{"k":1}"#);
        Link::new(true).connect(&mut store, &mut wrong_clock);
        assert_eq!(store.current().unwrap().timestamp_ms, NOW);
        // The tablet adopts the stored timestamp, so the next offer is "up to date".
        assert_eq!(wrong_clock.timestamp_ms, NOW);
        // A later, correctly stamped change on another tablet still wins.
        Link::new(true).connect(&mut store, &mut FakeTablet::new("b", NOW + 60_000, r#"{"k":2}"#));
        assert_eq!(store.current().unwrap().blob, r#"{"k":2}"#);
    }

    #[test]
    fn a_newer_profile_arriving_mid_transfer_wins_over_the_upload() {
        let mut store = ProfileStore::in_memory();
        let mut slow = FakeTablet::new("a", NOW - 10_000, r#"{"k":"slow"}"#);
        let mut link = Link::new(true);
        // The offer is accepted, then another tablet stores something newer.
        let offer = slow.offer();
        let to_tablet = link.host_receive(&mut store, &slow, &offer[0]);
        Link::new(true).connect(&mut store, &mut FakeTablet::new("b", NOW, r#"{"k":"fast"}"#));
        link.run(&mut store, &mut slow, Vec::new(), to_tablet);
        assert_eq!(store.current().unwrap().blob, r#"{"k":"fast"}"#);
        assert_eq!(slow.blob, r#"{"k":"fast"}"#);
        assert!(!link.stored_new);
    }

    #[test]
    fn a_device_kept_separate_has_a_store_of_its_own() {
        let tag = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("uberdisplay-separate-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut shared = ProfileStore::load(&dir);
        let mut own = ProfileStore::load_file(device_profile_path(&dir, "dev-b"));

        // Tablet A shares; tablet B is kept separate and holds a newer profile.
        let mut tablet_a = FakeTablet::new("dev-a", NOW - 9_000, r#"{"layout":"a"}"#);
        let mut tablet_b = FakeTablet::new("dev-b", NOW - 1_000, r#"{"layout":"b"}"#);
        Link::new(true).connect(&mut shared, &mut tablet_a);
        Link::new(true).connect(&mut own, &mut tablet_b);

        // Each store holds its own device's profile: B's newer one did not become the shared
        // one, and A was not handed B's.
        assert_eq!(shared.current().unwrap().blob, r#"{"layout":"a"}"#);
        assert_eq!(own.current().unwrap().blob, r#"{"layout":"b"}"#);
        assert_eq!(tablet_a.blob, r#"{"layout":"a"}"#);
        assert_eq!(tablet_b.blob, r#"{"layout":"b"}"#);

        // After a restart both are still there, in files of their own. A separate device that
        // lost its profile gets its own back, not the shared one.
        assert!(device_profile_path(&dir, "dev-b").is_file());
        assert_eq!(ProfileStore::load(&dir).current().unwrap().timestamp_ms, NOW - 9_000);
        let mut own = ProfileStore::load_file(device_profile_path(&dir, "dev-b"));
        let mut wiped = FakeTablet::new("dev-b", 0, "");
        Link::new(true).connect(&mut own, &mut wiped);
        assert_eq!(wiped.blob, r#"{"layout":"b"}"#);

        // An id with path characters cannot leave the folder.
        let odd = device_profile_path(&dir, "../..\\evil:id");
        assert_eq!(odd.parent().unwrap(), dir.join(DEVICE_PROFILE_DIR));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_stored_profile_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!(
            "uberdisplay-profile-{}-{}",
            std::process::id(),
            crate::device_store::now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        {
            let mut store = ProfileStore::load(&dir);
            Link::new(true).connect(&mut store, &mut FakeTablet::new("a", NOW, r#"{"k":1}"#));
        }
        let store = ProfileStore::load(&dir);
        let profile = store.current().expect("loaded");
        assert_eq!(profile.blob, r#"{"k":1}"#);
        assert_eq!(profile.revision, 1);
        assert_eq!(store.summary().unwrap().size_bytes, 7);

        // A file that no longer matches its checksum is not handed out.
        let mut damaged: StoredProfile =
            serde_json::from_str(&fs::read_to_string(dir.join(PROFILE_FILE)).unwrap()).unwrap();
        damaged.blob = r#"{"k":9}"#.to_string();
        fs::write(dir.join(PROFILE_FILE), serde_json::to_string(&damaged).unwrap()).unwrap();
        assert!(ProfileStore::load(&dir).current().is_none());
        let _ = fs::remove_dir_all(dir);
    }
}
