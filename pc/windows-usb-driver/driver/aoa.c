/*
 * aoa.c - Android Open Accessory control transfers.
 *
 * The ONLY vendor requests this file (and therefore this driver) can emit are
 * AOA 51 (get protocol), 52 (send string) and 53 (start accessory). There is
 * no generic passthrough: every setup packet is constructed here from fixed
 * request codes and validated arguments.
 */
#include "driver.h"

/* Short timeout so a wedged device cannot block the IOCTL thread forever. */
#define UD_CONTROL_TIMEOUT_MS  3000

static WDF_REQUEST_SEND_OPTIONS
UdTimeoutOptions(VOID)
{
    WDF_REQUEST_SEND_OPTIONS opt;
    WDF_REQUEST_SEND_OPTIONS_INIT(&opt, WDF_REQUEST_SEND_OPTION_TIMEOUT);
    WDF_REQUEST_SEND_OPTIONS_SET_TIMEOUT(
        &opt, WDF_REL_TIMEOUT_IN_MS(UD_CONTROL_TIMEOUT_MS));
    return opt;
}

NTSTATUS
UdAoaGetProtocol(_In_ PUD_DEVICE_CONTEXT Dev, _Out_ USHORT* Protocol)
{
    NTSTATUS status;
    WDF_USB_CONTROL_SETUP_PACKET setup;
    WDF_MEMORY_DESCRIPTOR memDesc;
    WDF_REQUEST_SEND_OPTIONS opt = UdTimeoutOptions();
    USHORT proto = 0;
    ULONG transferred = 0;

    *Protocol = 0;
    if (Dev->UsbDevice == NULL) {
        return STATUS_DEVICE_NOT_CONNECTED;
    }

    /* Device-to-host, vendor, recipient device, request 51, 2 bytes in. */
    WDF_USB_CONTROL_SETUP_PACKET_INIT_VENDOR(
        &setup, BmRequestDeviceToHost, BmRequestToDevice,
        AOA_REQ_GET_PROTOCOL, 0 /* wValue */, 0 /* wIndex */);

    WDF_MEMORY_DESCRIPTOR_INIT_BUFFER(&memDesc, &proto, sizeof(proto));

    status = WdfUsbTargetDeviceSendControlTransferSynchronously(
        Dev->UsbDevice, WDF_NO_HANDLE, &opt, &setup, &memDesc, &transferred);
    if (NT_SUCCESS(status) && transferred >= sizeof(USHORT)) {
        Dev->AoaProtocol = proto;
        *Protocol = proto;
    } else if (NT_SUCCESS(status)) {
        /* Device acknowledged but returned no/short data: treat as "not AOA". */
        *Protocol = 0;
    }
    return status;
}

NTSTATUS
UdAoaSendString(
    _In_ PUD_DEVICE_CONTEXT Dev,
    _In_ USHORT Index,
    _In_reads_bytes_(Len) const UCHAR* Data,
    _In_ USHORT Len)
{
    NTSTATUS status;
    WDF_USB_CONTROL_SETUP_PACKET setup;
    WDF_MEMORY_DESCRIPTOR memDesc;
    WDF_REQUEST_SEND_OPTIONS opt = UdTimeoutOptions();
    UCHAR buf[UD_AOA_STRING_MAX_BYTES + 1];
    USHORT sendLen;

    if (Dev->UsbDevice == NULL) {
        return STATUS_DEVICE_NOT_CONNECTED;
    }
    if (Index > UD_AOA_STRING_MAX_INDEX) {
        return STATUS_INVALID_PARAMETER;
    }
    if (Len > UD_AOA_STRING_MAX_BYTES) {
        return STATUS_INVALID_BUFFER_SIZE;
    }

    /* Copy and guarantee NUL termination; AOA strings are C strings. */
    RtlZeroMemory(buf, sizeof(buf));
    if (Len > 0) {
        RtlCopyMemory(buf, Data, Len);
    }
    buf[Len] = 0;
    sendLen = (USHORT)(Len + 1); /* include the terminating NUL */

    /* Host-to-device, vendor, recipient device, request 52, wIndex = Index. */
    WDF_USB_CONTROL_SETUP_PACKET_INIT_VENDOR(
        &setup, BmRequestHostToDevice, BmRequestToDevice,
        AOA_REQ_SEND_STRING, 0 /* wValue */, Index /* wIndex */);

    WDF_MEMORY_DESCRIPTOR_INIT_BUFFER(&memDesc, buf, sendLen);

    status = WdfUsbTargetDeviceSendControlTransferSynchronously(
        Dev->UsbDevice, WDF_NO_HANDLE, &opt, &setup, &memDesc, NULL);
    return status;
}

NTSTATUS
UdAoaStart(_In_ PUD_DEVICE_CONTEXT Dev)
{
    NTSTATUS status;
    WDF_USB_CONTROL_SETUP_PACKET setup;
    WDF_REQUEST_SEND_OPTIONS opt = UdTimeoutOptions();

    if (Dev->UsbDevice == NULL) {
        return STATUS_DEVICE_NOT_CONNECTED;
    }

    /* Host-to-device, vendor, recipient device, request 53, no data stage. */
    WDF_USB_CONTROL_SETUP_PACKET_INIT_VENDOR(
        &setup, BmRequestHostToDevice, BmRequestToDevice,
        AOA_REQ_START, 0 /* wValue */, 0 /* wIndex */);

    status = WdfUsbTargetDeviceSendControlTransferSynchronously(
        Dev->UsbDevice, WDF_NO_HANDLE, &opt, &setup, NULL /* no data */, NULL);
    /* On success the device detaches and re-enumerates as 18D1:2D0x; this
     * filter instance will be torn down by PnP shortly after. */
    return status;
}

NTSTATUS
UdAoaLeave(_In_ PUD_DEVICE_CONTEXT Dev, _Out_ ULONG* Method)
{
    NTSTATUS status;

    *Method = UD_LEAVE_METHOD_NONE;
    if (Dev->UsbDevice == NULL) {
        return STATUS_DEVICE_NOT_CONNECTED;
    }

    /*
     * Honest limitation: AOA defines no "exit accessory" request. The only
     * kernel lever is to force the port to re-enumerate. CyclePort makes the
     * hub drop and re-add the device; what mode it returns in is the device's
     * choice (many stay in accessory until physically re-plugged or until the
     * accessory app is gone). We therefore only *attempt* a return to normal
     * and report exactly what we did.
     */
    status = WdfUsbTargetDeviceCyclePortSynchronously(Dev->UsbDevice);
    *Method = UD_LEAVE_METHOD_CYCLE_PORT;
    return status;
}
