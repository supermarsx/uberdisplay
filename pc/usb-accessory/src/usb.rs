//! The system USB stack behind the crate's traits, through `nusb`:
//! enumeration, hotplug wake-ups and the bulk pipes of the accessory
//! interface.
//!
//! On Windows `nusb` reaches a device through WinUSB, so the accessory
//! interface needs a WinUSB driver bound to it (see `driver_check`). On
//! macOS and Linux no driver is involved.

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use futures_core::Stream;
use nusb::descriptors::TransferType;
use nusb::transfer::{Buffer, Bulk, Direction, In, Out, TransferError};
use nusb::MaybeFuture;

use crate::discover::{
    AndroidDevice, Enumerate, EnumerateError, PortLocation, UsbDevice, UsbInterface, UsbSpeed,
    Watcher,
};
use crate::link::{AccessoryLink, BulkIn, BulkOut, CancelFlag, CANCEL_POLL, MAX_TRANSFER};

/// The USB devices of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemUsb;

fn platform_id(d: &nusb::DeviceInfo) -> String {
    #[cfg(target_os = "windows")]
    {
        d.instance_id().to_string_lossy().into_owned()
    }
    #[cfg(target_os = "linux")]
    {
        d.sysfs_path().display().to_string()
    }
    #[cfg(target_os = "macos")]
    {
        format!("{:#x}", d.registry_entry_id())
    }
}

fn convert(d: &nusb::DeviceInfo) -> UsbDevice {
    #[cfg(target_os = "windows")]
    let driver = d.driver().map(str::to_string);
    #[cfg(not(target_os = "windows"))]
    let driver = None;
    UsbDevice {
        vendor_id: d.vendor_id(),
        product_id: d.product_id(),
        serial: d.serial_number().map(str::to_string),
        manufacturer: d.manufacturer_string().map(str::to_string),
        product: d.product_string().map(str::to_string),
        port: PortLocation::new(d.bus_id(), d.port_chain()),
        address: d.device_address(),
        speed: d.speed().and_then(|s| match s {
            nusb::Speed::Low => Some(UsbSpeed::Low),
            nusb::Speed::Full => Some(UsbSpeed::Full),
            nusb::Speed::High => Some(UsbSpeed::High),
            nusb::Speed::Super => Some(UsbSpeed::Super),
            nusb::Speed::SuperPlus => Some(UsbSpeed::SuperPlus),
            _ => None,
        }),
        device_class: d.class(),
        interfaces: d
            .interfaces()
            .map(|i| UsbInterface {
                number: i.interface_number(),
                class: i.class(),
                subclass: i.subclass(),
                protocol: i.protocol(),
                name: i.interface_string().map(str::to_string),
            })
            .collect(),
        platform_id: platform_id(d),
        driver,
    }
}

impl Enumerate for SystemUsb {
    fn enumerate(&self) -> Result<Vec<UsbDevice>, EnumerateError> {
        let devices = nusb::list_devices()
            .wait()
            .map_err(|e| EnumerateError(e.to_string()))?;
        Ok(devices.map(|d| convert(&d)).collect())
    }
}

struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

impl SystemUsb {
    /// Watches for Android devices arriving, leaving and changing mode.
    ///
    /// The system's hotplug notification wakes the watcher; the bus is also
    /// re-read every `fallback_poll`, so a platform without notifications
    /// still reports changes, only later.
    pub fn watch(&self, fallback_poll: Duration) -> Result<Watcher, EnumerateError> {
        let mut hotplug = nusb::watch_devices().ok();
        let wait = move |limit: Duration| {
            let Some(stream) = hotplug.as_mut() else {
                std::thread::sleep(limit);
                return;
            };
            let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
            let mut cx = Context::from_waker(&waker);
            let deadline = Instant::now() + limit;
            loop {
                if Pin::new(&mut *stream).poll_next(&mut cx).is_ready() {
                    // Let the rest of a burst of events arrive.
                    std::thread::sleep(Duration::from_millis(50));
                    while let Poll::Ready(Some(_)) = Pin::new(&mut *stream).poll_next(&mut cx) {}
                    return;
                }
                let now = Instant::now();
                if now >= deadline {
                    return;
                }
                std::thread::park_timeout(deadline - now);
            }
        };
        Watcher::start(SystemUsb, wait, fallback_poll)
    }

    fn find(&self, device: &UsbDevice) -> Result<nusb::DeviceInfo, OpenError> {
        nusb::list_devices()
            .wait()
            .map_err(|e| OpenError::Usb(e.to_string()))?
            .find(|d| {
                d.vendor_id() == device.vendor_id
                    && d.product_id() == device.product_id
                    && platform_id(d) == device.platform_id
            })
            .ok_or(OpenError::Gone)
    }
}

