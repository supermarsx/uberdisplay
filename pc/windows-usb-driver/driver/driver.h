/*
 * driver.h - internal definitions for uberdisplay_usbflt (KMDF lower filter).
 */
#ifndef UBERDISPLAY_DRIVER_H
#define UBERDISPLAY_DRIVER_H

#include <ntddk.h>
#include <wdf.h>
#include <usb.h>
#include <usbdlib.h>
#include <wdfusb.h>
#include <ntstrsafe.h>

#include "../include/uberdisplay_usb_ioctl.h"

/* Pool tag: 'UdFl' shows up as "lFdU" in !poolused. */
#define UD_POOL_TAG  'lFdU'

/* AOA vendor requests (bRequest on ep0). These three values are the ONLY
 * requests the driver will ever place on the wire. */
#define AOA_REQ_GET_PROTOCOL  51
#define AOA_REQ_SEND_STRING   52
#define AOA_REQ_START         53

/* Known accessory-mode product IDs under VID 0x18D1 (Google). */
#define AOA_VID_GOOGLE        0x18D1
#define AOA_PID_ACCESSORY     0x2D00
#define AOA_PID_ACCESSORY_ADB 0x2D01
#define AOA_PID_AUDIO         0x2D02
#define AOA_PID_AUDIO_ADB     0x2D03
#define AOA_PID_ACC_AUDIO     0x2D04
#define AOA_PID_ACC_AUDIO_ADB 0x2D05

/* adb interface identity (normal-mode debugging). */
#define ADB_IFACE_CLASS       0xFF
#define ADB_IFACE_SUBCLASS    0x42
#define ADB_IFACE_PROTOCOL    0x01

/* Registry parameters value names (under the driver service Parameters key). */
#define UD_REG_ENABLED        L"Enabled"
#define UD_REG_AUTOSWITCH     L"AutoSwitchOnAttach"
#define UD_REG_LOGLEVEL       L"LogLevel"
#define UD_REG_DEFAULTPREF    L"DefaultPreferredMode"
#define UD_REG_ALLOWLIST      L"AllowListVids"   /* REG_BINARY: array of uint16 */

/* ------------------------------------------------------------------ */
/* Driver-wide state (one instance, in the WDFDRIVER context).         */
/* ------------------------------------------------------------------ */
typedef struct _UD_DRIVER_CONTEXT {
    WDFDEVICE   ControlDevice;      /* the IOCTL control device (may be NULL
                                     * until the first filter attaches) */
    WDFWAITLOCK ListLock;           /* guards DeviceList + CookieNext */
    LIST_ENTRY  DeviceList;         /* UD_DEVICE_CONTEXT.ListEntry */
    volatile LONG DeviceCount;
    ULONG64     CookieNext;         /* next cookie to hand out (>=1) */
    UD_CONFIG   Config;             /* cached persisted config */
    WDFWAITLOCK ConfigLock;         /* guards Config */
} UD_DRIVER_CONTEXT, *PUD_DRIVER_CONTEXT;

WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(UD_DRIVER_CONTEXT, UdGetDriverContext)

/* ------------------------------------------------------------------ */
/* Per-attached-device state (filter FDO context).                     */
/* ------------------------------------------------------------------ */
typedef struct _UD_DEVICE_CONTEXT {
    LIST_ENTRY      ListEntry;      /* into UD_DRIVER_CONTEXT.DeviceList */
    WDFDEVICE       Device;         /* the filter WDFDEVICE */
    ULONG64         Cookie;
    USBD_PIPE_HANDLE Unused;        /* reserved */
    WDFUSBDEVICE    UsbDevice;      /* created in PrepareHardware; may be NULL */
    USB_DEVICE_DESCRIPTOR DevDesc;  /* cached device descriptor */
    USHORT          Mode;           /* UD_MODE_* */
    USHORT          ParentKind;     /* 0/1/2/3 */
    USHORT          BusAddress;
    USHORT          AoaProtocol;    /* last probed */
    BOOLEAN         HasAdbIface;
    BOOLEAN         OnAllowList;
    BOOLEAN         DescValid;
    WCHAR           Serial[UD_SERIAL_MAX_CHARS];
    WCHAR           Location[UD_LOCATION_MAX_CHARS];
} UD_DEVICE_CONTEXT, *PUD_DEVICE_CONTEXT;

WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(UD_DEVICE_CONTEXT, UdGetDeviceContext)

/* ------------------------------------------------------------------ */
/* Function prototypes.                                                */
/* ------------------------------------------------------------------ */

DRIVER_INITIALIZE DriverEntry;

EVT_WDF_DRIVER_DEVICE_ADD        UdEvtDeviceAdd;
EVT_WDF_DEVICE_PREPARE_HARDWARE  UdEvtDevicePrepareHardware;
EVT_WDF_DEVICE_RELEASE_HARDWARE  UdEvtDeviceReleaseHardware;
EVT_WDF_OBJECT_CONTEXT_CLEANUP   UdEvtDeviceContextCleanup;

/* control.c */
NTSTATUS UdCreateControlDevice(_In_ WDFDRIVER Driver);
EVT_WDF_IO_QUEUE_IO_DEVICE_CONTROL UdEvtIoDeviceControl;

/* aoa.c */
NTSTATUS UdAoaGetProtocol(_In_ PUD_DEVICE_CONTEXT Dev, _Out_ USHORT* Protocol);
NTSTATUS UdAoaSendString(_In_ PUD_DEVICE_CONTEXT Dev, _In_ USHORT Index,
                         _In_reads_bytes_(Len) const UCHAR* Data, _In_ USHORT Len);
NTSTATUS UdAoaStart(_In_ PUD_DEVICE_CONTEXT Dev);
NTSTATUS UdAoaLeave(_In_ PUD_DEVICE_CONTEXT Dev, _Out_ ULONG* Method);

/* device.c helpers */
VOID     UdClassifyMode(_In_ PUD_DEVICE_CONTEXT Dev);
VOID     UdReadDeviceIdentity(_In_ PUD_DEVICE_CONTEXT Dev);

/* registry.c */
NTSTATUS UdLoadConfig(_In_ WDFDRIVER Driver, _Out_ UD_CONFIG* Config);
NTSTATUS UdSaveConfig(_In_ WDFDRIVER Driver, _In_ const UD_CONFIG* Config);
VOID     UdDefaultConfig(_Out_ UD_CONFIG* Config);
BOOLEAN  UdConfigValid(_In_ const UD_CONFIG* Config);

/* driver.c helpers */
PUD_DRIVER_CONTEXT UdDriverCtx(VOID);
WDFDRIVER UdGetDriver(VOID);
PUD_DEVICE_CONTEXT UdFindByCookie(_In_ ULONG64 Cookie); /* returns ctx, no ref */

#endif /* UBERDISPLAY_DRIVER_H */
