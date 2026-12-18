//! Android Open Accessory (AOA) switch sequence.
//!
//! Pure logic over [`ControlPipe`]: nothing here touches an operating system
//! API, so the whole sequence is unit-tested against a mock.
//!
//! The sequence, all vendor requests to the device recipient on endpoint 0:
//!
//! 1. `51` IN, 2 bytes: protocol version (little endian). `0` or a stall means
//!    the device does not speak AOA.
//! 2. `52` OUT, once per identity string: `wIndex` is the string id, the data
//!    is the UTF-8 string with a terminating NUL.
//! 3. `53` OUT, no data: start accessory mode. The device drops off the bus
//!    and comes back as `18D1:2D00` (or `2D01` with USB debugging on).

use std::fmt;
use std::time::Duration;

/// `bRequest` of "get protocol".
pub const REQ_GET_PROTOCOL: u8 = 51;
/// `bRequest` of "send string".
pub const REQ_SEND_STRING: u8 = 52;
/// `bRequest` of "start accessory".
pub const REQ_START: u8 = 53;

/// `bmRequestType` for the IN request: device-to-host, vendor, device.
pub const REQUEST_TYPE_IN: u8 = 0xC0;
/// `bmRequestType` for the OUT requests: host-to-device, vendor, device.
pub const REQUEST_TYPE_OUT: u8 = 0x40;

/// Google's vendor id, used by every Android device once in accessory mode.
pub const ACCESSORY_VENDOR_ID: u16 = 0x18D1;
/// Accessory mode.
pub const PID_ACCESSORY: u16 = 0x2D00;
/// Accessory mode with the adb interface (USB debugging is on).
pub const PID_ACCESSORY_ADB: u16 = 0x2D01;
/// Accessory mode with the audio interface. This crate never asks for audio,
/// but a device left in that mode by another host is still an accessory.
pub const PID_ACCESSORY_AUDIO: u16 = 0x2D04;
/// Accessory mode with audio and adb.
pub const PID_ACCESSORY_AUDIO_ADB: u16 = 0x2D05;

/// String ids of request 52.
pub const STRING_MANUFACTURER: u16 = 0;
pub const STRING_MODEL: u16 = 1;
pub const STRING_DESCRIPTION: u16 = 2;
pub const STRING_VERSION: u16 = 3;
pub const STRING_URI: u16 = 4;
pub const STRING_SERIAL: u16 = 5;

/// Longest identity string in bytes, terminating NUL included.
pub const MAX_STRING_BYTES: usize = 256;

/// Time allowed for each control request.
pub const CONTROL_TIMEOUT: Duration = Duration::from_millis(1000);

/// True for the product ids that carry the accessory interface.
pub fn is_accessory_pid(pid: u16) -> bool {
    matches!(
        pid,
        PID_ACCESSORY | PID_ACCESSORY_ADB | PID_ACCESSORY_AUDIO | PID_ACCESSORY_AUDIO_ADB
    )
}

/// True for the accessory product ids that also carry the adb interface.
pub fn accessory_pid_has_adb(pid: u16) -> bool {
    matches!(pid, PID_ACCESSORY_ADB | PID_ACCESSORY_AUDIO_ADB)
}

/// Why a control request failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlError {
    /// The device answered with a stall: it does not know the request.
    Stall,
    /// No answer in time.
    Timeout,
    /// The device left the bus.
    Disconnected,
    /// The operating system refused access to the device.
    AccessDenied,
    /// Anything else, with the back end's own words.
    Other(String),
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ControlError::Stall => write!(f, "the device stalled the request"),
            ControlError::Timeout => write!(f, "the request timed out"),
            ControlError::Disconnected => write!(f, "the device disconnected"),
            ControlError::AccessDenied => write!(f, "access to the device was denied"),
            ControlError::Other(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for ControlError {}

/// Endpoint-0 vendor requests to the device recipient.
///
/// Implementations add the request type themselves: [`REQUEST_TYPE_IN`] for
/// `control_in`, [`REQUEST_TYPE_OUT`] for `control_out`.
pub trait ControlPipe {
    /// Vendor IN request. Returns the number of bytes the device sent.
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, ControlError>;

    /// Vendor OUT request.
    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), ControlError>;
}

impl<T: ControlPipe + ?Sized> ControlPipe for &mut T {
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, ControlError> {
        (**self).control_in(request, value, index, buf, timeout)
    }
    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), ControlError> {
        (**self).control_out(request, value, index, data, timeout)
    }
}

impl<T: ControlPipe + ?Sized> ControlPipe for Box<T> {
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, ControlError> {
        (**self).control_in(request, value, index, buf, timeout)
    }
    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), ControlError> {
        (**self).control_out(request, value, index, data, timeout)
    }
}

