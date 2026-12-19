/*
 * uberdisplay_vdd_ioctl.h
 *
 * Public control contract of the UberDisplay virtual display driver
 * (UMDF 2 / IddCx indirect display driver, hardware id ROOT\UBERDISPLAYVDD).
 *
 * A client opens the device interface GUID_DEVINTERFACE_UBERDISPLAY_VDD with
 * CreateFile and sends the IOCTLs below with DeviceIoControl. Every structure
 * is little-endian, has no implicit padding (all members are 32-bit aligned)
 * and starts with a Size member that must equal sizeof() of the structure.
 * Strings are UTF-8, NUL terminated and NUL padded to the end of the field.
 *
 * This header is plain C and has no dependency on the WDK, so the host, the
 * unit tests and the driver all compile the same definitions.
 */
#ifndef UBERDISPLAY_VDD_IOCTL_H
#define UBERDISPLAY_VDD_IOCTL_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Version of this contract. Raised when a structure or IOCTL changes. */
#define UBD_VDD_PROTOCOL_VERSION 1u

/* Driver version 0.26.1, encoded major<<24 | minor<<16 | patch. */
#define UBD_VDD_DRIVER_VERSION_MAJOR 0u
#define UBD_VDD_DRIVER_VERSION_MINOR 26u
#define UBD_VDD_DRIVER_VERSION_PATCH 1u
#define UBD_VDD_DRIVER_VERSION \
    ((UBD_VDD_DRIVER_VERSION_MAJOR << 24) | (UBD_VDD_DRIVER_VERSION_MINOR << 16) | UBD_VDD_DRIVER_VERSION_PATCH)

/* {6B2F8E61-4C3D-4F7A-9E15-0D2A7C5B8F31} */
#define UBD_VDD_INTERFACE_GUID_STRING "{6B2F8E61-4C3D-4F7A-9E15-0D2A7C5B8F31}"
#ifdef DEFINE_GUID
DEFINE_GUID(GUID_DEVINTERFACE_UBERDISPLAY_VDD,
            0x6b2f8e61, 0x4c3d, 0x4f7a, 0x9e, 0x15, 0x0d, 0x2a, 0x7c, 0x5b, 0x8f, 0x31);
#endif

/* ---- limits ----------------------------------------------------------- */
#define UBD_VDD_MAX_DEVICE_ID      64u   /* bytes including the NUL */
#define UBD_VDD_MAX_NAME           32u   /* bytes including the NUL */
#define UBD_VDD_MAX_MODES          64u   /* modes a client may pass per monitor */
#define UBD_VDD_MAX_TARGET_MODES   128u  /* modes the driver reports to Windows per monitor */
#define UBD_VDD_HARD_MAX_MONITORS  32u   /* connector slots of the adapter */
#define UBD_VDD_DEFAULT_MAX_MONITORS 16u /* default runtime limit, configurable 1..32 */

#define UBD_VDD_MIN_LONG_SIDE      640u
#define UBD_VDD_MIN_SHORT_SIDE     480u
#define UBD_VDD_MAX_DIMENSION      16384u          /* either side */
#define UBD_VDD_MAX_PIXELS         (15360u * 8640u) /* width * height */
#define UBD_VDD_MIN_REFRESH_MHZ    24000u          /* 24 Hz, in millihertz */
#define UBD_VDD_MAX_REFRESH_MHZ    500000u         /* 500 Hz */

/* ---- capability bits (UBD_VDD_VERSION_INFO.Capabilities) --------------- */
#define UBD_VDD_CAP_MULTI_MONITOR   0x00000001u
#define UBD_VDD_CAP_RUNTIME_MODES   0x00000002u  /* IOCTL_UBD_VDD_UPDATE_MODES */
#define UBD_VDD_CAP_PERSISTENCE     0x00000004u
#define UBD_VDD_CAP_HARDWARE_CURSOR 0x00000008u
#define UBD_VDD_CAP_FRAME_EXPORT    0x00000010u  /* shared-surface export compiled in */
#define UBD_VDD_CAP_HDR_AVAILABLE   0x00000020u  /* IddCx on this system has the HDR DDIs (1.10+) */
#define UBD_VDD_CAP_HDR_ACTIVE      0x00000040u  /* adapter was started with FP16/HDR enabled */