/// Failure to open a device or its accessory interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// The device is not in accessory mode.
    NotAccessory,
    /// The device is no longer attached.
    Gone,
    /// Another program holds the device or interface.
    Busy(String),
    /// The operating system refused access. On Linux: the udev rule is not
    /// installed.
    PermissionDenied(String),
    /// No usable driver: on Windows, no WinUSB driver is bound to the
    /// accessory interface.
    NoDriver(String),
    /// The accessory interface with its two bulk endpoints was not found.
    NoAccessoryInterface,
    Usb(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NotAccessory => write!(f, "the device is not in accessory mode"),
            OpenError::Gone => write!(f, "the device is no longer attached"),
            OpenError::Busy(e) => write!(f, "the device is in use by another program: {e}"),
            OpenError::PermissionDenied(e) => write!(f, "access to the device was denied: {e}"),
            OpenError::NoDriver(e) => {
                write!(f, "no usable driver is bound to the accessory interface: {e}")
            }
            OpenError::NoAccessoryInterface => {
                write!(f, "the device has no accessory interface with bulk endpoints")
            }
            OpenError::Usb(e) => write!(f, "USB error: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

fn map_open(e: nusb::Error) -> OpenError {
    use nusb::ErrorKind as K;
    match e.kind() {
        K::Disconnected => OpenError::Gone,
        K::Busy => OpenError::Busy(e.to_string()),
        K::PermissionDenied => OpenError::PermissionDenied(e.to_string()),
        K::Unsupported | K::NotFound => OpenError::NoDriver(e.to_string()),
        _ => OpenError::Usb(e.to_string()),
    }
}

/// Bulk OUT endpoint of the accessory interface.
pub struct UsbBulkOut {
    endpoint: nusb::Endpoint<Bulk, Out>,
}

/// Bulk IN endpoint of the accessory interface.
pub struct UsbBulkIn {
    endpoint: nusb::Endpoint<Bulk, In>,
    spare: Option<Buffer>,
}

/// Waits for the one pending transfer after `cancel_all`.
fn reap<T: nusb::transfer::BulkOrInterrupt, D: nusb::transfer::EndpointDirection>(
    endpoint: &mut nusb::Endpoint<T, D>,
) -> nusb::transfer::Completion {
    endpoint.cancel_all();
    loop {
        if let Some(done) = endpoint.wait_next_complete(Duration::from_secs(1)) {
            return done;
        }
    }
}

fn aborted() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "the accessory link is closed")
}

impl BulkOut for UsbBulkOut {
    fn max_packet_size(&self) -> usize {
        self.endpoint.max_packet_size()
    }

    fn write_transfer(
        &mut self,
        data: &[u8],
        timeout: Duration,
        cancel: &CancelFlag,
    ) -> io::Result<()> {
        debug_assert!(data.len() <= MAX_TRANSFER);
        let deadline = Instant::now() + timeout;
        self.endpoint.submit(Buffer::from(data.to_vec()));
        loop {
            let now = Instant::now();
            let slice = deadline.saturating_duration_since(now).min(CANCEL_POLL);
            if let Some(done) = self.endpoint.wait_next_complete(slice) {
                return done.status.map_err(io::Error::from);
            }
            let cancelled = cancel.is_cancelled();
            if cancelled || Instant::now() >= deadline {
                let done = reap(&mut self.endpoint);
                return match done.status {
                    // It went out while we were giving up on it.
                    Ok(()) => Ok(()),
                    Err(TransferError::Cancelled) if cancelled => Err(aborted()),
                    Err(TransferError::Cancelled) => Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "the tablet did not accept data in time",
                    )),
                    Err(e) => Err(e.into()),
                };
            }
        }
    }
}

impl UsbBulkIn {
    fn deliver(&mut self, done: nusb::transfer::Completion, buf: &mut [u8]) -> usize {
        let n = done.actual_len.min(buf.len());
        buf[..n].copy_from_slice(&done.buffer[..n]);
        self.spare = Some(done.buffer);
        n
    }
}

