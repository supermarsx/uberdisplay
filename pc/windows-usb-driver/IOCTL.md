# UberDisplay USB filter driver — IOCTL ABI

This document defines the exact wire format of every IOCTL the
`uberdisplay_usbflt` control device accepts. It is written so a client (Rust,
C, C#, …) can be implemented **from this document alone**, without reading the
driver source. The authoritative C definitions live in
[`include/uberdisplay_usb_ioctl.h`](include/uberdisplay_usb_ioctl.h); every
struct in this file is `#pragma pack(1)` (no padding) and little-endian. All
sizes/offsets below were checked against the compiled header's static asserts.

## Opening the device

Two equivalent handles reach the same control device:

- Fixed symbolic link: `\\.\UberDisplayUsbFlt`
  (`CreateFileW(L"\\\\.\\UberDisplayUsbFlt", …)`).
- Device interface GUID `{7F3A1C40-2B6E-4E5A-9B2D-6C1E8A4D9F01}`
  (enumerate with `SetupDiGetClassDevs` / `CM_Get_Device_Interface_List`).

Open with `GENERIC_READ | GENERIC_WRITE`, `FILE_SHARE_READ | FILE_SHARE_WRITE`,
`OPEN_EXISTING`. All IOCTLs are `METHOD_BUFFERED`, so pass input and output
buffers directly to `DeviceIoControl`; the driver copies between them and the
system buffer.

### Access control (security boundary)

The control device ACL (SDDL `D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)`):

- **SYSTEM** and **BUILTIN\Administrators**: full access.
- **Interactive users** (the signed-in desktop session): read + write, so the
  UberDisplay companion app can call these IOCTLs without elevation.
- Everyone else (network, service, anonymous): no access.

Read-only IOCTLs require the handle to have read access; state-changing IOCTLs
(`AOA_SEND_STRING`, `AOA_START`, `AOA_LEAVE`, `SET_CONFIG`) require write
access. To require elevation for every call, rebuild with the Interactive-User
ACE removed (see README).

## IOCTL codes

| Name | Code | Access | Input | Output |
|------|------|--------|-------|--------|
| `IOCTL_UBERDISPLAY_GET_VERSION`      | `0x80006000` | read  | — | `UD_VERSION_STATUS` (28) |
| `IOCTL_UBERDISPLAY_ENUM_DEVICES`     | `0x80006004` | read  | — | `UD_ENUM_HEADER` (24) + N×`UD_DEVICE_ENTRY` (408) |
| `IOCTL_UBERDISPLAY_AOA_GET_PROTOCOL` | `0x80006008` | read  | `UD_DEVICE_REF` (8) | `UD_AOA_PROTOCOL` (16) |
| `IOCTL_UBERDISPLAY_AOA_SEND_STRING`  | `0x8000A00C` | write | `UD_AOA_SEND_STRING` (268) | — |
| `IOCTL_UBERDISPLAY_AOA_START`        | `0x8000A010` | write | `UD_DEVICE_REF` (8) | — |
| `IOCTL_UBERDISPLAY_AOA_LEAVE`        | `0x8000A014` | write | `UD_DEVICE_REF` (8) | `UD_LEAVE_RESULT` (16) |
| `IOCTL_UBERDISPLAY_GET_CONFIG`       | `0x80006018` | read  | — | `UD_CONFIG` (44) |
| `IOCTL_UBERDISPLAY_SET_CONFIG`       | `0x8000A01C` | write | `UD_CONFIG` (44) | — |

Codes are `CTL_CODE(0x8000, function, METHOD_BUFFERED, access)`:
device type `0x8000`, method `0` (buffered), access `1`=read / `2`=write.

Numbers in parentheses are the fixed `sizeof` in bytes.

## Common field encodings

- All integers little-endian.
- `uint16_t Serial[64]` / `uint16_t Location[128]`: UTF-16LE, NUL-terminated,
  zero-padded. If the device reported none, the first code unit is 0.
- `Cookie`: an opaque `uint64_t` the driver assigns to each attached filter
  instance. Monotonically increasing, never 0, never reused within a boot.
  Obtain cookies from `ENUM_DEVICES`; after a successful `AOA_START` the device
  re-enumerates and its old cookie becomes stale (`STATUS_NOT_FOUND`).

## Structures

### UD_VERSION_STATUS (28 bytes) — output of GET_VERSION

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0  | 2 | u16 | AbiMajor | == 1 |
| 2  | 2 | u16 | AbiMinor | == 0 |
| 4  | 2 | u16 | DriverMajor | |
| 6  | 2 | u16 | DriverMinor | |
| 8  | 2 | u16 | DriverPatch | |
| 10 | 2 | u16 | Reserved0 | 0 |
| 12 | 4 | u32 | Flags | bit0 Enabled, bit1 AutoSwitch |
| 16 | 4 | u32 | AttachedDeviceCount | live filter instances |
| 20 | 8 | u64 | KmdfVersion | (major<<32)\|minor, informational |

### UD_DEVICE_REF (8 bytes) — input of GET_PROTOCOL / START / LEAVE

| Off | Size | Type | Field |
|----:|-----:|------|-------|
| 0 | 8 | u64 | Cookie |

### UD_ENUM_HEADER (24 bytes) — first bytes of ENUM_DEVICES output

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0  | 4 | u32 | StructSize | == 24 |
| 4  | 4 | u32 | EntrySize | == 408 |
| 8  | 4 | u32 | Count | total devices known to the driver |
| 12 | 4 | u32 | Returned | entries actually copied into the buffer |
| 16 | 4 | u32 | TotalBytesRequired | 24 + Count*408 |
| 20 | 4 | u32 | Reserved0 | 0 |

The header is immediately followed by `Returned` × `UD_DEVICE_ENTRY`. Call with
a buffer of at least `24 + Count*408`; if too small the IOCTL returns
`STATUS_BUFFER_OVERFLOW` (`ERROR_MORE_DATA`), still fills the header (so you
learn `Count`/`TotalBytesRequired`) and copies as many whole entries as fit.
Recommended pattern: call once with a 24-byte buffer to read `Count`, then
re-call with `TotalBytesRequired` bytes.

### UD_DEVICE_ENTRY (408 bytes)

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0   | 8   | u64    | Cookie | use in UD_DEVICE_REF |
| 8   | 2   | u16    | VendorId | USB idVendor |
| 10  | 2   | u16    | ProductId | USB idProduct |
| 12  | 2   | u16    | Mode | see Mode values |
| 14  | 2   | u16    | PreferredMode | see Preferred values |
| 16  | 2   | u16    | UsbBusAddress | hub port address, 0 if unknown |
| 18  | 2   | u16    | ParentKind | 0 unknown, 1 usbccgp, 2 dg_ssudbus, 3 other |
| 20  | 2   | u16    | AoaProtocol | last probed AOA protocol (0 if never) |
| 22  | 2   | u16    | Flags | bit0 on allow-list, bit1 adb iface seen |
| 24  | 128 | u16[64]  | Serial | UTF-16LE, NUL-terminated |
| 152 | 256 | u16[128] | Location | UTF-16LE, NUL-terminated |

**Mode** values: 0 unknown · 1 normal · 2 normal+debugging ·
3 accessory · 4 accessory+debugging.

**PreferredMode** values: 0 unset · 1 "debug bridge" (leave in normal+adb) ·
2 "accessory" (switch to AOA).

### UD_AOA_PROTOCOL (16 bytes) — output of AOA_GET_PROTOCOL

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0  | 8 | u64 | Cookie | echoes the request |
| 8  | 2 | u16 | Protocol | AOA protocol version; 0 = not accessory-capable |
| 10 | 2 | u16 | Reserved0 | 0 |
| 12 | 4 | u32 | Reserved1 | 0 |

Issues AOA vendor request 51 (`bmRequestType=0xC0`, device→host, vendor,
recipient device, `wValue=0`, `wIndex=0`, 2-byte IN). A protocol ≥ 1 means the
device understands AOA and you may proceed to send strings and start.

### UD_AOA_SEND_STRING (268 bytes) — input of AOA_SEND_STRING

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0  | 8   | u64    | Cookie | target device |
| 8  | 2   | u16    | StringIndex | 0..5 (see below); other values → `STATUS_INVALID_PARAMETER` |
| 10 | 2   | u16    | ByteCount | valid bytes in Data, 0..256; > 256 → `STATUS_INVALID_BUFFER_SIZE` |
| 12 | 256 | u8[256]| Data | ASCII/UTF-8 identity string, NOT required to be NUL-terminated by caller |

`StringIndex`: 0 manufacturer · 1 model · 2 description · 3 version · 4 URI ·
5 serial. The driver copies `ByteCount` bytes, appends a terminating NUL, and
sends AOA vendor request 52 (`bmRequestType=0x40`, host→device, vendor,
recipient device, `wValue=0`, `wIndex=StringIndex`, data = string + NUL).
Typical sequence for UberDisplay: send at least manufacturer, model and version
so the Android app's accessory-attach filter matches.

### UD_LEAVE_RESULT (16 bytes) — output of AOA_LEAVE

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0  | 8 | u64 | Cookie | echoes the request |
| 8  | 4 | u32 | Method | 0 none, 1 cycle-port attempted |
| 12 | 4 | i32 | NtStatus | NTSTATUS of the device-level attempt (0 = success) |

The IOCTL itself returns success whenever it ran; inspect `NtStatus` for the
device-level outcome. See README for why leaving accessory mode cannot be
guaranteed (AOA has no "exit accessory" request; the only lever is forcing the
port to re-enumerate).

### UD_CONFIG (44 bytes) — GET_CONFIG output / SET_CONFIG input

| Off | Size | Type | Field | Notes |
|----:|-----:|------|-------|-------|
| 0  | 4  | u32     | StructSize | must be 44; else `STATUS_INVALID_PARAMETER` |
| 4  | 1  | u8      | Enabled | 0/1 master enable |
| 5  | 1  | u8      | AutoSwitchOnAttach | 0/1 |
| 6  | 1  | u8      | LogLevel | 0 off · 1 error · 2 warn · 3 info · 4 verbose |
| 7  | 1  | u8      | DefaultPreferredMode | 0 unset · 1 debug-bridge · 2 accessory |
| 8  | 2  | u16     | AllowListCount | 0..16 |
| 10 | 2  | u16     | Reserved0 | 0 |
| 12 | 32 | u16[16] | AllowListVids | USB idVendor allow-list (first AllowListCount valid) |

On `SET_CONFIG` the driver validates every field (ranges above) before writing;
out-of-range values reject the whole call with `STATUS_INVALID_PARAMETER`. The
config is persisted under
`HKLM\SYSTEM\CurrentControlSet\Services\uberdisplay_usbflt\Parameters`
(`Enabled`, `AutoSwitchOnAttach`, `LogLevel`, `DefaultPreferredMode` as
REG_DWORD; `AllowListVids` as REG_BINARY array of little-endian u16).

## Error codes a client should expect

| Win32 / NTSTATUS | Meaning |
|------------------|---------|
| `ERROR_MORE_DATA` / `STATUS_BUFFER_OVERFLOW` | ENUM output buffer too small; re-read with `TotalBytesRequired`. |
| `ERROR_NOT_FOUND` / `STATUS_NOT_FOUND` | Unknown/stale cookie. |
| `ERROR_INVALID_PARAMETER` / `STATUS_INVALID_PARAMETER` | Bad StringIndex, bad config, etc. |
| `STATUS_INVALID_BUFFER_SIZE` | Input/output buffer smaller than the fixed struct, or ByteCount > 256. |
| `ERROR_GEN_FAILURE` / device NTSTATUS | The USB control transfer failed or timed out (3 s). |
| `STATUS_DEVICE_NOT_CONNECTED` | The device is attached as a filter but no USB target could be created (e.g. not a USB stack). |

## Minimal client flow (switch a phone into accessory mode)

1. `GET_VERSION` — confirm ABI major == 1 and `Enabled`.
2. `ENUM_DEVICES` — find the target by VID/PID/serial; note its `Cookie` and
   `Mode`.
3. `AOA_GET_PROTOCOL` — confirm `Protocol >= 1`.
4. `AOA_SEND_STRING` ×N — manufacturer, model, description, version, URI, serial
   as needed.
5. `AOA_START` — device re-enumerates as `18D1:2D0x`; the old cookie is now
   stale. The accessory is then bound by the separate WinUSB INF
   (`winusb-inf/uberdisplay_accessory.inf`) and opened via interface GUID
   `{7F3A1C41-2B6E-4E5A-9B2D-6C1E8A4D9F02}`.
