/*
 * control.c - control device, SDDL, and the validated IOCTL dispatcher.
 *
 * SECURITY BOUNDARY
 * -----------------
 * The control device is the only way user mode can drive AOA. Its ACL (below)
 * restricts opens to SYSTEM and the local Administrators group with full
 * access, and grants the Interactive User group read+write so the signed-in
 * desktop user running the UberDisplay companion app can issue IOCTLs without
 * elevation. Remote/network and anonymous principals get nothing. Every IOCTL
 * re-checks buffer sizes and value ranges; no request reaches the USB wire
 * unless it is one of AOA 51/52/53 with validated arguments.
 *
 * If a deployment wants to require elevation for every call, change the SDDL
 * to SDDL_DEVOBJ_SYS_ALL_ADM_ALL (drop the Interactive-User ACE) and rebuild;
 * this is called out in README and IOCTL.md.
 */

#include <initguid.h>
#include "driver.h"

/* Control device interface GUID {7F3A1C40-2B6E-4E5A-9B2D-6C1E8A4D9F01}. */
DEFINE_GUID(GUID_DEVINTERFACE_UBERDISPLAY_USBFLT,
    0x7f3a1c40, 0x2b6e, 0x4e5a, 0x9b, 0x2d, 0x6c, 0x1e, 0x8a, 0x4d, 0x9f, 0x01);

/* SYSTEM: all; BUILTIN\Administrators: all; Interactive Users: read+write. */
static const WCHAR g_ControlSddlText[] =
    L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";
static const WCHAR g_ControlDeviceNameText[] = L"\\Device\\UberDisplayUsbFlt";
static const WCHAR g_ControlSymlinkText[]     = L"\\DosDevices\\UberDisplayUsbFlt";

NTSTATUS
UdCreateControlDevice(_In_ WDFDRIVER Driver)
{
    NTSTATUS status;
    PWDFDEVICE_INIT init = NULL;
    WDF_OBJECT_ATTRIBUTES attrs;
    WDFDEVICE control;
    WDF_IO_QUEUE_CONFIG queueCfg;
    WDFQUEUE queue;
    PUD_DRIVER_CONTEXT drvCtx = UdGetDriverContext(Driver);
    UNICODE_STRING sddl, devName, symlink;

    /* Idempotent: only one control device for the whole driver. */
    if (drvCtx->ControlDevice != NULL) {
        return STATUS_SUCCESS;
    }

    RtlInitUnicodeString(&sddl, g_ControlSddlText);
    RtlInitUnicodeString(&devName, g_ControlDeviceNameText);
    RtlInitUnicodeString(&symlink, g_ControlSymlinkText);

    init = WdfControlDeviceInitAllocate(Driver, &sddl);
    if (init == NULL) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    WdfDeviceInitSetDeviceType(init, FILE_DEVICE_UNKNOWN);
    WdfDeviceInitSetCharacteristics(init, FILE_DEVICE_SECURE_OPEN, FALSE);
    WdfDeviceInitSetExclusive(init, FALSE);

    status = WdfDeviceInitAssignName(init, &devName);
    if (!NT_SUCCESS(status)) {
        WdfDeviceInitFree(init);
        return status;
    }

    WDF_OBJECT_ATTRIBUTES_INIT(&attrs);
    status = WdfDeviceCreate(&init, &attrs, &control);
    if (!NT_SUCCESS(status)) {
        /* On failure WdfDeviceCreate frees init for us only if it consumed it;
         * if it did not set *init to NULL, free defensively. */
        if (init != NULL) {
            WdfDeviceInitFree(init);
        }
        return status;
    }

    status = WdfDeviceCreateSymbolicLink(control, &symlink);
    if (!NT_SUCCESS(status)) {
        WdfObjectDelete(control);
        return status;
    }

    status = WdfDeviceCreateDeviceInterface(
        control, &GUID_DEVINTERFACE_UBERDISPLAY_USBFLT, NULL);
    if (!NT_SUCCESS(status)) {
        WdfObjectDelete(control);
        return status;
    }

    WDF_IO_QUEUE_CONFIG_INIT_DEFAULT_QUEUE(&queueCfg, WdfIoQueueDispatchSequential);
    queueCfg.EvtIoDeviceControl = UdEvtIoDeviceControl;
    status = WdfIoQueueCreate(control, &queueCfg, WDF_NO_OBJECT_ATTRIBUTES, &queue);
    if (!NT_SUCCESS(status)) {
        WdfObjectDelete(control);
        return status;
    }

    WdfControlFinishInitializing(control);
    drvCtx->ControlDevice = control;
    return STATUS_SUCCESS;
}

