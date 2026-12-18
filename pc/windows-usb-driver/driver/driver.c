/*
 * driver.c - DriverEntry, filter device add, hardware prepare/release.
 *
 * ATTACH POINT
 * ------------
 * uberdisplay_usbflt installs as a LOWER filter on the USB *device* stack of
 * an Android phone/tablet (the composite device devnode). It is matched by
 * the device's hardware/compatible IDs via the INF (Android VIDs), and may
 * optionally be registered as a LowerFilters class filter on the USB device
 * class if a broader attach is desired (documented in the INF/README).
 *
 * Being a lower filter means our WDFDEVICE sits directly above the USB bus
 * driver (USBHUB3/UCX) and below the composite function driver, whether that
 * function driver is Microsoft's usbccgp or Samsung's dg_ssudbus. Because the
 * default control pipe (endpoint 0) is owned and serviced by the bus driver,
 * not by the composite function driver, we can create a WDFUSBDEVICE on our
 * own device object and issue ep0 vendor control transfers (AOA 51/52/53)
 * regardless of which composite parent is loaded. We never touch the child
 * interface PDOs usbccgp/dg_ssudbus expose, so MTP and adb keep working.
 *
 * This is the same class of technique a competing product's filter uses to
 * trigger AOA while USB debugging is off; see README for the rationale and
 * the (unverified) assumptions about dg_ssudbus.
 */

#include "driver.h"

static WDFDRIVER g_Driver = NULL;

PUD_DRIVER_CONTEXT
UdDriverCtx(VOID)
{
    if (g_Driver == NULL) {
        return NULL;
    }
    return UdGetDriverContext(g_Driver);
}

WDFDRIVER
UdGetDriver(VOID)
{
    return g_Driver;
}

EVT_WDF_DRIVER_UNLOAD UdEvtDriverUnload;

VOID
UdEvtDriverUnload(_In_ WDFDRIVER Driver)
{
    UNREFERENCED_PARAMETER(Driver);
    /* Control device and all filter devices are WDF children of the driver
     * and are torn down automatically. Nothing else to free. */
}

NTSTATUS
DriverEntry(
    _In_ PDRIVER_OBJECT DriverObject,
    _In_ PUNICODE_STRING RegistryPath)
{
    NTSTATUS status;
    WDF_DRIVER_CONFIG config;
    WDF_OBJECT_ATTRIBUTES attrs;
    WDFDRIVER driver;
    PUD_DRIVER_CONTEXT drvCtx;

    WDF_DRIVER_CONFIG_INIT(&config, UdEvtDeviceAdd);
    config.EvtDriverUnload = UdEvtDriverUnload;
    config.DriverPoolTag = UD_POOL_TAG;

    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attrs, UD_DRIVER_CONTEXT);

    status = WdfDriverCreate(DriverObject, RegistryPath, &attrs, &config, &driver);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    g_Driver = driver;
    drvCtx = UdGetDriverContext(driver);
    RtlZeroMemory(drvCtx, sizeof(*drvCtx));
    InitializeListHead(&drvCtx->DeviceList);
    drvCtx->CookieNext = 1;
    drvCtx->DeviceCount = 0;

    status = WdfWaitLockCreate(WDF_NO_OBJECT_ATTRIBUTES, &drvCtx->ListLock);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    status = WdfWaitLockCreate(WDF_NO_OBJECT_ATTRIBUTES, &drvCtx->ConfigLock);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    /* Load persisted configuration (falls back to safe defaults). */
    status = UdLoadConfig(driver, &drvCtx->Config);
    if (!NT_SUCCESS(status)) {
        UdDefaultConfig(&drvCtx->Config);
    }

    /* The control device is created lazily on the first filter attach so that
     * it only exists when there is at least one candidate device. */
    return STATUS_SUCCESS;
}

NTSTATUS
UdEvtDeviceAdd(
    _In_ WDFDRIVER Driver,
    _Inout_ PWDFDEVICE_INIT DeviceInit)
{
    NTSTATUS status;
    WDF_OBJECT_ATTRIBUTES attrs;
    WDF_PNPPOWER_EVENT_CALLBACKS pnp;
    WDFDEVICE device;
    PUD_DEVICE_CONTEXT devCtx;
    PUD_DRIVER_CONTEXT drvCtx = UdGetDriverContext(Driver);

    /* Lower filter: do not become the power policy owner, just pass through. */
    WdfFdoInitSetFilter(DeviceInit);

    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&pnp);
    pnp.EvtDevicePrepareHardware = UdEvtDevicePrepareHardware;
    pnp.EvtDeviceReleaseHardware = UdEvtDeviceReleaseHardware;
    WdfDeviceInitSetPnpPowerEventCallbacks(DeviceInit, &pnp);

    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attrs, UD_DEVICE_CONTEXT);
    attrs.EvtCleanupCallback = UdEvtDeviceContextCleanup;

    status = WdfDeviceCreate(&DeviceInit, &attrs, &device);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    devCtx = UdGetDeviceContext(device);
    RtlZeroMemory(devCtx, sizeof(*devCtx));
    devCtx->Device = device;
    InitializeListHead(&devCtx->ListEntry);
    devCtx->Mode = UD_MODE_UNKNOWN;

    /* Assign a cookie and register in the global list. */
    WdfWaitLockAcquire(drvCtx->ListLock, NULL);
    devCtx->Cookie = drvCtx->CookieNext++;
    InsertTailList(&drvCtx->DeviceList, &devCtx->ListEntry);
    InterlockedIncrement(&drvCtx->DeviceCount);
    WdfWaitLockRelease(drvCtx->ListLock);

    /* Ensure the control device exists now that a candidate is present. */
    status = UdCreateControlDevice(Driver);
    if (!NT_SUCCESS(status)) {
        /* Non-fatal: the filter still passes I/O through; only the IOCTL
         * surface is unavailable. Keep the device so MTP/adb are unaffected. */
        status = STATUS_SUCCESS;
    }

    return status;
}