/// The six strings the tablet matches its accessory filter against.
///
/// The Android app's filter matches manufacturer `UberDisplay` and model
/// `AOAP`. The version is always sent: Android before 12 crashes its USB
/// service when a filter names a version and the accessory sends none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessoryIdentity {
    pub manufacturer: String,
    pub model: String,
    pub description: String,
    pub version: String,
    pub uri: String,
    pub serial: String,
}

/// Manufacturer string of the UberDisplay accessory.
pub const MANUFACTURER: &str = "UberDisplay";
/// Model string of the UberDisplay accessory.
pub const MODEL: &str = "AOAP";
/// Version string of the UberDisplay accessory.
pub const VERSION: &str = "1";
/// Description shown by Android in its accessory dialog.
pub const DESCRIPTION: &str = "UberDisplay host";
/// Where Android sends the user when no installed app matches.
pub const URI: &str = "https://github.com/supermarsx/uberdisplay";

impl AccessoryIdentity {
    /// The UberDisplay identity. `host_serial` names this host to the tablet;
    /// it is not the tablet's serial number.
    pub fn uberdisplay(host_serial: &str) -> Self {
        AccessoryIdentity {
            manufacturer: MANUFACTURER.to_string(),
            model: MODEL.to_string(),
            description: DESCRIPTION.to_string(),
            version: VERSION.to_string(),
            uri: URI.to_string(),
            serial: host_serial.to_string(),
        }
    }

    /// The strings in the order they are sent, with their string ids.
    pub fn strings(&self) -> [(u16, &str); 6] {
        [
            (STRING_MANUFACTURER, self.manufacturer.as_str()),
            (STRING_MODEL, self.model.as_str()),
            (STRING_DESCRIPTION, self.description.as_str()),
            (STRING_VERSION, self.version.as_str()),
            (STRING_URI, self.uri.as_str()),
            (STRING_SERIAL, self.serial.as_str()),
        ]
    }

    /// Checks every string before anything is sent to the device.
    pub fn validate(&self) -> Result<(), AoaError> {
        for (id, s) in self.strings() {
            if s.as_bytes().contains(&0) {
                return Err(AoaError::InvalidString {
                    id,
                    reason: "contains a NUL byte",
                });
            }
            if s.len() + 1 > MAX_STRING_BYTES {
                return Err(AoaError::InvalidString {
                    id,
                    reason: "longer than 255 bytes",
                });
            }
        }
        if self.manufacturer.is_empty() || self.model.is_empty() {
            return Err(AoaError::InvalidString {
                id: if self.manufacturer.is_empty() {
                    STRING_MANUFACTURER
                } else {
                    STRING_MODEL
                },
                reason: "must not be empty",
            });
        }
        Ok(())
    }
}

/// The wire form of one identity string: UTF-8 plus a terminating NUL.
pub fn encode_string(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

/// Which step of the sequence failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    GetProtocol,
    SendString(u16),
    Start,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::GetProtocol => write!(f, "get protocol (51)"),
            Step::SendString(id) => write!(f, "send string {id} (52)"),
            Step::Start => write!(f, "start accessory (53)"),
        }
    }
}

/// Failure of the switch sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AoaError {
    /// An identity string cannot be sent. Nothing was sent to the device.
    InvalidString { id: u16, reason: &'static str },
    /// The device stalled request 51 or reported protocol 0: not an Android
    /// device, or accessory mode is disabled on it.
    NotSupported,
    /// Request 51 returned fewer than two bytes.
    ShortProtocolReply(usize),
    /// A request failed.
    Control { step: Step, error: ControlError },
}

impl fmt::Display for AoaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AoaError::InvalidString { id, reason } => {
                write!(f, "accessory string {id} {reason}")
            }
            AoaError::NotSupported => {
                write!(f, "the device does not support Android accessory mode")
            }
            AoaError::ShortProtocolReply(n) => {
                write!(f, "get protocol returned {n} byte(s), expected 2")
            }
            AoaError::Control { step, error } => write!(f, "{step} failed: {error}"),
        }
    }
}

impl std::error::Error for AoaError {}

/// Request 51. Read-only: it does not change the device.
///
/// Returns the protocol version, `1` or `2` on real devices.
pub fn get_protocol<P: ControlPipe>(pipe: &mut P) -> Result<u16, AoaError> {
    let mut buf = [0u8; 2];
    let n = pipe
        .control_in(REQ_GET_PROTOCOL, 0, 0, &mut buf, CONTROL_TIMEOUT)
        .map_err(|error| match error {
            ControlError::Stall => AoaError::NotSupported,
            error => AoaError::Control {
                step: Step::GetProtocol,
                error,
            },
        })?;
    if n < 2 {
        return Err(AoaError::ShortProtocolReply(n));
    }
    let version = u16::from_le_bytes(buf);
    if version == 0 {
        return Err(AoaError::NotSupported);
    }
    Ok(version)
}

