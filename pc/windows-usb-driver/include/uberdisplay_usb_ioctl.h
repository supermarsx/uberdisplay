/*
 * uberdisplay_usb_ioctl.h
 *
 * Shared user/kernel ABI for the UberDisplay USB filter driver
 * (uberdisplay_usbflt). This header is the single source of truth for the
 * IOCTL codes and the byte layout of every request/response buffer. A Rust
 * (or C) client can be written from IOCTL.md, which documents these structs
 * field by field.
 *
 * SPDX-License-Identifier: see repository.
 *
 * Design rules enforced by this ABI:
 *   - Every structure is packed to 1 byte and uses fixed-width fields so that
 *     the layout is identical in 32-bit and 64-bit callers and on x64/ARM64.
 *   - All multi-byte integers are little-endian (the only architectures this
 *     driver targets, x64 and ARM64 Windows, are little-endian).
 *   - The driver NEVER exposes a generic control-transfer passthrough. Only
 *     AOA vendor requests 51/52/53 can be triggered, through dedicated IOCTLs
 *     whose inputs are fully validated.
 */

#ifndef UBERDISPLAY_USB_IOCTL_H
#define UBERDISPLAY_USB_IOCTL_H

#ifdef _KERNEL_MODE
#include <ntddk.h>
#else
#include <windows.h>
#include <winioctl.h>
#endif

#include <stdint.h>

#pragma pack(push, 1)

/* --------------------------------------------------------------------------
 * Device interface GUIDs (string form; see IOCTL.md / INF files)
 *   Control device interface (the filter's IOCTL endpoint):
 *       {7F3A1C40-2B6E-4E5A-9B2D-6C1E8A4D9F01}
 *   Accessory-mode WinUSB device interface (claimed by the INF-only package):
 *       {7F3A1C41-2B6E-4E5A-9B2D-6C1E8A4D9F02}
 * The GUID macros below are provided for convenience; a client may also hard
 * code the strings. Define UBERDISPLAY_DECLARE_GUIDS in exactly one .c file
 * (after including <initguid.h>) to emit the actual GUID storage.
 * ------------------------------------------------------------------------ */
#ifndef UBERDISPLAY_CONTROL_INTERFACE_GUID_STRING
#define UBERDISPLAY_CONTROL_INTERFACE_GUID_STRING \
    L"{7F3A1C40-2B6E-4E5A-9B2D-6C1E8A4D9F01}"
#endif
#ifndef UBERDISPLAY_ACCESSORY_INTERFACE_GUID_STRING
#define UBERDISPLAY_ACCESSORY_INTERFACE_GUID_STRING \
    L"{7F3A1C41-2B6E-4E5A-9B2D-6C1E8A4D9F02}"
#endif

/*
 * The control device is also reachable through a fixed symbolic link, which
 * is simpler for a client than enumerating the device interface. Both are
 * exposed; the device interface is preferred because it survives surprise
 * removal/arrival cleanly.
 */
#define UBERDISPLAY_CONTROL_DOSDEVICE_NAME  L"\\\\.\\UberDisplayUsbFlt"

/* --------------------------------------------------------------------------
 * IOCTL codes
 *
 * Device type 0x8000 (FILE_DEVICE_UNKNOWN+). Function codes start at 0x800
 * (the vendor-reserved range). All use METHOD_BUFFERED. Access rights are
 * chosen per call: queries are FILE_READ_ACCESS, state-changing calls
 * (AOA start/leave, set-config) require FILE_WRITE_ACCESS. The control
 * device's SDDL still gates who may open a handle at all.
 * ------------------------------------------------------------------------ */
#define UBERDISPLAY_IOCTL_TYPE  0x8000u

#define UBERDISPLAY_IOCTL(function, access) \
    CTL_CODE(UBERDISPLAY_IOCTL_TYPE, (function), METHOD_BUFFERED, (access))

/* Driver version + global status. Input: none. Output: UD_VERSION_STATUS. */
#define IOCTL_UBERDISPLAY_GET_VERSION \
    UBERDISPLAY_IOCTL(0x800, FILE_READ_ACCESS)

