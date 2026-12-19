use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverStatus {
    pub installed: bool,
    pub active: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub primary: bool,
    pub width: i32,
    pub height: i32,
    pub refresh_hz: i32,
    pub is_virtual: bool,
    pub color: Option<DisplayColorInfo>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayColorInfo {
    pub output_color_space: String,
    pub output_bits_per_color: Option<u32>,
}

#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayMode {
    pub width: i32,
    pub height: i32,
    pub refresh_hz: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportStatus {
    pub tcp_listening: bool,
    pub tcp_connections: u32,
    pub aoap_attached: bool,
}

#[derive(Debug, Serialize, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HostSettings {
    pub codec: String,
    pub quality: u8,
    pub refresh_cap_hz: u16,
    #[serde(default)]
    pub keyframe_interval: u16,
    pub input_mode: String,
    /// How a display is fitted to a device's screen: `fit`, `fill`, `oneToOne` or `stretch`.
    #[serde(default = "default_scaling_mode")]
    pub scaling_mode: String,
    /// Fit and fill may send a picture larger than the part of the display it shows.
    #[serde(default)]
    pub allow_upscale: bool,
}

/// The codec setting that lets the host choose: the best codec both this PC and the device
/// support (`codec::select_codec` with no preference).
pub const AUTOMATIC_CODEC: &str = "Automatic";

/// Whether a codec setting is "Automatic" (also an empty one).
pub fn is_automatic_codec(name: &str) -> bool {
    let name = name.trim();
    name.is_empty() || name.eq_ignore_ascii_case(AUTOMATIC_CODEC) || name.eq_ignore_ascii_case("auto")
}

fn default_scaling_mode() -> String {
    "fit".to_string()
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            codec: AUTOMATIC_CODEC.to_string(),
            quality: 80,
            refresh_cap_hz: 120,
            keyframe_interval: 60,
            input_mode: "Touch + Pen".to_string(),
            scaling_mode: default_scaling_mode(),
            allow_upscale: false,
        }
    }
}

#[derive(Debug, Serialize, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub status: String,
    pub last_seen: Option<String>,
    #[serde(default)]
    pub input_permissions: InputPermissions,
}

#[derive(Debug, Serialize, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct InputPermissions {
    pub enable_input: bool,
    pub touch: bool,
    pub pen: bool,
    pub keyboard: bool,
}

impl Default for InputPermissions {
    fn default() -> Self {
        Self {
            enable_input: true,
            touch: true,
            pen: true,
            keyboard: true,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub protocol_version: u16,
    pub driver: DriverStatus,
    pub transport: TransportStatus,
    pub settings: HostSettings,
    pub devices: Vec<PairedDevice>,
    pub session: SessionOverview,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodecSelection {
    pub codec_id: u8,
    pub codec_name: String,
    pub host_mask: u32,
    pub client_mask: u32,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub enum SessionLifecycle {
    Idle,
    Connecting,
    Configured,
    Streaming,
    Error,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SessionOverview {
    pub lifecycle: SessionLifecycle,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SessionStats {
    pub fps: f32,
    pub bitrate_kbps: u32,
    pub frames_sent: u64,
    pub frames_acked: u64,
    pub last_frame_bytes: u32,
    pub queue_depth: u32,
    pub dxgi_timeouts: u32,
    pub dxgi_access_lost: u32,
    pub dxgi_failures: u32,
    pub dxgi_last_bytes: u32,
    pub capture_path: String,
    pub capture_scale: String,
    /// Frame rate the session runs at after clamping to the display.
    pub target_fps: u32,
    /// Name of the encoder in use.
    pub encoder: String,
    pub keyframes_sent: u64,
    /// Readback + colour conversion time of the latest captured frame.
    pub capture_ms: f32,
    /// Average encode time per frame over the last second.
    pub encode_ms: f32,
}

impl Default for SessionStats {
    fn default() -> Self {
        Self {
            fps: 0.0,
            bitrate_kbps: 0,
            frames_sent: 0,
            frames_acked: 0,
            last_frame_bytes: 0,
            queue_depth: 0,
            dxgi_timeouts: 0,
            dxgi_access_lost: 0,
            dxgi_failures: 0,
            dxgi_last_bytes: 0,
            capture_path: "Unknown".to_string(),
            capture_scale: "Unknown".to_string(),
            target_fps: 0,
            encoder: String::new(),
            keyframes_sent: 0,
            capture_ms: 0.0,
            encode_ms: 0.0,
        }
    }
}

impl Default for AppStatus {
    fn default() -> Self {
        Self {
            protocol_version: 4,
            driver: DriverStatus {
                installed: false,
                active: false,
            },
            transport: TransportStatus {
                tcp_listening: true,
                tcp_connections: 0,
                aoap_attached: false,
            },
            settings: HostSettings::default(),
            devices: Vec::new(),
            session: SessionOverview {
                lifecycle: SessionLifecycle::Idle,
            },
        }
    }
}