/// Request 52 for every identity string, in id order.
pub fn send_strings<P: ControlPipe>(
    pipe: &mut P,
    identity: &AccessoryIdentity,
) -> Result<(), AoaError> {
    identity.validate()?;
    for (id, s) in identity.strings() {
        pipe.control_out(REQ_SEND_STRING, 0, id, &encode_string(s), CONTROL_TIMEOUT)
            .map_err(|error| AoaError::Control {
                step: Step::SendString(id),
                error,
            })?;
    }
    Ok(())
}

/// Request 53. Returns `false` when the device left the bus before the
/// request was acknowledged, which some host controllers report for a switch
/// that worked; the caller finds out by watching for the re-enumeration.
pub fn start_accessory<P: ControlPipe>(pipe: &mut P) -> Result<bool, AoaError> {
    match pipe.control_out(REQ_START, 0, 0, &[], CONTROL_TIMEOUT) {
        Ok(()) => Ok(true),
        Err(ControlError::Disconnected) => Ok(false),
        Err(error) => Err(AoaError::Control {
            step: Step::Start,
            error,
        }),
    }
}

/// What the switch sequence observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchReport {
    /// AOA protocol version the device reported.
    pub protocol: u16,
    /// False when the device vanished before acknowledging request 53.
    pub start_acknowledged: bool,
}