/* Enumerate attached Android-candidate devices.
 * Input: none (or UD_ENUM_REQUEST reserved for future paging).
 * Output: UD_ENUM_HEADER followed by Count * UD_DEVICE_ENTRY. */
#define IOCTL_UBERDISPLAY_ENUM_DEVICES \
    UBERDISPLAY_IOCTL(0x801, FILE_READ_ACCESS)

/* AOA request 51 (get protocol). Input: UD_DEVICE_REF.
 * Output: UD_AOA_PROTOCOL (the 16-bit protocol version the device reports). */
#define IOCTL_UBERDISPLAY_AOA_GET_PROTOCOL \
    UBERDISPLAY_IOCTL(0x802, FILE_READ_ACCESS)

/* AOA request 52 (send identity string). Input: UD_AOA_SEND_STRING.
 * Output: none. */
#define IOCTL_UBERDISPLAY_AOA_SEND_STRING \
    UBERDISPLAY_IOCTL(0x803, FILE_WRITE_ACCESS)

/* AOA request 53 (start accessory). Input: UD_DEVICE_REF. Output: none.
 * After success the device re-enumerates; the handle/cookie becomes stale. */
#define IOCTL_UBERDISPLAY_AOA_START \
    UBERDISPLAY_IOCTL(0x804, FILE_WRITE_ACCESS)

/* Attempt to leave accessory mode / return to normal. Input: UD_DEVICE_REF.
 * Output: UD_LEAVE_RESULT. See IOCTL.md for the honest limitations. */
#define IOCTL_UBERDISPLAY_AOA_LEAVE \
    UBERDISPLAY_IOCTL(0x805, FILE_WRITE_ACCESS)

/* Read persisted driver configuration. Input: none. Output: UD_CONFIG. */
#define IOCTL_UBERDISPLAY_GET_CONFIG \
    UBERDISPLAY_IOCTL(0x806, FILE_READ_ACCESS)

/* Write persisted driver configuration. Input: UD_CONFIG. Output: none. */
#define IOCTL_UBERDISPLAY_SET_CONFIG \
    UBERDISPLAY_IOCTL(0x807, FILE_WRITE_ACCESS)

/* --------------------------------------------------------------------------
 * Common constants
 * ------------------------------------------------------------------------ */

/* Current ABI revision. Bump MAJOR on any incompatible layout change. */
#define UD_ABI_VERSION_MAJOR  1u
#define UD_ABI_VERSION_MINOR  0u

/* AOA string indices (wIndex for request 52). These are the only indices the
 * driver will accept. */
#define UD_AOA_STRING_MANUFACTURER  0u
#define UD_AOA_STRING_MODEL         1u
#define UD_AOA_STRING_DESCRIPTION   2u
#define UD_AOA_STRING_VERSION       3u
#define UD_AOA_STRING_URI           4u
#define UD_AOA_STRING_SERIAL        5u
#define UD_AOA_STRING_MAX_INDEX     5u

/* Maximum identity string payload the driver will forward (bytes, including
 * the terminating NUL which the driver always appends and counts). AOA
 * strings are short; this bounds the control-transfer buffer. */
#define UD_AOA_STRING_MAX_BYTES     256u

/* Field sizes for device entries (fixed so the struct size is stable). */
#define UD_SERIAL_MAX_CHARS    64u   /* UTF-16 code units, NUL-terminated */
#define UD_LOCATION_MAX_CHARS  128u  /* UTF-16 location string, NUL-terminated */

/* Device mode (UD_DEVICE_ENTRY.Mode). */
#define UD_MODE_UNKNOWN              0u
#define UD_MODE_NORMAL               1u  /* e.g. MTP/PTP, no adb, not accessory */
#define UD_MODE_NORMAL_DEBUG         2u  /* normal + adb interface present */
#define UD_MODE_ACCESSORY            3u  /* AOA accessory (18D1:2D00/2D01) */
#define UD_MODE_ACCESSORY_DEBUG      4u  /* AOA accessory + adb (18D1:2D01) */