/* ------------------------------------------------------------------ */
/* IOCTL handlers                                                      */
/* ------------------------------------------------------------------ */

static NTSTATUS
UdHandleGetVersion(_In_ WDFREQUEST Request, _Out_ size_t* Info)
{
    NTSTATUS status;
    UD_VERSION_STATUS* out = NULL;
    PUD_DRIVER_CONTEXT drvCtx = UdDriverCtx();

    *Info = 0;
    status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*out), (PVOID*)&out, NULL);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    RtlZeroMemory(out, sizeof(*out));
    out->AbiMajor = (uint16_t)UD_ABI_VERSION_MAJOR;
    out->AbiMinor = (uint16_t)UD_ABI_VERSION_MINOR;
    out->DriverMajor = 1;
    out->DriverMinor = 0;
    out->DriverPatch = 0;
    if (drvCtx != NULL) {
        WdfWaitLockAcquire(drvCtx->ConfigLock, NULL);
        out->Flags = (drvCtx->Config.Enabled ? 1u : 0u) |
                     (drvCtx->Config.AutoSwitchOnAttach ? 2u : 0u);
        WdfWaitLockRelease(drvCtx->ConfigLock);
        out->AttachedDeviceCount = (uint32_t)drvCtx->DeviceCount;
    }
    out->KmdfVersion = ((uint64_t)1 << 32) | 33;
    *Info = sizeof(*out);
    return STATUS_SUCCESS;
}

static NTSTATUS
UdHandleEnum(_In_ WDFREQUEST Request, _Out_ size_t* Info)
{
    NTSTATUS status;
    PUD_DRIVER_CONTEXT drvCtx = UdDriverCtx();
    PVOID outBuf = NULL;
    size_t outLen = 0;
    UD_ENUM_HEADER hdr;
    ULONG count = 0, copied = 0;
    size_t need;
    PLIST_ENTRY e;
    PUCHAR writePtr;

    *Info = 0;
    if (drvCtx == NULL) {
        return STATUS_DEVICE_NOT_READY;
    }

    status = WdfRequestRetrieveOutputBuffer(Request, sizeof(UD_ENUM_HEADER),
                                            &outBuf, &outLen);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    WdfWaitLockAcquire(drvCtx->ListLock, NULL);

    for (e = drvCtx->DeviceList.Flink; e != &drvCtx->DeviceList; e = e->Flink) {
        count++;
    }
    need = sizeof(UD_ENUM_HEADER) + (size_t)count * sizeof(UD_DEVICE_ENTRY);

    RtlZeroMemory(&hdr, sizeof(hdr));
    hdr.StructSize = sizeof(UD_ENUM_HEADER);
    hdr.EntrySize = sizeof(UD_DEVICE_ENTRY);
    hdr.Count = count;
    hdr.TotalBytesRequired = (uint32_t)need;

    writePtr = (PUCHAR)outBuf + sizeof(UD_ENUM_HEADER);
    for (e = drvCtx->DeviceList.Flink; e != &drvCtx->DeviceList; e = e->Flink) {
        PUD_DEVICE_CONTEXT c = CONTAINING_RECORD(e, UD_DEVICE_CONTEXT, ListEntry);
        if ((size_t)(writePtr + sizeof(UD_DEVICE_ENTRY) - (PUCHAR)outBuf) > outLen) {
            break; /* no room for another whole entry */
        }
        {
            UD_DEVICE_ENTRY entry;
            RtlZeroMemory(&entry, sizeof(entry));
            entry.Cookie = c->Cookie;
            entry.VendorId = c->DescValid ? c->DevDesc.idVendor : 0;
            entry.ProductId = c->DescValid ? c->DevDesc.idProduct : 0;
            entry.Mode = c->Mode;
            entry.PreferredMode = (uint16_t)drvCtx->Config.DefaultPreferredMode;
            entry.UsbBusAddress = c->BusAddress;
            entry.ParentKind = c->ParentKind;
            entry.AoaProtocol = c->AoaProtocol;
            entry.Flags = (c->OnAllowList ? 1u : 0u) | (c->HasAdbIface ? 2u : 0u);
            RtlCopyMemory(entry.Serial, c->Serial,
                          sizeof(entry.Serial) < sizeof(c->Serial) ?
                          sizeof(entry.Serial) : sizeof(c->Serial));
            RtlCopyMemory(entry.Location, c->Location,
                          sizeof(entry.Location) < sizeof(c->Location) ?
                          sizeof(entry.Location) : sizeof(c->Location));
            entry.Serial[UD_SERIAL_MAX_CHARS - 1] = 0;
            entry.Location[UD_LOCATION_MAX_CHARS - 1] = 0;
            RtlCopyMemory(writePtr, &entry, sizeof(entry));
            writePtr += sizeof(entry);
            copied++;
        }
    }
    WdfWaitLockRelease(drvCtx->ListLock);

    hdr.Returned = copied;
    RtlCopyMemory(outBuf, &hdr, sizeof(hdr));
    *Info = sizeof(UD_ENUM_HEADER) + (size_t)copied * sizeof(UD_DEVICE_ENTRY);

    return (copied < count) ? STATUS_BUFFER_OVERFLOW : STATUS_SUCCESS;
}