VOID
UdEvtDeviceContextCleanup(_In_ WDFOBJECT Object)
{
    PUD_DEVICE_CONTEXT devCtx = UdGetDeviceContext((WDFDEVICE)Object);
    PUD_DRIVER_CONTEXT drvCtx = UdDriverCtx();

    if (drvCtx == NULL) {
        return;
    }
    WdfWaitLockAcquire(drvCtx->ListLock, NULL);
    if (!IsListEmpty(&devCtx->ListEntry)) {
        RemoveEntryList(&devCtx->ListEntry);
        InitializeListHead(&devCtx->ListEntry);
        InterlockedDecrement(&drvCtx->DeviceCount);
    }
    WdfWaitLockRelease(drvCtx->ListLock);
}

NTSTATUS
UdEvtDevicePrepareHardware(
    _In_ WDFDEVICE Device,
    _In_ WDFCMRESLIST ResourcesRaw,
    _In_ WDFCMRESLIST ResourcesTranslated)
{
    NTSTATUS status;
    PUD_DEVICE_CONTEXT devCtx = UdGetDeviceContext(Device);
    WDF_USB_DEVICE_CREATE_CONFIG usbCfg;

    UNREFERENCED_PARAMETER(ResourcesRaw);
    UNREFERENCED_PARAMETER(ResourcesTranslated);

    /* Create a USB target device object on this filter's stack. This is legal
     * for a filter driver and routes control transfers to ep0 via the bus
     * driver below us. Request the client contract explicitly. */
    WDF_USB_DEVICE_CREATE_CONFIG_INIT(&usbCfg, USBD_CLIENT_CONTRACT_VERSION_602);

    status = WdfUsbTargetDeviceCreateWithParameters(
        Device, &usbCfg, WDF_NO_OBJECT_ATTRIBUTES, &devCtx->UsbDevice);
    if (!NT_SUCCESS(status)) {
        /* Some stacks (or a non-USB attach) will not allow this. Keep the
         * device usable as a pass-through; AOA IOCTLs will fail cleanly. */
        devCtx->UsbDevice = NULL;
        return STATUS_SUCCESS;
    }

    WdfUsbTargetDeviceGetDeviceDescriptor(devCtx->UsbDevice, &devCtx->DevDesc);
    devCtx->DescValid = TRUE;

    /* Fill VID/PID driven fields, serial, location, adb-iface detection. */
    UdReadDeviceIdentity(devCtx);
    UdClassifyMode(devCtx);

    return STATUS_SUCCESS;
}

NTSTATUS
UdEvtDeviceReleaseHardware(
    _In_ WDFDEVICE Device,
    _In_ WDFCMRESLIST ResourcesTranslated)
{
    PUD_DEVICE_CONTEXT devCtx = UdGetDeviceContext(Device);
    UNREFERENCED_PARAMETER(ResourcesTranslated);

    /* The WDFUSBDEVICE is a child of Device and is destroyed with it; null the
     * cache so late IOCTLs do not touch a torn-down target. */
    devCtx->UsbDevice = NULL;
    devCtx->DescValid = FALSE;
    return STATUS_SUCCESS;
}

/*
 * Resolve a cookie to its device context. The caller must hold no lock; this
 * function takes the list lock, finds the entry, and returns the raw context
 * pointer. The returned context stays valid only while at least one I/O is in
 * flight on the control queue, which WDF guarantees against teardown via the
 * queue's reference. For AOA transfers we additionally re-validate UsbDevice
 * under the lock inside each aoa.c call path.
 */
PUD_DEVICE_CONTEXT
UdFindByCookie(_In_ ULONG64 Cookie)
{
    PUD_DRIVER_CONTEXT drvCtx = UdDriverCtx();
    PLIST_ENTRY e;
    PUD_DEVICE_CONTEXT found = NULL;

    if (drvCtx == NULL || Cookie == 0) {
        return NULL;
    }
    WdfWaitLockAcquire(drvCtx->ListLock, NULL);
    for (e = drvCtx->DeviceList.Flink; e != &drvCtx->DeviceList; e = e->Flink) {
        PUD_DEVICE_CONTEXT c = CONTAINING_RECORD(e, UD_DEVICE_CONTEXT, ListEntry);
        if (c->Cookie == Cookie) {
            found = c;
            break;
        }
    }
    WdfWaitLockRelease(drvCtx->ListLock);
    return found;
}
