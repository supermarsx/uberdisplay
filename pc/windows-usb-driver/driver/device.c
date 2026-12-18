/*
 * device.c - device identity + mode classification helpers.
 */
#include "driver.h"

/* Read serial string and location/address properties into the context. All
 * best-effort: failures leave the corresponding fields zeroed. */
VOID
UdReadDeviceIdentity(_In_ PUD_DEVICE_CONTEXT Dev)
{
    NTSTATUS status;
    USHORT numChars;
    ULONG resultLen = 0;
    WDFMEMORY mem = NULL;

    RtlZeroMemory(Dev->Serial, sizeof(Dev->Serial));
    RtlZeroMemory(Dev->Location, sizeof(Dev->Location));

    /* Serial number string (iSerialNumber), if the device provides one. */
    if (Dev->UsbDevice != NULL && Dev->DescValid && Dev->DevDesc.iSerialNumber != 0) {
        numChars = (USHORT)(RTL_NUMBER_OF(Dev->Serial) - 1);
        status = WdfUsbTargetDeviceQueryString(
            Dev->UsbDevice, NULL, NULL,
            Dev->Serial, &numChars,
            Dev->DevDesc.iSerialNumber, 0x0409 /* en-US */);
        if (!NT_SUCCESS(status)) {
            RtlZeroMemory(Dev->Serial, sizeof(Dev->Serial));
        } else if (numChars < RTL_NUMBER_OF(Dev->Serial)) {
            Dev->Serial[numChars] = 0;
        }
        Dev->Serial[RTL_NUMBER_OF(Dev->Serial) - 1] = 0;
    }

    /* Location string (bus/port path). DevicePropertyLocationInformation is a
     * REG_SZ. Allocate into a WDFMEMORY, then copy bounded. */
    status = WdfDeviceAllocAndQueryProperty(
        Dev->Device, DevicePropertyLocationInformation,
        NonPagedPoolNx, WDF_NO_OBJECT_ATTRIBUTES, &mem);
    if (NT_SUCCESS(status) && mem != NULL) {
        size_t bytes = 0;
        PWCHAR src = (PWCHAR)WdfMemoryGetBuffer(mem, &bytes);
        if (src != NULL && bytes >= sizeof(WCHAR)) {
            /* Copy up to capacity-1 chars, force NUL. */
            (void)RtlStringCchCopyNW(
                Dev->Location, RTL_NUMBER_OF(Dev->Location) - 1,
                src, (bytes / sizeof(WCHAR)));
            Dev->Location[RTL_NUMBER_OF(Dev->Location) - 1] = 0;
        }
        WdfObjectDelete(mem);
        mem = NULL;
    }

    /* Bus address (port number on the hub), a single ULONG. */
    {
        ULONG addr = 0;
        status = WdfDeviceQueryProperty(
            Dev->Device, DevicePropertyAddress,
            sizeof(addr), &addr, &resultLen);
        if (NT_SUCCESS(status) && resultLen == sizeof(addr)) {
            Dev->BusAddress = (USHORT)(addr & 0xFFFF);
        }
    }

    /* Parent kind: best-effort. We read the enumerator name of this devnode;
     * a precise usbccgp-vs-dg_ssudbus determination would require walking to
     * the parent's service key, which a lower filter cannot do portably. Left
     * as "other/unknown" unless a cheap signal is available. */
    Dev->ParentKind = 0;
}

/* Parse the active configuration descriptor to detect an adb interface
 * (vendor class 0xFF / subclass 0x42 / protocol 0x01). */
static BOOLEAN
UdHasAdbInterface(_In_ PUD_DEVICE_CONTEXT Dev)
{
    NTSTATUS status;
    WDFMEMORY mem = NULL;
    USHORT size = 0;
    BOOLEAN found = FALSE;

    if (Dev->UsbDevice == NULL) {
        return FALSE;
    }

    /* First call with NULL buffer returns required size in `size`. */
    status = WdfUsbTargetDeviceRetrieveConfigDescriptor(Dev->UsbDevice, NULL, &size);
    if (status != STATUS_BUFFER_TOO_SMALL || size < sizeof(USB_CONFIGURATION_DESCRIPTOR)) {
        return FALSE;
    }

    status = WdfMemoryCreate(WDF_NO_OBJECT_ATTRIBUTES, NonPagedPoolNx,
                             UD_POOL_TAG, size, &mem, NULL);
    if (!NT_SUCCESS(status)) {
        return FALSE;
    }

    status = WdfUsbTargetDeviceRetrieveConfigDescriptor(Dev->UsbDevice,
                                                        WdfMemoryGetBuffer(mem, NULL),
                                                        &size);
    if (NT_SUCCESS(status)) {
        PUSB_CONFIGURATION_DESCRIPTOR cfg =
            (PUSB_CONFIGURATION_DESCRIPTOR)WdfMemoryGetBuffer(mem, NULL);
        PUCHAR start = (PUCHAR)cfg;
        PUCHAR end = start + size;
        PUCHAR p = start;

        /* Walk descriptors manually; bLength guards against malformed data. */
        while (p + 2 <= end) {
            UCHAR bLength = p[0];
            UCHAR bType = p[1];
            if (bLength < 2 || p + bLength > end) {
                break;
            }
            if (bType == USB_INTERFACE_DESCRIPTOR_TYPE &&
                bLength >= sizeof(USB_INTERFACE_DESCRIPTOR)) {
                PUSB_INTERFACE_DESCRIPTOR ifd = (PUSB_INTERFACE_DESCRIPTOR)p;
                if (ifd->bInterfaceClass == ADB_IFACE_CLASS &&
                    ifd->bInterfaceSubClass == ADB_IFACE_SUBCLASS &&
                    ifd->bInterfaceProtocol == ADB_IFACE_PROTOCOL) {
                    found = TRUE;
                    break;
                }
            }
            p += bLength;
        }
    }

    WdfObjectDelete(mem);
    return found;
}

VOID
UdClassifyMode(_In_ PUD_DEVICE_CONTEXT Dev)
{
    USHORT vid, pid;

    if (!Dev->DescValid) {
        Dev->Mode = UD_MODE_UNKNOWN;
        return;
    }

    vid = Dev->DevDesc.idVendor;
    pid = Dev->DevDesc.idProduct;
    Dev->HasAdbIface = UdHasAdbInterface(Dev);

    if (vid == AOA_VID_GOOGLE &&
        (pid == AOA_PID_ACCESSORY || pid == AOA_PID_ACC_AUDIO)) {
        Dev->Mode = UD_MODE_ACCESSORY;
    } else if (vid == AOA_VID_GOOGLE &&
               (pid == AOA_PID_ACCESSORY_ADB || pid == AOA_PID_ACC_AUDIO_ADB)) {
        Dev->Mode = UD_MODE_ACCESSORY_DEBUG;
    } else if (Dev->HasAdbIface) {
        Dev->Mode = UD_MODE_NORMAL_DEBUG;
    } else {
        Dev->Mode = UD_MODE_NORMAL;
    }
}