static NTSTATUS
UdHandleGetProtocol(_In_ WDFREQUEST Request, _Out_ size_t* Info)
{
    NTSTATUS status;
    UD_DEVICE_REF* in = NULL;
    UD_AOA_PROTOCOL* out = NULL;
    PUD_DEVICE_CONTEXT dev;
    USHORT proto = 0;

    *Info = 0;
    status = WdfRequestRetrieveInputBuffer(Request, sizeof(*in), (PVOID*)&in, NULL);
    if (!NT_SUCCESS(status)) return status;
    status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*out), (PVOID*)&out, NULL);
    if (!NT_SUCCESS(status)) return status;

    dev = UdFindByCookie(in->Cookie);
    if (dev == NULL) return STATUS_NOT_FOUND;

    status = UdAoaGetProtocol(dev, &proto);
    RtlZeroMemory(out, sizeof(*out));
    out->Cookie = in->Cookie;
    out->Protocol = proto;
    *Info = sizeof(*out);
    return status;
}

static NTSTATUS
UdHandleSendString(_In_ WDFREQUEST Request)
{
    NTSTATUS status;
    UD_AOA_SEND_STRING* in = NULL;
    PUD_DEVICE_CONTEXT dev;

    status = WdfRequestRetrieveInputBuffer(Request, sizeof(*in), (PVOID*)&in, NULL);
    if (!NT_SUCCESS(status)) return status;

    if (in->StringIndex > UD_AOA_STRING_MAX_INDEX) return STATUS_INVALID_PARAMETER;
    if (in->ByteCount > UD_AOA_STRING_MAX_BYTES) return STATUS_INVALID_BUFFER_SIZE;

    dev = UdFindByCookie(in->Cookie);
    if (dev == NULL) return STATUS_NOT_FOUND;

    return UdAoaSendString(dev, in->StringIndex, in->Data, in->ByteCount);
}

static NTSTATUS
UdHandleStart(_In_ WDFREQUEST Request)
{
    NTSTATUS status;
    UD_DEVICE_REF* in = NULL;
    PUD_DEVICE_CONTEXT dev;

    status = WdfRequestRetrieveInputBuffer(Request, sizeof(*in), (PVOID*)&in, NULL);
    if (!NT_SUCCESS(status)) return status;
    dev = UdFindByCookie(in->Cookie);
    if (dev == NULL) return STATUS_NOT_FOUND;
    return UdAoaStart(dev);
}

static NTSTATUS
UdHandleLeave(_In_ WDFREQUEST Request, _Out_ size_t* Info)
{
    NTSTATUS status;
    UD_DEVICE_REF* in = NULL;
    UD_LEAVE_RESULT* out = NULL;
    PUD_DEVICE_CONTEXT dev;
    ULONG method = UD_LEAVE_METHOD_NONE;

    *Info = 0;
    status = WdfRequestRetrieveInputBuffer(Request, sizeof(*in), (PVOID*)&in, NULL);
    if (!NT_SUCCESS(status)) return status;
    status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*out), (PVOID*)&out, NULL);
    if (!NT_SUCCESS(status)) return status;

    dev = UdFindByCookie(in->Cookie);
    if (dev == NULL) return STATUS_NOT_FOUND;

    status = UdAoaLeave(dev, &method);
    RtlZeroMemory(out, sizeof(*out));
    out->Cookie = in->Cookie;
    out->Method = method;
    out->NtStatus = (int32_t)status;
    *Info = sizeof(*out);
    /* Report the attempt itself as success; the device-level result is in the
     * output struct so the client can decide what to do. */
    return STATUS_SUCCESS;
}

