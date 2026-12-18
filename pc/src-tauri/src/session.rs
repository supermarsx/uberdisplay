//! Preparing a video session: codec negotiation and the `Configure` packet.
//!
//! Shared by the GUI's session commands and the headless stream check, so both negotiate and
//! configure a tablet the same way.

use std::time::{Duration, Instant};

use crate::app_state::{CodecSelection, SessionLifecycle};
use crate::codec::{self, CodecId};
use crate::protocol::packets::{build_configure_packet, ConfigurePacket};
use crate::{encoder, host_transport, session_state};

/// How long `configure_connected_session` waits for the tablet's `Capabilities`.
const CAPABILITIES_WAIT: Duration = Duration::from_millis(750);

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub width: i32,
    pub height: i32,
    pub host_width: i32,
    pub host_height: i32,
    pub encoder_id: i32,
    pub client_codec_mask: u32,
    pub preferred_codec: Option<CodecId>,
}

pub struct SessionPrepareResult {
    pub selection: CodecSelection,
    pub configure_bytes: Vec<u8>,
}

pub fn prepare_session(config: SessionConfig) -> Result<SessionPrepareResult, String> {
    let host_mask = codec::host_codec_mask();
    let selected = codec::select_codec(host_mask, config.client_codec_mask, config.preferred_codec)
        .ok_or_else(|| "No compatible codec found".to_string())?;

    let configure = ConfigurePacket {
        width: config.width,
        height: config.height,
        host_width: config.host_width,
        host_height: config.host_height,
        encoder_id: config.encoder_id,
        codec_id: Some(selected as u8),
        codec_profile: 0,
        codec_level: 0,
        codec_flags: 0,
    };

    Ok(SessionPrepareResult {
        selection: CodecSelection {
            codec_id: selected as u8,
            codec_name: codec::codec_name(selected).to_string(),
            host_mask,
            client_mask: config.client_codec_mask,
        },
        configure_bytes: build_configure_packet(configure),
    })
}

/// Sends capabilities and the session configuration over the connection just made to the
/// active device at `host:port`, and remembers them for reconnecting.
///
/// The codec is the preferred one when both sides have it, else the best both have; it is
/// never one the tablet did not list. `config.client_codec_mask` is what the caller believes
/// the tablet decodes; the mask the tablet announced narrows it.
pub fn configure_connected_session(
    host: String,
    port: u16,
    mut config: SessionConfig,
) -> Result<CodecSelection, String> {
    // Carries the feature flags, so it must not differ from the one sent at connect.
    let caps_packet = host_transport::host_capabilities_packet();
    host_transport::send_framed_packet(&caps_packet)?;

    // The tablet announces what it can decode as soon as the host connects. Give that a
    // moment to arrive and never pick a codec it did not list.
    let caps_deadline = Instant::now() + CAPABILITIES_WAIT;
    let mut announced_mask = host_transport::take_last_client_codec_mask();
    while announced_mask.is_none() && Instant::now() < caps_deadline {
        std::thread::sleep(Duration::from_millis(10));
        announced_mask = host_transport::take_last_client_codec_mask();
    }
    if let Some(mask) = announced_mask {
        config.client_codec_mask &= mask;
    }

    let (width, height, encoder_id) = (config.width, config.height, config.encoder_id);
    let result = prepare_session(config).map_err(|err| {
        session_state::update_lifecycle(SessionLifecycle::Error);
        err
    })?;
    if let Some(codec_id) = codec::codec_id_from_name(&result.selection.codec_name) {
        session_state::update_codec(codec_id);
    }
    session_state::update_config(width, height, encoder_id);
    host_transport::send_framed_packet(&result.configure_bytes)?;
    host_transport::set_last_session(
        host,
        port,
        caps_packet.clone(),
        result.configure_bytes.clone(),
    );
    session_state::update_lifecycle(SessionLifecycle::Configured);
    let backend = encoder::select_backend(None);
    session_state::update_backend(backend);
    Ok(result.selection)
}