/* ---- configuration flags (UBD_VDD_CONFIG.Flags) ------------------------ */
#define UBD_VDD_CONFIG_PERSIST         0x00000001u /* monitors return after reboot */
#define UBD_VDD_CONFIG_HDR             0x00000002u /* start the adapter HDR capable (next device start) */
#define UBD_VDD_CONFIG_HARDWARE_CURSOR 0x00000004u /* cursor is not drawn into frames (next swap chain) */
#define UBD_VDD_CONFIG_FRAME_EXPORT    0x00000008u /* shared-surface export (next swap chain) */
#define UBD_VDD_CONFIG_VALID_FLAGS     0x0000000Fu
#define UBD_VDD_CONFIG_DEFAULT_FLAGS   (UBD_VDD_CONFIG_PERSIST | UBD_VDD_CONFIG_HARDWARE_CURSOR)

/* ---- per-monitor flags (UBD_VDD_ADD_MONITOR.Flags) --------------------- */
#define UBD_VDD_MONITOR_HDR            0x00000001u /* advertise HDR10 (needs UBD_VDD_CAP_HDR_ACTIVE) */
#define UBD_VDD_MONITOR_STANDARD_MODES 0x00000002u /* add common smaller modes to the list */
#define UBD_VDD_MONITOR_VALID_FLAGS    0x00000003u

/* ---- monitor state bits (UBD_VDD_MONITOR_INFO.State) ------------------- */
#define UBD_VDD_STATE_ARRIVED     0x00000001u /* reported to Windows as plugged in */
#define UBD_VDD_STATE_SWAPCHAIN   0x00000002u /* Windows is presenting to it (path active) */
#define UBD_VDD_STATE_HDR         0x00000004u /* arrived with an HDR description */
#define UBD_VDD_STATE_PENDING     0x00000008u /* stored, waiting for the adapter to start */

/* ---- structures -------------------------------------------------------- */

typedef struct UBD_VDD_MODE {
    uint32_t Width;
    uint32_t Height;
    uint32_t RefreshMilliHz; /* 60000 = 60 Hz, 59940 = 59.94 Hz */
} UBD_VDD_MODE;

typedef struct UBD_VDD_VERSION_INFO {
    uint32_t Size;
    uint32_t ProtocolVersion;   /* UBD_VDD_PROTOCOL_VERSION */
    uint32_t DriverVersion;     /* UBD_VDD_DRIVER_VERSION */
    uint32_t IddCxVersion;      /* IddCxGetVersion, e.g. 0x1A80; 0 if unknown */
    uint32_t Capabilities;      /* UBD_VDD_CAP_* */
    uint32_t ConfigFlags;       /* configured UBD_VDD_CONFIG_* */
    uint32_t MaxMonitors;       /* current runtime limit */
    uint32_t HardMaxMonitors;   /* UBD_VDD_HARD_MAX_MONITORS */
    uint32_t MaxModesPerMonitor;/* UBD_VDD_MAX_MODES */
    uint32_t MonitorCount;      /* monitors currently configured */
    uint32_t MinLongSide;
    uint32_t MinShortSide;
    uint32_t MaxDimension;
    uint32_t MaxPixels;
    uint32_t MinRefreshMilliHz;
    uint32_t MaxRefreshMilliHz;
    uint32_t AdapterReady;      /* 1 once IddCx finished starting the adapter */
    uint32_t Reserved[3];
} UBD_VDD_VERSION_INFO;

typedef struct UBD_VDD_ADD_MONITOR {
    uint32_t Size;
    uint32_t Flags;                           /* UBD_VDD_MONITOR_* */
    char     DeviceId[UBD_VDD_MAX_DEVICE_ID]; /* host's id of the tablet; key of the monitor */
    char     Name[UBD_VDD_MAX_NAME];          /* shown by Windows; empty = "UberDisplay" */
    uint32_t MaxLuminanceNits;                /* HDR only; 0 = 1000 */
    uint32_t MinLuminanceMilliNits;           /* HDR only; 0 = 50 (0.05 nit) */
    uint32_t Reserved;
    uint32_t ModeCount;                       /* 1..UBD_VDD_MAX_MODES; Modes[0] is preferred */
    UBD_VDD_MODE Modes[UBD_VDD_MAX_MODES];
} UBD_VDD_ADD_MONITOR;