/* Preferred per-device target mode (UD_CONFIG / UD_DEVICE_ENTRY). */
#define UD_PREFER_UNSET             0u
#define UD_PREFER_DEBUG_BRIDGE      1u  /* leave in normal+adb, use adb bridge */
#define UD_PREFER_ACCESSORY         2u  /* switch into AOA accessory */

/* Logging levels (UD_CONFIG.LogLevel). */
#define UD_LOG_OFF      0u
#define UD_LOG_ERROR    1u
#define UD_LOG_WARN     2u
#define UD_LOG_INFO     3u
#define UD_LOG_VERBOSE  4u

/* Allow-list capacity (VIDs). 18D1 (Google) is always implicitly a candidate
 * for *detection*, but switching still honours the allow-list. */
#define UD_ALLOWLIST_MAX_VIDS  16u

/* UD_LEAVE_RESULT.Method values. */
#define UD_LEAVE_METHOD_NONE         0u  /* nothing attempted */
#define UD_LEAVE_METHOD_CYCLE_PORT   1u  /* IOCTL_INTERNAL_USB_CYCLE_PORT issued */

/* --------------------------------------------------------------------------
 * Structures
 * ------------------------------------------------------------------------ */

/* IOCTL_UBERDISPLAY_GET_VERSION output. */
typedef struct _UD_VERSION_STATUS {
    uint16_t AbiMajor;          /* == UD_ABI_VERSION_MAJOR */
    uint16_t AbiMinor;          /* == UD_ABI_VERSION_MINOR */
    uint16_t DriverMajor;       /* driver build version */
    uint16_t DriverMinor;
    uint16_t DriverPatch;
    uint16_t Reserved0;
    uint32_t Flags;             /* bit0: Enabled, bit1: AutoSwitch (see UD_CONFIG) */
    uint32_t AttachedDeviceCount; /* filter instances currently alive */
    uint64_t KmdfVersion;       /* (major<<32)|minor, informational */
} UD_VERSION_STATUS;

/* A stable reference to one attached filter instance. The Cookie is assigned
 * by the driver and returned by ENUM_DEVICES; it is monotonically increasing
 * and never reused within a boot. Zero is invalid. */
typedef struct _UD_DEVICE_REF {
    uint64_t Cookie;
} UD_DEVICE_REF;

/* One entry in the ENUM_DEVICES output. */
typedef struct _UD_DEVICE_ENTRY {
    uint64_t Cookie;            /* use in UD_DEVICE_REF */
    uint16_t VendorId;          /* USB idVendor */
    uint16_t ProductId;         /* USB idProduct */
    uint16_t Mode;              /* UD_MODE_* */
    uint16_t PreferredMode;     /* UD_PREFER_* resolved for this device */
    uint16_t UsbBusAddress;     /* DevicePropertyAddress, if known, else 0 */
    uint16_t ParentKind;        /* 0 unknown, 1 usbccgp, 2 dg_ssudbus, 3 other */
    uint16_t AoaProtocol;       /* last known AOA protocol (0 if never probed) */
    uint16_t Flags;             /* bit0: on allow-list; bit1: adb iface seen */
    /* UTF-16LE, NUL-terminated; zero-filled if the device reported none. */
    uint16_t Serial[UD_SERIAL_MAX_CHARS];
    uint16_t Location[UD_LOCATION_MAX_CHARS];
} UD_DEVICE_ENTRY;

/* ENUM_DEVICES output header, immediately followed by Count entries. The
 * client issues the IOCTL with a large output buffer; if it is too small the
 * driver returns STATUS_BUFFER_OVERFLOW with Count set to the number of
 * devices and TotalBytesRequired set, and copies as many whole entries as
 * fit. */
typedef struct _UD_ENUM_HEADER {
    uint32_t StructSize;        /* sizeof(UD_ENUM_HEADER) */
    uint32_t EntrySize;         /* sizeof(UD_DEVICE_ENTRY) */
    uint32_t Count;             /* number of devices known to the driver */
    uint32_t Returned;          /* number of entries actually copied */
    uint32_t TotalBytesRequired;/* header + Count*EntrySize */
    uint32_t Reserved0;
} UD_ENUM_HEADER;