/// The whole sequence: 51, six times 52, then 53.
///
/// This changes device state: the tablet leaves its current USB mode. The
/// caller must then wait for the device to come back in accessory mode (see
/// `discover::wait_for_accessory`).
pub fn switch_to_accessory<P: ControlPipe>(
    pipe: &mut P,
    identity: &AccessoryIdentity,
) -> Result<SwitchReport, AoaError> {
    identity.validate()?;
    let protocol = get_protocol(pipe)?;
    send_strings(pipe, identity)?;
    let start_acknowledged = start_accessory(pipe)?;
    Ok(SwitchReport {
        protocol,
        start_acknowledged,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        In { request: u8, value: u16, index: u16, len: usize },
        Out { request: u8, value: u16, index: u16, data: Vec<u8> },
    }

    #[derive(Default)]
    struct Mock {
        calls: Vec<Call>,
        protocol_reply: Option<Result<Vec<u8>, ControlError>>,
        fail_out_at: Option<(usize, ControlError)>,
        outs: usize,
    }

    impl Mock {
        fn with_protocol(v: u16) -> Self {
            Mock {
                protocol_reply: Some(Ok(v.to_le_bytes().to_vec())),
                ..Default::default()
            }
        }
    }

    impl ControlPipe for Mock {
        fn control_in(
            &mut self,
            request: u8,
            value: u16,
            index: u16,
            buf: &mut [u8],
            timeout: Duration,
        ) -> Result<usize, ControlError> {
            assert_eq!(timeout, CONTROL_TIMEOUT);
            self.calls.push(Call::In {
                request,
                value,
                index,
                len: buf.len(),
            });
            let reply = self.protocol_reply.clone().expect("unexpected IN")?;
            buf[..reply.len()].copy_from_slice(&reply);
            Ok(reply.len())
        }

        fn control_out(
            &mut self,
            request: u8,
            value: u16,
            index: u16,
            data: &[u8],
            _timeout: Duration,
        ) -> Result<(), ControlError> {
            self.calls.push(Call::Out {
                request,
                value,
                index,
                data: data.to_vec(),
            });
            let n = self.outs;
            self.outs += 1;
            if let Some((at, err)) = &self.fail_out_at {
                if *at == n {
                    return Err(err.clone());
                }
            }
            Ok(())
        }
    }

    fn identity() -> AccessoryIdentity {
        AccessoryIdentity::uberdisplay("HOST-01")
    }

    #[test]
    fn identity_matches_the_android_filter() {
        let id = identity();
        assert_eq!(id.manufacturer, "UberDisplay");
        assert_eq!(id.model, "AOAP");
        assert_eq!(id.version, "1");
        assert!(!id.description.is_empty());
        assert!(id.uri.starts_with("https://"));
        assert_eq!(id.serial, "HOST-01");
    }

    #[test]
    fn full_sequence_sends_exact_requests_in_order() {
        let mut mock = Mock::with_protocol(2);
        let report = switch_to_accessory(&mut mock, &identity()).unwrap();
        assert_eq!(
            report,
            SwitchReport {
                protocol: 2,
                start_acknowledged: true
            }
        );
        let s = |index: u16, text: &str| Call::Out {
            request: 52,
            value: 0,
            index,
            data: [text.as_bytes(), &[0]].concat(),
        };
        assert_eq!(
            mock.calls,
            vec![
                Call::In {
                    request: 51,
                    value: 0,
                    index: 0,
                    len: 2
                },
                s(0, "UberDisplay"),
                s(1, "AOAP"),
                s(2, DESCRIPTION),
                s(3, "1"),
                s(4, URI),
                s(5, "HOST-01"),
                Call::Out {
                    request: 53,
                    value: 0,
                    index: 0,
                    data: vec![]
                },
            ]
        );
    }

    #[test]
    fn string_is_utf8_with_one_trailing_nul() {
        assert_eq!(encode_string("AOAP"), b"AOAP\0");
        assert_eq!(encode_string(""), b"\0");
        assert_eq!(encode_string("é"), [0xC3, 0xA9, 0]);
    }

    #[test]
    fn stall_on_get_protocol_means_not_supported() {
        let mut mock = Mock {
            protocol_reply: Some(Err(ControlError::Stall)),
            ..Default::default()
        };
        assert_eq!(
            switch_to_accessory(&mut mock, &identity()),
            Err(AoaError::NotSupported)
        );
        assert_eq!(mock.calls.len(), 1, "nothing may follow a failed probe");
    }

    #[test]
    fn protocol_zero_means_not_supported() {
        let mut mock = Mock::with_protocol(0);
        assert_eq!(get_protocol(&mut mock), Err(AoaError::NotSupported));
    }

    #[test]
    fn short_protocol_reply_is_rejected() {
        let mut mock = Mock {
            protocol_reply: Some(Ok(vec![1])),
            ..Default::default()
        };
        assert_eq!(
            switch_to_accessory(&mut mock, &identity()),
            Err(AoaError::ShortProtocolReply(1))
        );
        assert_eq!(mock.calls.len(), 1);
    }

    #[test]
    fn other_probe_errors_keep_their_cause() {
        let mut mock = Mock {
            protocol_reply: Some(Err(ControlError::AccessDenied)),
            ..Default::default()
        };
        assert_eq!(
            get_protocol(&mut mock),
            Err(AoaError::Control {
                step: Step::GetProtocol,
                error: ControlError::AccessDenied
            })
        );
    }

    #[test]
    fn invalid_strings_are_rejected_before_any_io() {
        let mut id = identity();
        id.serial = "a\0b".to_string();
        let mut mock = Mock::with_protocol(2);
        assert!(matches!(
            switch_to_accessory(&mut mock, &id),
            Err(AoaError::InvalidString { id: 5, .. })
        ));
        assert!(mock.calls.is_empty());

        let mut id = identity();
        id.description = "x".repeat(256);
        assert!(matches!(
            id.validate(),
            Err(AoaError::InvalidString { id: 2, .. })
        ));
        id.description = "x".repeat(255);
        assert_eq!(id.validate(), Ok(()));

        let mut id = identity();
        id.model.clear();
        assert!(matches!(
            id.validate(),
            Err(AoaError::InvalidString { id: 1, .. })
        ));
    }

    #[test]
    fn failure_while_sending_strings_never_starts_accessory_mode() {
        let mut mock = Mock::with_protocol(1);
        mock.fail_out_at = Some((2, ControlError::Timeout));
        assert_eq!(
            switch_to_accessory(&mut mock, &identity()),
            Err(AoaError::Control {
                step: Step::SendString(2),
                error: ControlError::Timeout
            })
        );
        assert!(!mock
            .calls
            .iter()
            .any(|c| matches!(c, Call::Out { request: 53, .. })));
    }

    #[test]
    fn disconnect_during_start_is_reported_not_failed() {
        let mut mock = Mock::with_protocol(2);
        mock.fail_out_at = Some((6, ControlError::Disconnected));
        let report = switch_to_accessory(&mut mock, &identity()).unwrap();
        assert!(!report.start_acknowledged);
    }

    #[test]
    fn stall_during_start_fails() {
        let mut mock = Mock::with_protocol(2);
        mock.fail_out_at = Some((6, ControlError::Stall));
        assert_eq!(
            switch_to_accessory(&mut mock, &identity()),
            Err(AoaError::Control {
                step: Step::Start,
                error: ControlError::Stall
            })
        );
    }

    #[test]
    fn accessory_product_ids() {
        assert!(is_accessory_pid(0x2D00));
        assert!(is_accessory_pid(0x2D01));
        assert!(!is_accessory_pid(0x2D02), "audio only has no accessory interface");
        assert!(!is_accessory_pid(0x2D03));
        assert!(is_accessory_pid(0x2D04));
        assert!(is_accessory_pid(0x2D05));
        assert!(accessory_pid_has_adb(0x2D01));
        assert!(!accessory_pid_has_adb(0x2D00));
    }
}
