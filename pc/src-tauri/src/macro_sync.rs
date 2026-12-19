//! Gets the owner's macro pads onto devices, through the settings profile devices already
//! sync: the host-defined buttons are merged into the `macros` list of the profile stored
//! for a device (the shared one, or the device's own) and that profile is pushed.
//!
//! Only what a device needs to draw a button travels: id, label, icon, colour, place. See
//! `macros::device_buttons`.

use serde::Serialize;
use serde_json::Value;

use crate::device_store::{self, DeviceRecord, SyncMode};
use crate::macros::{self, MacroConfig, PadForDevices};
use crate::protocol::device::DEVICE_CAP_PROFILE_SYNC;

/// A device as far as sending pads goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPeer {
    /// Registry id.
    pub id: String,
    /// The device's own id (32 hex digits), once it has reported one.
    pub uid: Option<String>,
    /// Uses the shared profile (not one of its own).
    pub shared: bool,
}

impl SyncPeer {
    fn of(record: &DeviceRecord) -> Self {
        Self { id: record.id.clone(), uid: record.device_uid.clone(), shared: record.sync_enabled && record.sync_mode == SyncMode::Shared }
    }
}

/// The host-defined buttons that belong in the profile `device_id` syncs with.
///
/// A device with a profile of its own gets exactly its pads. The shared profile holds the
/// pads of every device that shares it; a pad that not all of them get is tagged with the
/// ids of those that do, so the others leave it out. When one of those has not reported its
/// id yet the pad goes untagged: the others then show buttons the host refuses for them.
pub fn desired_buttons(config: &MacroConfig, peers: &[SyncPeer], device_id: &str) -> Vec<Value> {
    let alone = peers.iter().find(|peer| peer.id == device_id).map_or(true, |peer| !peer.shared);
    if alone {
        let pads: Vec<PadForDevices<'_>> = config.pads_for(device_id).into_iter().map(|pad_id| PadForDevices { pad_id, devices: None }).collect();
        return macros::device_buttons(config, &pads);
    }
    let sharing: Vec<&SyncPeer> = peers.iter().filter(|peer| peer.shared).collect();
    let mut pads = Vec::new();
    // In the order the owner keeps the pads.
    for pad in &config.pads {
        let with_pad: Vec<&&SyncPeer> = sharing.iter().filter(|peer| config.pads_for(&peer.id).contains(&pad.id.as_str())).collect();
        if with_pad.is_empty() {
            continue;
        }
        let everyone = with_pad.len() == sharing.len();
        let uids: Option<Vec<String>> = with_pad.iter().map(|peer| peer.uid.clone()).collect();
        pads.push(PadForDevices { pad_id: &pad.id, devices: if everyone { None } else { uids } });
    }
    macros::device_buttons(config, &pads)
}

/// Where a device stands with the owner's pads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PadSyncState {
    /// The device has the pads as they are now.
    InSync,
    /// The pads changed since they were last sent: "Send to device" is needed.
    Pending,
    /// Sent to the connected device; it has not confirmed yet.
    Sending,
    /// Ready for the device; it gets them when it connects.
    Offline,
    /// Profile sync is off for the device, so nothing can be sent.
    SyncOff,
    /// The device's app has no profile sync.
    Unsupported,
    /// No pad is assigned and the device holds none.
    NothingAssigned,
}

/// What decides the state, gathered from the stores.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncFacts {
    pub sync_enabled: bool,
    pub supports_sync: bool,
    pub connected: bool,
    pub desired: Vec<Value>,
    /// The host-defined buttons in the profile stored for the device, and its timestamp.
    pub stored: Option<(Vec<Value>, u64)>,
    /// The timestamp of the profile the device last confirmed to hold.
    pub device_timestamp_ms: Option<u64>,
}

pub fn judge(facts: &SyncFacts) -> PadSyncState {
    let stored_buttons = facts.stored.as_ref().map(|(buttons, _)| buttons.as_slice()).unwrap_or_default();
    if facts.desired.is_empty() && stored_buttons.is_empty() {
        return PadSyncState::NothingAssigned;
    }
    if !facts.sync_enabled {
        return PadSyncState::SyncOff;
    }
    if !facts.supports_sync {
        return PadSyncState::Unsupported;
    }
    if facts.desired.as_slice() != stored_buttons {
        return PadSyncState::Pending;
    }
    let has_it = facts.stored.as_ref().is_some_and(|(_, timestamp)| facts.device_timestamp_ms == Some(*timestamp));
    match (has_it, facts.connected) {
        (true, _) => PadSyncState::InSync,
        (false, true) => PadSyncState::Sending,
        (false, false) => PadSyncState::Offline,
    }
}