/* IOCTL_UBERDISPLAY_AOA_GET_PROTOCOL output. */
typedef struct _UD_AOA_PROTOCOL {
    uint64_t Cookie;            /* echoes the request */
    uint16_t Protocol;          /* 0 = not an accessory-capable device */
    uint16_t Reserved0;
    uint32_t Reserved1;
} UD_AOA_PROTOCOL;

/* IOCTL_UBERDISPLAY_AOA_SEND_STRING input. */
typedef struct _UD_AOA_SEND_STRING {
    uint64_t Cookie;
    uint16_t StringIndex;       /* UD_AOA_STRING_* (0..5) */
    uint16_t ByteCount;         /* number of valid bytes in Data (incl. final
                                 * NUL is NOT required from the caller; the
                                 * driver appends one and forwards NUL-term). */
    uint8_t  Data[UD_AOA_STRING_MAX_BYTES]; /* ASCII/UTF-8 identity string */
} UD_AOA_SEND_STRING;

/* IOCTL_UBERDISPLAY_AOA_LEAVE output. */
typedef struct _UD_LEAVE_RESULT {
    uint64_t Cookie;
    uint32_t Method;            /* UD_LEAVE_METHOD_* actually used */
    int32_t  NtStatus;          /* NTSTATUS of the attempt (0 == success) */
} UD_LEAVE_RESULT;

/* IOCTL_UBERDISPLAY_GET_CONFIG / SET_CONFIG. This is the exact on-the-wire and
 * (field for field) the persisted registry shape. */
typedef struct _UD_CONFIG {
    uint32_t StructSize;        /* sizeof(UD_CONFIG); validated by the driver */
    uint8_t  Enabled;           /* 0/1: master enable */
    uint8_t  AutoSwitchOnAttach;/* 0/1: switch to accessory automatically */
    uint8_t  LogLevel;          /* UD_LOG_* */
    uint8_t  DefaultPreferredMode; /* UD_PREFER_* applied when no per-device */
    uint16_t AllowListCount;    /* number of valid entries in AllowListVids */
    uint16_t Reserved0;
    uint16_t AllowListVids[UD_ALLOWLIST_MAX_VIDS]; /* USB idVendor values */
} UD_CONFIG;

#pragma pack(pop)

/* Compile-time layout guards. If any of these fail, the ABI changed and
 * IOCTL.md plus the Rust client must be regenerated. */
#ifndef UD_STATIC_ASSERT
#define UD_STATIC_ASSERT(cond, tag) typedef char UD_SA_##tag[(cond) ? 1 : -1]
#endif
UD_STATIC_ASSERT(sizeof(UD_VERSION_STATUS) == 28, VersionStatus);
UD_STATIC_ASSERT(sizeof(UD_DEVICE_REF) == 8, DeviceRef);
UD_STATIC_ASSERT(sizeof(UD_ENUM_HEADER) == 24, EnumHeader);
UD_STATIC_ASSERT(sizeof(UD_AOA_PROTOCOL) == 16, AoaProtocol);
UD_STATIC_ASSERT(sizeof(UD_LEAVE_RESULT) == 16, LeaveResult);
UD_STATIC_ASSERT(sizeof(UD_DEVICE_ENTRY) ==
    (8 + 2*8 + 2*UD_SERIAL_MAX_CHARS + 2*UD_LOCATION_MAX_CHARS), DeviceEntry);
UD_STATIC_ASSERT(sizeof(UD_AOA_SEND_STRING) == (8 + 4 + UD_AOA_STRING_MAX_BYTES),
    AoaSendString);
UD_STATIC_ASSERT(sizeof(UD_CONFIG) == (12 + 2*UD_ALLOWLIST_MAX_VIDS), Config);

#endif /* UBERDISPLAY_USB_IOCTL_H */