static NTSTATUS
UdHandleGetConfig(_In_ WDFREQUEST Request, _Out_ size_t* Info)
{
    NTSTATUS status;
    UD_CONFIG* out = NULL;
    PUD_DRIVER_CONTEXT drvCtx = UdDriverCtx();

    *Info = 0;
    if (drvCtx == NULL) return STATUS_DEVICE_NOT_READY;
    status = WdfRequestRetrieveOutputBuffer(Request, sizeof(*out), (PVOID*)&out, NULL);
    if (!NT_SUCCESS(status)) return status;

    WdfWaitLockAcquire(drvCtx->ConfigLock, NULL);
    RtlCopyMemory(out, &drvCtx->Config, sizeof(*out));
    WdfWaitLockRelease(drvCtx->ConfigLock);
    out->StructSize = sizeof(UD_CONFIG);
    *Info = sizeof(*out);
    return STATUS_SUCCESS;
}

static NTSTATUS
UdHandleSetConfig(_In_ WDFREQUEST Request)
{
    NTSTATUS status;
    UD_CONFIG* in = NULL;
    UD_CONFIG local;
    PUD_DRIVER_CONTEXT drvCtx = UdDriverCtx();

    if (drvCtx == NULL) return STATUS_DEVICE_NOT_READY;
    status = WdfRequestRetrieveInputBuffer(Request, sizeof(*in), (PVOID*)&in, NULL);
    if (!NT_SUCCESS(status)) return status;

    RtlCopyMemory(&local, in, sizeof(local));
    local.StructSize = sizeof(UD_CONFIG);
    if (!UdConfigValid(&local)) {
        return STATUS_INVALID_PARAMETER;
    }

    status = UdSaveConfig(UdGetDriver(), &local);
    if (NT_SUCCESS(status)) {
        WdfWaitLockAcquire(drvCtx->ConfigLock, NULL);
        RtlCopyMemory(&drvCtx->Config, &local, sizeof(local));
        WdfWaitLockRelease(drvCtx->ConfigLock);
    }
    return status;
}

VOID
UdEvtIoDeviceControl(
    _In_ WDFQUEUE Queue,
    _In_ WDFREQUEST Request,
    _In_ size_t OutputBufferLength,
    _In_ size_t InputBufferLength,
    _In_ ULONG IoControlCode)
{
    NTSTATUS status;
    size_t info = 0;

    UNREFERENCED_PARAMETER(Queue);
    UNREFERENCED_PARAMETER(OutputBufferLength);
    UNREFERENCED_PARAMETER(InputBufferLength);

    switch (IoControlCode) {
    case IOCTL_UBERDISPLAY_GET_VERSION:
        status = UdHandleGetVersion(Request, &info);
        break;
    case IOCTL_UBERDISPLAY_ENUM_DEVICES:
        status = UdHandleEnum(Request, &info);
        break;
    case IOCTL_UBERDISPLAY_AOA_GET_PROTOCOL:
        status = UdHandleGetProtocol(Request, &info);
        break;
    case IOCTL_UBERDISPLAY_AOA_SEND_STRING:
        status = UdHandleSendString(Request);
        break;
    case IOCTL_UBERDISPLAY_AOA_START:
        status = UdHandleStart(Request);
        break;
    case IOCTL_UBERDISPLAY_AOA_LEAVE:
        status = UdHandleLeave(Request, &info);
        break;
    case IOCTL_UBERDISPLAY_GET_CONFIG:
        status = UdHandleGetConfig(Request, &info);
        break;
    case IOCTL_UBERDISPLAY_SET_CONFIG:
        status = UdHandleSetConfig(Request);
        break;
    default:
        status = STATUS_INVALID_DEVICE_REQUEST;
        break;
    }

    WdfRequestCompleteWithInformation(Request, status, info);
}