impl PadSyncState {
    /// One plain sentence for the interface.
    pub fn sentence(self) -> &'static str {
        match self {
            PadSyncState::InSync => "The device has these pads.",
            PadSyncState::Pending => "The pads changed since they were last sent. Send them to the device.",
            PadSyncState::Sending => "Sent. Waiting for the device to confirm.",
            PadSyncState::Offline => "Ready. The device gets them when it connects.",
            PadSyncState::SyncOff => "Profile sync is off for this device, so pads cannot be sent. Switch it on in the device's settings.",
            PadSyncState::Unsupported => "This device's app cannot receive pads. Update UberDisplay on the device.",
            PadSyncState::NothingAssigned => "No pad is assigned to this device.",
        }
    }
}

/// One device in the Macros view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceMacroStatus {
    pub device_id: String,
    pub name: String,
    pub connected: bool,
    /// Remote input is on for the device (the master switch).
    pub input_on: bool,
    /// "Macros / host actions" is on for the device.
    pub macros_on: bool,
    /// Whether the device follows the default pads, or has a list of its own.
    pub own_pads: bool,
    pub pad_ids: Vec<String>,
    /// How many host-defined buttons it gets.
    pub buttons: usize,
    /// Shares its profile with other devices.
    pub shared_profile: bool,
    pub state: PadSyncState,
    pub detail: String,
}

fn scope(record: &DeviceRecord) -> Option<&str> {
    match record.sync_mode {
        SyncMode::Shared => None,
        SyncMode::Separate => Some(record.id.as_str()),
    }
}

fn stored_for(record: &DeviceRecord) -> Option<(String, u64)> {
    crate::profile_sync::with_store_of(scope(record), |store| store.current().map(|profile| (profile.blob.clone(), profile.timestamp_ms)))
}

fn facts_for(config: &MacroConfig, peers: &[SyncPeer], record: &DeviceRecord, connected: bool) -> SyncFacts {
    SyncFacts {
        sync_enabled: record.sync_enabled,
        // A device that never connected has not said yet; it is not held against it.
        supports_sync: record.capabilities == 0 || record.capabilities & DEVICE_CAP_PROFILE_SYNC != 0,
        connected,
        desired: desired_buttons(config, peers, &record.id),
        stored: stored_for(record).map(|(blob, timestamp)| (macros::host_buttons_in_profile(&blob), timestamp)),
        device_timestamp_ms: record.profile_timestamp_ms,
    }
}

/// Every known device with its pads and where it stands.
pub fn statuses() -> Vec<DeviceMacroStatus> {
    let config = macros::config();
    let records = device_store::list();
    let peers: Vec<SyncPeer> = records.iter().map(SyncPeer::of).collect();
    records
        .iter()
        .map(|record| {
            let link = crate::host_transport::snapshot(&record.id);
            let connected = crate::host_transport::is_device_connected(&record.id);
            let state = judge(&facts_for(&config, &peers, record, connected));
            let pad_ids: Vec<String> = config.pads_for(&record.id).into_iter().map(str::to_string).collect();
            let buttons = pad_ids.iter().filter_map(|pad_id| config.pad(pad_id)).flat_map(|pad| &pad.pages).map(|page| page.buttons.len()).sum();
            DeviceMacroStatus {
                device_id: record.id.clone(),
                name: record.name.clone(),
                connected,
                input_on: link.as_ref().map_or_else(|| crate::input_config::defaults().enable_input, |link| link.input_settings.enable_input),
                macros_on: config.enabled_for(&record.id),
                own_pads: config.devices.get(&record.id).is_some_and(|device| device.pads.is_some()),
                pad_ids,
                buttons,
                shared_profile: record.sync_enabled && record.sync_mode == SyncMode::Shared,
                state,
                detail: state.sentence().to_string(),
            }
        })
        .collect()
}