impl BulkIn for UsbBulkIn {
    fn read_transfer(
        &mut self,
        buf: &mut [u8],
        timeout: Option<Duration>,
        cancel: &CancelFlag,
    ) -> io::Result<usize> {
        // One request stays pending across timeouts so that nothing is lost.
        if self.endpoint.pending() == 0 {
            let mut request = self.spare.take().unwrap_or_else(|| Buffer::new(MAX_TRANSFER));
            request.clear();
            request.set_requested_len(MAX_TRANSFER);
            self.endpoint.submit(request);
        }
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            let slice = match deadline {
                Some(d) => d.saturating_duration_since(Instant::now()).min(CANCEL_POLL),
                None => CANCEL_POLL,
            };
            if let Some(done) = self.endpoint.wait_next_complete(slice) {
                return match done.status {
                    Ok(()) => Ok(self.deliver(done, buf)),
                    Err(e) => Err(e.into()),
                };
            }
            if cancel.is_cancelled() {
                let done = reap(&mut self.endpoint);
                // Data that arrived before the cancel took effect is still data.
                return match done.status {
                    Ok(()) => Ok(self.deliver(done, buf)),
                    Err(TransferError::Cancelled) if done.actual_len > 0 => {
                        Ok(self.deliver(done, buf))
                    }
                    Err(TransferError::Cancelled) => Err(aborted()),
                    Err(e) => Err(e.into()),
                };
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "no data from the tablet"));
            }
        }
    }
}

/// The accessory link over the system USB stack.
pub type UsbLink = AccessoryLink<UsbBulkIn, UsbBulkOut>;

/// Opens the bulk pipes of a device that is in accessory mode.
///
/// This claims the accessory interface; it sends nothing to the tablet.
/// Android allows one open accessory link at a time, and so does this side.
pub fn open_link(device: &AndroidDevice) -> Result<UsbLink, OpenError> {
    if !device.mode.is_accessory() {
        return Err(OpenError::NotAccessory);
    }
    let info = SystemUsb.find(&device.device)?;
    let handle = info.open().wait().map_err(map_open)?;

    // A vendor-class device may come up unconfigured where no kernel driver
    // took it (macOS). AOA says to select configuration 1.
    #[cfg(not(target_os = "windows"))]
    if handle.active_configuration().is_err() {
        handle.set_configuration(1).wait().map_err(map_open)?;
    }

    let config = handle
        .active_configuration()
        .map_err(|e| OpenError::Usb(e.to_string()))?;
    let mut found = None;
    for alt in config.interface_alt_settings() {
        if alt.alternate_setting() != 0 || alt.class() != 0xFF || alt.subclass() != 0xFF {
            continue;
        }
        let bulk = |dir: Direction| {
            alt.endpoints()
                .find(|e| e.transfer_type() == TransferType::Bulk && e.direction() == dir)
                .map(|e| e.address())
        };
        if let (Some(ep_in), Some(ep_out)) = (bulk(Direction::In), bulk(Direction::Out)) {
            found = Some((alt.interface_number(), ep_in, ep_out));
            break;
        }
    }
    let (number, ep_in, ep_out) = found.ok_or(OpenError::NoAccessoryInterface)?;
    let interface = handle.claim_interface(number).wait().map_err(map_open)?;
    let input = interface.endpoint::<Bulk, In>(ep_in).map_err(map_open)?;
    let output = interface.endpoint::<Bulk, Out>(ep_out).map_err(map_open)?;
    Ok(AccessoryLink::new(
        UsbBulkIn {
            endpoint: input,
            spare: None,
        },
        UsbBulkOut { endpoint: output },
    ))
}

/// Endpoint-0 vendor requests straight to a device, without claiming an
/// interface. Linux and macOS only: Windows offers no such path.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct DirectControl {
    device: nusb::Device,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl DirectControl {
    pub fn open(device: &UsbDevice) -> Result<Self, OpenError> {
        let info = SystemUsb.find(device)?;
        Ok(DirectControl {
            device: info.open().wait().map_err(map_open)?,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn map_control(e: TransferError) -> crate::aoa::ControlError {
    use crate::aoa::ControlError as C;
    match e {
        TransferError::Stall => C::Stall,
        TransferError::Cancelled => C::Timeout,
        TransferError::Disconnected => C::Disconnected,
        other => C::Other(other.to_string()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl crate::aoa::ControlPipe for DirectControl {
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, crate::aoa::ControlError> {
        use nusb::transfer::{ControlIn, ControlType, Recipient};
        let data = self
            .device
            .control_in(
                ControlIn {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Device,
                    request,
                    value,
                    index,
                    length: buf.len() as u16,
                },
                timeout,
            )
            .wait()
            .map_err(map_control)?;
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(n)
    }

    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), crate::aoa::ControlError> {
        use nusb::transfer::{ControlOut, ControlType, Recipient};
        self.device
            .control_out(
                ControlOut {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Device,
                    request,
                    value,
                    index,
                    data,
                },
                timeout,
            )
            .wait()
            .map_err(map_control)
    }
}