typedef struct UBD_VDD_UPDATE_MODES {
    uint32_t Size;
    uint32_t Reserved;
    char     DeviceId[UBD_VDD_MAX_DEVICE_ID];
    uint32_t Reserved2;
    uint32_t ModeCount;
    UBD_VDD_MODE Modes[UBD_VDD_MAX_MODES];
} UBD_VDD_UPDATE_MODES;

typedef struct UBD_VDD_REMOVE_MONITOR {
    uint32_t Size;
    uint32_t Reserved;
    char     DeviceId[UBD_VDD_MAX_DEVICE_ID];
} UBD_VDD_REMOVE_MONITOR;

typedef struct UBD_VDD_MONITOR_INFO {
    uint32_t Size;
    uint32_t Flags;                 /* UBD_VDD_MONITOR_* as configured */
    uint32_t State;                 /* UBD_VDD_STATE_* */
    uint32_t ConnectorIndex;        /* stable slot 0..31 */
    char     DeviceId[UBD_VDD_MAX_DEVICE_ID];
    char     Name[UBD_VDD_MAX_NAME];
    uint8_t  ContainerId[16];       /* GUID bytes as stored in memory */
    uint32_t EdidSerial;
    uint32_t OsTargetId;            /* VidPN target id (valid when ARRIVED) */
    uint32_t OsAdapterLuidLow;      /* LUID of the display adapter the monitor is on */
    int32_t  OsAdapterLuidHigh;
    uint32_t RenderAdapterLuidLow;  /* GPU that renders the desktop (valid when SWAPCHAIN) */
    int32_t  RenderAdapterLuidHigh;
    uint32_t CurrentWidth;          /* committed mode, 0 when the path is inactive */
    uint32_t CurrentHeight;
    uint32_t CurrentRefreshMilliHz;
    uint32_t FramesProcessedLow;    /* frames acquired since the swap chain was assigned */
    uint32_t FramesProcessedHigh;
    uint32_t ModeCount;             /* modes as configured by the client */
    UBD_VDD_MODE Modes[UBD_VDD_MAX_MODES];
} UBD_VDD_MONITOR_INFO;

/* Output of IOCTL_UBD_VDD_LIST_MONITORS: this header, then Count infos. */
typedef struct UBD_VDD_MONITOR_LIST_HEADER {
    uint32_t Size;        /* sizeof(UBD_VDD_MONITOR_LIST_HEADER) */
    uint32_t Count;       /* infos that follow in this buffer */
    uint32_t TotalCount;  /* monitors configured (may exceed Count if the buffer was short) */
    uint32_t InfoSize;    /* sizeof(UBD_VDD_MONITOR_INFO) */
} UBD_VDD_MONITOR_LIST_HEADER;

typedef struct UBD_VDD_CONFIG {
    uint32_t Size;
    uint32_t Flags;          /* UBD_VDD_CONFIG_* */
    uint32_t MaxMonitors;    /* 1..UBD_VDD_HARD_MAX_MONITORS */
    uint32_t EffectiveFlags; /* out: flags the running adapter actually uses */
} UBD_VDD_CONFIG;

/* ---- optional shared-surface frame export ------------------------------ */
/* Object names; %u is the monitor's ConnectorIndex. See README "Frame export". */
#define UBD_VDD_FRAME_TEXTURE_NAME_FMT L"Global\\UberDisplayVdd.Frame.%u"
#define UBD_VDD_FRAME_EVENT_NAME_FMT   L"Global\\UberDisplayVdd.FrameEvent.%u"
#define UBD_VDD_FRAME_INFO_NAME_FMT    L"Global\\UberDisplayVdd.FrameInfo.%u"
#define UBD_VDD_FRAME_INFO_VERSION     1u

typedef struct UBD_VDD_FRAME_INFO {
    uint32_t Size;
    uint32_t Version;          /* UBD_VDD_FRAME_INFO_VERSION */
    uint32_t Generation;       /* raised whenever the shared texture is recreated */
    uint32_t Width;
    uint32_t Height;
    uint32_t DxgiFormat;       /* DXGI_FORMAT of the shared texture */
    uint32_t AdapterLuidLow;   /* open the texture on a device of this adapter */
    int32_t  AdapterLuidHigh;
    uint32_t FrameNumberLow;   /* raised after every copied frame */
    uint32_t FrameNumberHigh;
    uint32_t QpcLow;           /* QueryPerformanceCounter at copy time */
    uint32_t QpcHigh;
    uint32_t ColorSpace;       /* DXGI_COLOR_SPACE_TYPE, 0 for SDR */
    uint32_t Reserved[3];
} UBD_VDD_FRAME_INFO;