/// Merges the device's pads into the profile it syncs with, stores it and pushes it. A
/// device that is not connected gets it when it connects. Returns where it stands after.
pub fn send_to_device(device_id: &str) -> Result<PadSyncState, String> {
    let record = device_store::get(device_id).ok_or_else(|| "This device is not known any more.".to_string())?;
    if !record.sync_enabled {
        return Err(PadSyncState::SyncOff.sentence().to_string());
    }
    let connected = crate::host_transport::is_device_connected(device_id);
    if record.capabilities != 0 && record.capabilities & DEVICE_CAP_PROFILE_SYNC == 0 {
        return Err(PadSyncState::Unsupported.sentence().to_string());
    }
    let config = macros::config();
    let peers: Vec<SyncPeer> = device_store::list().iter().map(SyncPeer::of).collect();
    let desired = desired_buttons(&config, &peers, device_id);

    let mut stored = stored_for(&record);
    if stored.is_none() && connected {
        // The host holds no profile for the device yet: ask for the device's own first, so
        // its settings and its own buttons are kept.
        if crate::host_transport::sync_now(device_id).is_ok() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2_500);
            while stored.is_none() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(100));
                stored = stored_for(&record);
            }
        }
    }
    let already = stored.as_ref().is_some_and(|(blob, _)| macros::host_buttons_in_profile(blob) == desired);
    if !already {
        let merged = macros::merge_into_profile(stored.as_ref().map(|(blob, _)| blob.as_str()), &desired)?;
        crate::profile_sync::with_store_of(scope(&record), |store| store.store_host_edit(merged, device_store::now_ms()))?;
        crate::event_log::info(
            Some(device_id),
            "macro.pads.stored",
            format!("Put {} host-defined button(s) into the settings profile this device syncs with.", desired.len()),
        );
    }
    match record.sync_mode {
        SyncMode::Separate if connected => crate::host_transport::push_profile_to(device_id)?,
        SyncMode::Separate => {}
        // Everyone who shares the profile gets it; each shows the pads meant for it.
        SyncMode::Shared => crate::host_transport::push_profile_to_others(""),
    }
    let record = device_store::get(device_id).unwrap_or(record);
    Ok(judge(&facts_for(&config, &peers, &record, connected)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::tests::sample;
    use crate::macros::DeviceMacros;
    use serde_json::json;

    fn peer(id: &str, uid: Option<&str>, shared: bool) -> SyncPeer {
        SyncPeer { id: id.into(), uid: uid.map(str::to_string), shared }
    }

    fn ids(buttons: &[Value]) -> Vec<&str> {
        buttons.iter().map(|button| button["hostAction"].as_str().unwrap()).collect()
    }

    #[test]
    fn a_device_with_its_own_profile_gets_exactly_its_pads() {
        let mut config = sample();
        config.devices.insert("b".into(), DeviceMacros { enabled: None, pads: Some(vec!["media".into()]) });
        let peers = [peer("a", Some("aa"), true), peer("b", Some("bb"), false)];
        let buttons = desired_buttons(&config, &peers, "b");
        assert_eq!(ids(&buttons), vec!["play"]);
        assert!(buttons.iter().all(|button| button.get("devices").is_none()));
        // A device the registry does not list is treated the same way.
        assert_eq!(ids(&desired_buttons(&config, &peers, "unknown")), vec!["copy", "build"]);
    }

    #[test]
    fn the_shared_profile_holds_everyones_pads_tagged_when_not_for_all() {
        let mut config = sample();
        // a: the default pads (edit). b: media as well. c shares nothing (own profile).
        config.devices.insert("b".into(), DeviceMacros { enabled: None, pads: Some(vec!["edit".into(), "media".into()]) });
        config.devices.insert("c".into(), DeviceMacros { enabled: None, pads: Some(vec!["media".into()]) });
        let peers = [peer("a", Some("aa"), true), peer("b", Some("bb"), true), peer("c", Some("cc"), false)];
        let for_a = desired_buttons(&config, &peers, "a");
        assert_eq!(for_a, desired_buttons(&config, &peers, "b"), "both share one profile");
        assert_eq!(ids(&for_a), vec!["copy", "build", "play"]);
        // The pad both get is untagged; the one only b gets names b, and not c.
        assert!(for_a[0].get("devices").is_none() && for_a[1].get("devices").is_none());
        assert_eq!(for_a[2]["devices"], json!(["bb"]));
        // b has not reported its id yet: the pad cannot be tagged.
        let peers = [peer("a", Some("aa"), true), peer("b", None, true)];
        assert!(desired_buttons(&config, &peers, "a")[2].get("devices").is_none());
        // Nothing a button does travels.
        let text = serde_json::to_string(&for_a).unwrap();
        for secret in ["steps", "script", "dotnet", "Ctrl+C", "program", "args"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }

    #[test]
    fn the_state_says_what_the_owner_has_to_do() {
        let desired = vec![json!({"hostAction": "copy"})];
        let base = SyncFacts { sync_enabled: true, supports_sync: true, connected: true, desired: desired.clone(), stored: None, device_timestamp_ms: None };
        assert_eq!(judge(&base), PadSyncState::Pending);
        let stored = SyncFacts { stored: Some((desired.clone(), 50)), ..base.clone() };
        assert_eq!(judge(&stored), PadSyncState::Sending);
        assert_eq!(judge(&SyncFacts { connected: false, ..stored.clone() }), PadSyncState::Offline);
        assert_eq!(judge(&SyncFacts { device_timestamp_ms: Some(50), ..stored.clone() }), PadSyncState::InSync);
        assert_eq!(judge(&SyncFacts { device_timestamp_ms: Some(50), connected: false, ..stored.clone() }), PadSyncState::InSync);
        assert_eq!(judge(&SyncFacts { device_timestamp_ms: Some(49), ..stored.clone() }), PadSyncState::Sending);
        // The pads changed after they were sent.
        let changed = SyncFacts { desired: vec![json!({"hostAction": "paste"})], device_timestamp_ms: Some(50), ..stored.clone() };
        assert_eq!(judge(&changed), PadSyncState::Pending);
        // Unassigned, but the device still holds buttons: they have to be taken away.
        assert_eq!(judge(&SyncFacts { desired: Vec::new(), device_timestamp_ms: Some(50), ..stored.clone() }), PadSyncState::Pending);
        assert_eq!(judge(&SyncFacts { desired: Vec::new(), ..base.clone() }), PadSyncState::NothingAssigned);
        assert_eq!(judge(&SyncFacts { sync_enabled: false, ..stored.clone() }), PadSyncState::SyncOff);
        assert_eq!(judge(&SyncFacts { supports_sync: false, ..stored }), PadSyncState::Unsupported);
        for state in [PadSyncState::InSync, PadSyncState::Pending, PadSyncState::Sending, PadSyncState::Offline, PadSyncState::SyncOff, PadSyncState::Unsupported, PadSyncState::NothingAssigned] {
            assert!(state.sentence().ends_with('.'));
        }
    }

    #[test]
    fn merging_keeps_the_devices_own_profile_and_a_host_edit_is_newer() {
        let own = r#"{"format":"uberdisplay-settings","version":1,"settings":{"theme":"dark"},"macros":[{"label":"Undo","keys":"Ctrl+Z","color":"plain"}]}"#;
        let config = sample();
        let desired = desired_buttons(&config, &[peer("a", None, false)], "a");
        let merged = macros::merge_into_profile(Some(own), &desired).unwrap();
        assert_eq!(macros::host_buttons_in_profile(&merged), desired);
        let document: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(document["settings"]["theme"], "dark");
        assert_eq!(document["macros"][0]["keys"], "Ctrl+Z");
        // Stored as newer than what was there, even when the clock says otherwise.
        let mut store = crate::profile_sync::ProfileStore::in_memory();
        assert_eq!(store.store_host_edit(own.to_string(), 1_000).unwrap(), 1_000);
        assert_eq!(store.store_host_edit(merged.clone(), 900).unwrap(), 1_001);
        assert_eq!(store.current().unwrap().blob, merged);
        assert_eq!(store.current().unwrap().source_device_id, None);
        assert!(store.store_host_edit("x".repeat(crate::profile_sync::MAX_PROFILE_BYTES + 1), 2_000).is_err());
        // Sending again changes nothing.
        let again = macros::merge_into_profile(Some(&merged), &desired).unwrap();
        assert_eq!(again, merged);
    }
}