/* ---- IOCTL codes ------------------------------------------------------- */
/* CTL_CODE(DeviceType, Function, METHOD_BUFFERED, Access) spelled out so the
 * header needs no Windows include. Device type 0x8A26 is vendor defined. */
#define UBD_VDD_DEVICE_TYPE 0x8A26u
#define UBD_VDD_ACCESS_READ  0x0001u /* FILE_READ_DATA  */
#define UBD_VDD_ACCESS_WRITE 0x0002u /* FILE_WRITE_DATA */
#define UBD_VDD_CTL_CODE(function, access) \
    ((UBD_VDD_DEVICE_TYPE << 16) | ((uint32_t)(access) << 14) | ((uint32_t)(function) << 2) | 0u /* METHOD_BUFFERED */)

/* out: UBD_VDD_VERSION_INFO */
#define IOCTL_UBD_VDD_GET_VERSION    UBD_VDD_CTL_CODE(0x800, UBD_VDD_ACCESS_READ)
/* out: UBD_VDD_MONITOR_LIST_HEADER + n * UBD_VDD_MONITOR_INFO */
#define IOCTL_UBD_VDD_LIST_MONITORS  UBD_VDD_CTL_CODE(0x801, UBD_VDD_ACCESS_READ)
/* in: UBD_VDD_ADD_MONITOR; out (optional): UBD_VDD_MONITOR_INFO */
#define IOCTL_UBD_VDD_ADD_MONITOR    UBD_VDD_CTL_CODE(0x802, UBD_VDD_ACCESS_READ | UBD_VDD_ACCESS_WRITE)
/* in: UBD_VDD_UPDATE_MODES; out (optional): UBD_VDD_MONITOR_INFO */
#define IOCTL_UBD_VDD_UPDATE_MODES   UBD_VDD_CTL_CODE(0x803, UBD_VDD_ACCESS_READ | UBD_VDD_ACCESS_WRITE)
/* in: UBD_VDD_REMOVE_MONITOR */
#define IOCTL_UBD_VDD_REMOVE_MONITOR UBD_VDD_CTL_CODE(0x804, UBD_VDD_ACCESS_READ | UBD_VDD_ACCESS_WRITE)
/* no input */
#define IOCTL_UBD_VDD_REMOVE_ALL     UBD_VDD_CTL_CODE(0x805, UBD_VDD_ACCESS_READ | UBD_VDD_ACCESS_WRITE)
/* out: UBD_VDD_CONFIG */
#define IOCTL_UBD_VDD_GET_CONFIG     UBD_VDD_CTL_CODE(0x806, UBD_VDD_ACCESS_READ)
/* in: UBD_VDD_CONFIG; out (optional): UBD_VDD_CONFIG */
#define IOCTL_UBD_VDD_SET_CONFIG     UBD_VDD_CTL_CODE(0x807, UBD_VDD_ACCESS_READ | UBD_VDD_ACCESS_WRITE)

/*
 * Win32 errors a client sees (the driver completes with the NTSTATUS in
 * brackets):
 *   ERROR_INVALID_PARAMETER (87)   bad size, flag, id, name or mode   [STATUS_INVALID_PARAMETER]
 *   ERROR_INSUFFICIENT_BUFFER (122) output buffer too small           [STATUS_BUFFER_TOO_SMALL]
 *   ERROR_ALREADY_EXISTS (183)     add: device id already has a monitor [STATUS_OBJECT_NAME_COLLISION]
 *   ERROR_NOT_FOUND (1168)         update/remove: unknown device id   [STATUS_NOT_FOUND]
 *   ERROR_NOT_ENOUGH_QUOTA (1816)  add: monitor limit reached         [STATUS_QUOTA_EXCEEDED]
 *   ERROR_INVALID_FUNCTION (1)     unknown IOCTL                      [STATUS_INVALID_DEVICE_REQUEST]
 */

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* UBERDISPLAY_VDD_IOCTL_H */
