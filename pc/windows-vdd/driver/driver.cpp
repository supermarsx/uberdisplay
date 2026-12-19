// driver.cpp - UberDisplay indirect display driver (UMDF 2 + IddCx).
//
// One root-enumerated device hosts one IddCx adapter with up to
// UBD_VDD_HARD_MAX_MONITORS connectors. Monitors are created and removed at
// runtime through the IOCTLs in include/uberdisplay_vdd_ioctl.h; each belongs
// to one tablet (the host's device id) and gets a stable connector index,
// container id, EDID serial and EDID derived from that id, so Windows keeps a
// separate arrangement per tablet.
//
// Lifetime, in the order IddCx documents it:
//   DriverEntry -> EvtDeviceAdd: IddCxDeviceInitConfig, WdfDeviceCreate,
//       IddCxDeviceInitialize, device interface
//   EvtDeviceD0Entry: IddCxAdapterInitAsync
//   EvtIddCxAdapterInitFinished: IddCxMonitorCreate + IddCxMonitorArrival for
//       every configured monitor
//   EvtIddCxParseMonitorDescription / EvtIddCxMonitorQueryTargetModes: modes
//   EvtIddCxAdapterCommitModes: the mode Windows chose
//   EvtIddCxMonitorAssignSwapChain / UnassignSwapChain: frame processing
//   IddCxMonitorDeparture when a monitor is removed
#include <initguid.h> // this file defines GUID_DEVINTERFACE_UBERDISPLAY_VDD

#include "driver.h"

#include <TraceLoggingProvider.h>
#include <cstdarg>
#include <cstdio>
#include <cstring>
#include <new>

namespace ubd {

// ---- logging ---------------------------------------------------------------------

// {3C1D2F0A-7B64-4E19-A5C8-2D9E6F104B73}
TRACELOGGING_DEFINE_PROVIDER(g_traceProvider, "UberDisplay.Vdd",
                             (0x3c1d2f0a, 0x7b64, 0x4e19, 0xa5, 0xc8, 0x2d, 0x9e, 0x6f, 0x10, 0x4b, 0x73));

void LogInit() { TraceLoggingRegister(g_traceProvider); }
void LogShutdown() { TraceLoggingUnregister(g_traceProvider); }

void Log(LogLevel level, const char* format, ...) {
    char text[512];
    va_list args;
    va_start(args, format);
    vsnprintf_s(text, sizeof(text), _TRUNCATE, format, args);
    va_end(args);
    switch (level) {
    case LogLevel::Error:
        TraceLoggingWrite(g_traceProvider, "Error", TraceLoggingLevel(2), TraceLoggingString(text, "message"));
        break;
    case LogLevel::Warning:
        TraceLoggingWrite(g_traceProvider, "Warning", TraceLoggingLevel(3), TraceLoggingString(text, "message"));
        break;
    case LogLevel::Info:
        TraceLoggingWrite(g_traceProvider, "Info", TraceLoggingLevel(4), TraceLoggingString(text, "message"));
        break;
    default:
        TraceLoggingWrite(g_traceProvider, "Verbose", TraceLoggingLevel(5), TraceLoggingString(text, "message"));
        break;
    }
    if (level != LogLevel::Verbose) {
        OutputDebugStringA("UberDisplayVdd: ");
        OutputDebugStringA(text);
        OutputDebugStringA("\n");
    }
}

// ---- WDF object contexts -------------------------------------------------------------

struct DeviceContext {
    DeviceState* state;
};
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(DeviceContext, GetDeviceContext);

struct AdapterContext {
    DeviceState* state; // owned by the device object, which outlives the adapter
};
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(AdapterContext, GetAdapterContext);

struct MonitorContext {
    std::shared_ptr<MonitorRecord>* record; // deleted in the cleanup callback
    DeviceState* state;
};
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(MonitorContext, GetMonitorContext);

namespace {

class SharedLock {
public:
    explicit SharedLock(SRWLOCK* l) : m_lock(l) { AcquireSRWLockShared(m_lock); }
    ~SharedLock() { ReleaseSRWLockShared(m_lock); }
private:
    SRWLOCK* m_lock;
};
class ExclusiveLock {
public:
    explicit ExclusiveLock(SRWLOCK* l) : m_lock(l) { AcquireSRWLockExclusive(m_lock); }
    ~ExclusiveLock() { ReleaseSRWLockExclusive(m_lock); }
private:
    SRWLOCK* m_lock;
};
class ControlLock {
public:
    explicit ControlLock(DeviceState* s) : m_state(s) { EnterCriticalSection(&m_state->controlLock); }
    ~ControlLock() { LeaveCriticalSection(&m_state->controlLock); }
private:
    DeviceState* m_state;
};

const wchar_t kConfigValue[] = L"Config";
const wchar_t kMonitorsValue[] = L"Monitors";

NTSTATUS StatusFromCheck(Check c) {
    return c == Check::Ok ? STATUS_SUCCESS : STATUS_INVALID_PARAMETER;
}

std::shared_ptr<MonitorRecord> RecordOf(IDDCX_MONITOR monitor) {
    MonitorContext* context = GetMonitorContext(monitor);
    if (!context || !context->record) return nullptr;
    return *context->record;
}

UBD_VDD_CONFIG DefaultConfig() {
    UBD_VDD_CONFIG c = {};
    c.Size = sizeof(c);
    c.Flags = UBD_VDD_CONFIG_DEFAULT_FLAGS;
    c.MaxMonitors = UBD_VDD_DEFAULT_MAX_MONITORS;
    return c;
}

// ---- mode conversion -------------------------------------------------------------------

void FillSignalInfo(const UBD_VDD_MODE& mode, bool targetMode, DISPLAYCONFIG_VIDEO_SIGNAL_INFO* info) {
    const Timing t = ComputeTiming(mode);
    ZeroMemory(info, sizeof(*info));
    info->pixelRate = t.pixelClockHz;
    const Rational h = MakeRational(t.pixelClockHz, t.hTotal);
    info->hSyncFreq.Numerator = h.num;
    info->hSyncFreq.Denominator = h.den;
    const Rational v = MakeRational(mode.RefreshMilliHz, 1000);
    info->vSyncFreq.Numerator = v.num;
    info->vSyncFreq.Denominator = v.den;
    info->activeSize.cx = mode.Width;
    info->activeSize.cy = mode.Height;
    info->totalSize.cx = t.hTotal;
    info->totalSize.cy = t.vTotal;
    info->AdditionalSignalInfo.videoStandard = 255;
    // IddCx requires a divider of 0 in monitor modes and 1 in target modes.
    info->AdditionalSignalInfo.vSyncFreqDivider = targetMode ? 1 : 0;
    info->scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_PROGRESSIVE;
}

IDDCX_WIRE_BITS_PER_COMPONENT WireBits(bool hdr) {
    IDDCX_WIRE_BITS_PER_COMPONENT bits = {};
    bits.Rgb = hdr ? (IDDCX_BITS_PER_COMPONENT_8 | IDDCX_BITS_PER_COMPONENT_10) : IDDCX_BITS_PER_COMPONENT_8;
    return bits;
}

struct ModeSnapshot {
    UBD_VDD_MODE modes[UBD_VDD_MAX_TARGET_MODES];
    uint32_t count = 0;
    bool hdr = false;
};

void SnapshotModes(MonitorRecord* record, ModeSnapshot* out) {
    SharedLock lock(&record->lock);
    out->count = record->modeCount;
    out->hdr = record->hdr;
    memcpy(out->modes, record->modes, sizeof(UBD_VDD_MODE) * record->modeCount);
}

// The description callbacks get only the EDID, so the monitor is found by it.
std::shared_ptr<MonitorRecord> FindByDescription(DeviceState* state, const IDDCX_MONITOR_DESCRIPTION& description) {
    if (description.Type != IDDCX_MONITOR_DESCRIPTION_TYPE_EDID || description.pData == nullptr) return nullptr;
    SharedLock lock(&state->stateLock);
    for (const auto& record : state->monitors) {
        SharedLock recordLock(&record->lock);
        if (record->edidSize == description.DataSize && memcmp(record->edid, description.pData, record->edidSize) == 0) {
            return record;
        }
    }
    return nullptr;
}

// ---- registry persistence -------------------------------------------------------------------

NTSTATUS OpenDeviceKey(WDFDEVICE device, ACCESS_MASK access, WDFKEY* key) {
    return WdfDeviceOpenRegistryKey(device, PLUGPLAY_REGKEY_DEVICE | WDF_REGKEY_DEVICE_SUBKEY, access,
                                    WDF_NO_OBJECT_ATTRIBUTES, key);
}

void SaveBinary(WDFDEVICE device, const wchar_t* valueName, const void* data, size_t size) {
    WDFKEY key = nullptr;
    NTSTATUS status = OpenDeviceKey(device, KEY_SET_VALUE, &key);
    if (NT_SUCCESS(status)) {
        UNICODE_STRING name;
        RtlInitUnicodeString(&name, valueName);
        status = WdfRegistryAssignValue(key, &name, REG_BINARY, static_cast<ULONG>(size), const_cast<void*>(data));
        WdfRegistryClose(key);
    }
    if (!NT_SUCCESS(status)) Log(LogLevel::Warning, "saving %ls failed (0x%08lx)", valueName, status);
}

// Returns the number of bytes read, 0 when the value is absent or too large.
size_t LoadBinary(WDFKEY key, const wchar_t* valueName, void* data, size_t capacity) {
    UNICODE_STRING name;
    RtlInitUnicodeString(&name, valueName);
    ULONG length = 0;
    ULONG type = 0;
    const NTSTATUS status = WdfRegistryQueryValue(key, &name, static_cast<ULONG>(capacity), data, &length, &type);
    if (!NT_SUCCESS(status) || type != REG_BINARY) return 0;
    return length;
}

void LoadConfigFromKey(WDFKEY key, UBD_VDD_CONFIG* config) {
    UBD_VDD_CONFIG raw = {};
    const size_t length = LoadBinary(key, kConfigValue, &raw, sizeof(raw));
    UBD_VDD_CONFIG checked;
    if (ValidateConfig(&raw, length, &checked) == Check::Ok) *config = checked;
}

// Caller holds controlLock.
void SaveMonitors(DeviceState* state) {
    std::unique_ptr<PersistRecord[]> records(new (std::nothrow) PersistRecord[UBD_VDD_HARD_MAX_MONITORS]);
    std::unique_ptr<uint8_t[]> blob(new (std::nothrow) uint8_t[kPersistMaxSize]);
    if (!records || !blob) return;
    uint32_t count = 0;
    bool persist = false;
    {
        SharedLock lock(&state->stateLock);
        persist = (state->config.Flags & UBD_VDD_CONFIG_PERSIST) != 0;
        if (persist) {
            for (const auto& record : state->monitors) {
                if (count >= UBD_VDD_HARD_MAX_MONITORS) break;
                SharedLock recordLock(&record->lock);
                records[count].Slot = record->slot;
                records[count].Reserved = 0;
                records[count].Monitor = record->spec;
                ++count;
            }
        }
    }
    // With persistence off an empty list is written, so nothing returns after a reboot.
    const size_t size = EncodePersist(records.get(), count, blob.get(), kPersistMaxSize);
    if (size) SaveBinary(state->device, kMonitorsValue, blob.get(), size);
}

void SaveConfig(DeviceState* state) {
    UBD_VDD_CONFIG config;
    {
        SharedLock lock(&state->stateLock);
        config = state->config;
    }
    config.EffectiveFlags = 0;
    SaveBinary(state->device, kConfigValue, &config, sizeof(config));
}

// ---- monitor arrival / departure (caller holds controlLock) -------------------------------------

NTSTATUS ArriveMonitor(DeviceState* state, const std::shared_ptr<MonitorRecord>& record) {
    IDDCX_ADAPTER adapter = nullptr;
    {
        SharedLock lock(&state->stateLock);
        if (!state->adapterReady || record->monitor != nullptr) return STATUS_SUCCESS;
        adapter = state->adapter;
    }

    IDDCX_MONITOR_INFO info = {};
    {
        ExclusiveLock lock(&record->lock);
        record->hdr = state->hdrActive && (record->spec.Flags & UBD_VDD_MONITOR_HDR) != 0;
        record->modeCount = BuildTargetModes(record->spec.Modes, record->spec.ModeCount, record->spec.Flags, record->modes);
        EdidParams params = {};
        params.identity = record->identity;
        memcpy(params.name, record->spec.Name, sizeof(params.name));
        params.preferred = record->spec.Modes[0];
        params.hdr = record->hdr;
        params.maxLuminanceNits = record->spec.MaxLuminanceNits;
        params.minLuminanceMilliNits = record->spec.MinLuminanceMilliNits;
        record->edidSize = BuildEdid(params, record->edid);
        record->current = UBD_VDD_MODE{0, 0, 0};

        info.Size = sizeof(info);
        info.MonitorType = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL;
        info.ConnectorIndex = record->slot;
        info.MonitorDescription.Size = sizeof(info.MonitorDescription);
        info.MonitorDescription.Type = IDDCX_MONITOR_DESCRIPTION_TYPE_EDID;
        info.MonitorDescription.DataSize = static_cast<UINT>(record->edidSize);
        info.MonitorDescription.pData = record->edid; // lives as long as the record
        memcpy(&info.MonitorContainerId, record->identity.containerId, sizeof(GUID));
    }

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, MonitorContext);
    attributes.EvtCleanupCallback = [](WDFOBJECT object) {
        MonitorContext* context = GetMonitorContext(object);
        if (context && context->record) {
            delete context->record;
            context->record = nullptr;
        }
    };

    IDARG_IN_MONITORCREATE createIn = {};
    createIn.ObjectAttributes = &attributes;
    createIn.pMonitorInfo = &info;
    IDARG_OUT_MONITORCREATE createOut = {};
    NTSTATUS status = IddCxMonitorCreate(adapter, &createIn, &createOut);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "slot %u: IddCxMonitorCreate failed (0x%08lx)", record->slot, status);
        return status;
    }

    MonitorContext* context = GetMonitorContext(createOut.MonitorObject);
    context->state = state;
    context->record = new (std::nothrow) std::shared_ptr<MonitorRecord>(record);
    if (!context->record) {
        WdfObjectDelete(createOut.MonitorObject);
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    {
        ExclusiveLock lock(&state->stateLock);
        record->monitor = createOut.MonitorObject;
    }

    // Tell the OS the monitor is plugged in. The mode callbacks may run
    // before this returns.
    IDARG_OUT_MONITORARRIVAL arrivalOut = {};
    status = IddCxMonitorArrival(createOut.MonitorObject, &arrivalOut);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "slot %u: IddCxMonitorArrival failed (0x%08lx)", record->slot, status);
        {
            ExclusiveLock lock(&state->stateLock);
            record->monitor = nullptr;
        }
        WdfObjectDelete(createOut.MonitorObject);
        return status;
    }
    {
        ExclusiveLock lock(&state->stateLock);
        record->arrived = true;
        record->osAdapterLuid = arrivalOut.OsAdapterLuid;
        record->osTargetId = arrivalOut.OsTargetId;
    }
    Log(LogLevel::Info, "slot %u: monitor '%s' arrived, target id %u, %ux%u@%u mHz%s", record->slot,
        record->spec.DeviceId, arrivalOut.OsTargetId, record->spec.Modes[0].Width, record->spec.Modes[0].Height,
        record->spec.Modes[0].RefreshMilliHz, record->hdr ? ", HDR" : "");
    return STATUS_SUCCESS;
}

void DepartMonitor(DeviceState* state, const std::shared_ptr<MonitorRecord>& record) {
    IDDCX_MONITOR monitor = nullptr;
    bool arrived = false;
    {
        ExclusiveLock lock(&state->stateLock);
        monitor = record->monitor;
        arrived = record->arrived;
        record->monitor = nullptr;
        record->arrived = false;
    }
    if (monitor && arrived) {
        // Reports the unplug. IddCx unassigns the swap chain and owns the
        // monitor object from here on.
        const NTSTATUS status = IddCxMonitorDeparture(monitor);
        if (!NT_SUCCESS(status)) Log(LogLevel::Warning, "slot %u: IddCxMonitorDeparture failed (0x%08lx)", record->slot, status);
    }
    // Normally EvtIddCxMonitorUnassignSwapChain already stopped the thread.
    std::unique_ptr<SwapChainProcessor> processor;
    {
        ExclusiveLock lock(&record->lock);
        processor = std::move(record->processor);
        record->current = UBD_VDD_MODE{0, 0, 0};
    }
    processor.reset();
}

// Power-down or device removal: the adapter and its monitors go away with the
// device stack, so only the driver's own state is dropped (no IddCx calls,
// exactly like the Microsoft sample, which starts a new adapter on every D0
// entry).
void ForgetAdapter(DeviceState* state) {
    std::vector<std::shared_ptr<MonitorRecord>> records;
    {
        ExclusiveLock lock(&state->stateLock);
        state->adapterReady = false;
        state->adapter = nullptr;
        records = state->monitors;
        for (const auto& record : records) {
            record->monitor = nullptr;
            record->arrived = false;
        }
    }
    for (const auto& record : records) {
        std::unique_ptr<SwapChainProcessor> processor;
        {
            ExclusiveLock lock(&record->lock);
            processor = std::move(record->processor);
            record->current = UBD_VDD_MODE{0, 0, 0};
        }
        processor.reset();
    }
}

// ---- control operations (caller holds controlLock) ----------------------------------------------

void FillMonitorInfo(DeviceState* state, const std::shared_ptr<MonitorRecord>& record, UBD_VDD_MONITOR_INFO* info) {
    ZeroMemory(info, sizeof(*info));
    info->Size = sizeof(*info);
    bool adapterReady = false;
    {
        SharedLock lock(&state->stateLock);
        adapterReady = state->adapterReady;
        if (record->arrived) {
            info->State |= UBD_VDD_STATE_ARRIVED;
            info->OsTargetId = record->osTargetId;
            info->OsAdapterLuidLow = record->osAdapterLuid.LowPart;
            info->OsAdapterLuidHigh = record->osAdapterLuid.HighPart;
        }
    }
    SharedLock lock(&record->lock);
    info->Flags = record->spec.Flags;
    info->ConnectorIndex = record->slot;
    memcpy(info->DeviceId, record->spec.DeviceId, sizeof(info->DeviceId));
    memcpy(info->Name, record->spec.Name, sizeof(info->Name));
    memcpy(info->ContainerId, record->identity.containerId, sizeof(info->ContainerId));
    info->EdidSerial = record->identity.edidSerial;
    if (!adapterReady) info->State |= UBD_VDD_STATE_PENDING;
    if ((info->State & UBD_VDD_STATE_ARRIVED) && record->hdr) info->State |= UBD_VDD_STATE_HDR;
    if (record->processor) {
        info->State |= UBD_VDD_STATE_SWAPCHAIN;
        info->RenderAdapterLuidLow = record->renderAdapterLuid.LowPart;
        info->RenderAdapterLuidHigh = record->renderAdapterLuid.HighPart;
    }
    info->CurrentWidth = record->current.Width;
    info->CurrentHeight = record->current.Height;
    info->CurrentRefreshMilliHz = record->current.RefreshMilliHz;
    const uint64_t frames = record->frames.load(std::memory_order_relaxed);
    info->FramesProcessedLow = static_cast<uint32_t>(frames);
    info->FramesProcessedHigh = static_cast<uint32_t>(frames >> 32);
    info->ModeCount = record->spec.ModeCount;
    memcpy(info->Modes, record->spec.Modes, sizeof(info->Modes));
}

std::shared_ptr<MonitorRecord> FindByDeviceId(DeviceState* state, const char* deviceId) {
    SharedLock lock(&state->stateLock);
    for (const auto& record : state->monitors) {
        // spec.DeviceId never changes after creation.
        if (DeviceIdEquals(record->spec.DeviceId, deviceId)) return record;
    }
    return nullptr;
}

// `forcedSlot` is the persisted slot, or UBD_VDD_HARD_MAX_MONITORS to choose one.
NTSTATUS AddMonitor(DeviceState* state, const UBD_VDD_ADD_MONITOR& spec, uint32_t forcedSlot, bool enforceLimit,
                    std::shared_ptr<MonitorRecord>* created) {
    std::shared_ptr<MonitorRecord> record(new (std::nothrow) MonitorRecord());
    if (!record) return STATUS_INSUFFICIENT_RESOURCES;
    record->spec = spec;
    record->identity = DeriveIdentity(spec.DeviceId);
    {
        ExclusiveLock lock(&state->stateLock);
        uint32_t usedSlots = 0;
        for (const auto& existing : state->monitors) {
            if (DeviceIdEquals(existing->spec.DeviceId, spec.DeviceId)) return STATUS_OBJECT_NAME_COLLISION;
            usedSlots |= 1u << existing->slot;
        }
        if (enforceLimit && state->monitors.size() >= state->config.MaxMonitors) return STATUS_QUOTA_EXCEEDED;
        uint32_t slot = UBD_VDD_HARD_MAX_MONITORS;
        if (forcedSlot < UBD_VDD_HARD_MAX_MONITORS && (usedSlots & (1u << forcedSlot)) == 0) slot = forcedSlot;
        if (slot == UBD_VDD_HARD_MAX_MONITORS) slot = ChooseSlot(record->identity.preferredSlot, usedSlots);
        if (slot >= UBD_VDD_HARD_MAX_MONITORS) return STATUS_QUOTA_EXCEEDED;
        record->slot = slot;
        try {
            state->monitors.push_back(record);
        } catch (const std::bad_alloc&) {
            return STATUS_INSUFFICIENT_RESOURCES;
        }
    }

    const NTSTATUS status = ArriveMonitor(state, record);
    if (!NT_SUCCESS(status)) {
        ExclusiveLock lock(&state->stateLock);
        for (auto it = state->monitors.begin(); it != state->monitors.end(); ++it) {
            if (it->get() == record.get()) {
                state->monitors.erase(it);
                break;
            }
        }
        return status;
    }
    if (created) *created = record;
    return STATUS_SUCCESS;
}

NTSTATUS RemoveMonitor(DeviceState* state, const char* deviceId) {
    std::shared_ptr<MonitorRecord> record;
    {
        ExclusiveLock lock(&state->stateLock);
        for (auto it = state->monitors.begin(); it != state->monitors.end(); ++it) {
            if (DeviceIdEquals((*it)->spec.DeviceId, deviceId)) {
                record = *it;
                state->monitors.erase(it);
                break;
            }
        }
    }
    if (!record) return STATUS_NOT_FOUND;
    DepartMonitor(state, record);
    Log(LogLevel::Info, "slot %u: monitor '%s' removed", record->slot, record->spec.DeviceId);
    return STATUS_SUCCESS;
}

void RemoveAllMonitors(DeviceState* state) {
    std::vector<std::shared_ptr<MonitorRecord>> records;
    {
        ExclusiveLock lock(&state->stateLock);
        records.swap(state->monitors);
    }
    for (const auto& record : records) DepartMonitor(state, record);
}

// Sends the record's current mode list to IddCx for an arrived monitor.
NTSTATUS PushTargetModes(DeviceState* state, const std::shared_ptr<MonitorRecord>& record, IDDCX_MONITOR monitor) {
    ModeSnapshot snapshot;
    SnapshotModes(record.get(), &snapshot);
    if (state->hdrActive) {
        std::unique_ptr<IDDCX_TARGET_MODE2[]> modes(new (std::nothrow) IDDCX_TARGET_MODE2[snapshot.count]);
        if (!modes) return STATUS_INSUFFICIENT_RESOURCES;
        for (uint32_t i = 0; i < snapshot.count; ++i) {
            ZeroMemory(&modes[i], sizeof(modes[i]));
            modes[i].Size = sizeof(modes[i]);
            FillSignalInfo(snapshot.modes[i], true, &modes[i].TargetVideoSignalInfo.targetVideoSignalInfo);
            modes[i].BitsPerComponent = WireBits(snapshot.hdr);
        }
        IDARG_IN_UPDATEMODES2 in = {};
        in.Reason = IDDCX_UPDATE_REASON_OTHER;
        in.TargetModeCount = snapshot.count;
        in.pTargetModes = modes.get();
        return IddCxMonitorUpdateModes2(monitor, &in);
    }
    std::unique_ptr<IDDCX_TARGET_MODE[]> modes(new (std::nothrow) IDDCX_TARGET_MODE[snapshot.count]);
    if (!modes) return STATUS_INSUFFICIENT_RESOURCES;
    for (uint32_t i = 0; i < snapshot.count; ++i) {
        ZeroMemory(&modes[i], sizeof(modes[i]));
        modes[i].Size = sizeof(modes[i]);
        FillSignalInfo(snapshot.modes[i], true, &modes[i].TargetVideoSignalInfo.targetVideoSignalInfo);
    }
    IDARG_IN_UPDATEMODES in = {};
    in.Reason = IDDCX_UPDATE_REASON_OTHER;
    in.TargetModeCount = snapshot.count;
    in.pTargetModes = modes.get();
    return IddCxMonitorUpdateModes(monitor, &in);
}

NTSTATUS UpdateModes(DeviceState* state, const UBD_VDD_UPDATE_MODES& request, std::shared_ptr<MonitorRecord>* updated) {
    std::shared_ptr<MonitorRecord> record = FindByDeviceId(state, request.DeviceId);
    if (!record) return STATUS_NOT_FOUND;
    if (updated) *updated = record;

    IDDCX_MONITOR monitor = nullptr;
    {
        SharedLock lock(&state->stateLock);
        if (record->arrived) monitor = record->monitor;
    }

    bool unchanged = false;
    bool inPlace = false;
    {
        ExclusiveLock lock(&record->lock);
        unchanged = record->spec.ModeCount == request.ModeCount &&
                    memcmp(record->spec.Modes, request.Modes, sizeof(UBD_VDD_MODE) * request.ModeCount) == 0;
        if (unchanged) return STATUS_SUCCESS;
        // The EDID carries the preferred mode and the monitor-mode list was
        // reported at arrival. A new list can be applied in place only when
        // it keeps the preferred mode and adds nothing the monitor did not
        // already describe; anything else needs a re-plug with a new EDID.
        UBD_VDD_MODE next[UBD_VDD_MAX_TARGET_MODES];
        const uint32_t nextCount = BuildTargetModes(request.Modes, request.ModeCount, record->spec.Flags, next);
        inPlace = monitor != nullptr && ModeEquals(request.Modes[0], record->spec.Modes[0]) &&
                  ModesAreSubset(next, nextCount, record->modes, record->modeCount);
        memcpy(record->spec.Modes, request.Modes, sizeof(record->spec.Modes));
        record->spec.ModeCount = request.ModeCount;
        if (inPlace) {
            memcpy(record->modes, next, sizeof(UBD_VDD_MODE) * nextCount);
            record->modeCount = nextCount;
        }
    }
    if (monitor == nullptr) return STATUS_SUCCESS; // applied when the monitor arrives

    if (inPlace) {
        const NTSTATUS status = PushTargetModes(state, record, monitor);
        if (NT_SUCCESS(status)) return status;
        Log(LogLevel::Warning, "slot %u: IddCxMonitorUpdateModes failed (0x%08lx), re-plugging", record->slot, status);
    }
    // Same connector, container id and EDID serial, so Windows treats it as
    // the same monitor coming back with a different preferred mode.
    DepartMonitor(state, record);
    return ArriveMonitor(state, record);
}

// ---- IddCx callbacks --------------------------------------------------------------------------------

EVT_IDD_CX_ADAPTER_INIT_FINISHED EvtAdapterInitFinished;
EVT_IDD_CX_ADAPTER_COMMIT_MODES EvtAdapterCommitModes;
EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION EvtParseMonitorDescription;
EVT_IDD_CX_MONITOR_GET_DEFAULT_DESCRIPTION_MODES EvtMonitorGetDefaultModes;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES EvtMonitorQueryTargetModes;
EVT_IDD_CX_MONITOR_ASSIGN_SWAPCHAIN EvtMonitorAssignSwapChain;
EVT_IDD_CX_MONITOR_UNASSIGN_SWAPCHAIN EvtMonitorUnassignSwapChain;
EVT_IDD_CX_DEVICE_IO_CONTROL EvtDeviceIoControl;
// IddCx 1.10 (HDR) variants, registered only when available and enabled.
EVT_IDD_CX_ADAPTER_QUERY_TARGET_INFO EvtAdapterQueryTargetInfo;
EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION2 EvtParseMonitorDescription2;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES2 EvtMonitorQueryTargetModes2;
EVT_IDD_CX_ADAPTER_COMMIT_MODES2 EvtAdapterCommitModes2;
EVT_IDD_CX_MONITOR_SET_DEFAULT_HDR_METADATA EvtMonitorSetDefaultHdrMetadata;
EVT_IDD_CX_MONITOR_SET_GAMMA_RAMP EvtMonitorSetGammaRamp;

// The callbacks that take no adapter or monitor handle (the description
// parsers) need the device. There is exactly one device per driver instance:
// the INF gives each device its own host process (UmdfHostProcessSharing).
DeviceState* g_deviceState = nullptr;

_Use_decl_annotations_
NTSTATUS EvtAdapterInitFinished(IDDCX_ADAPTER adapter, const IDARG_IN_ADAPTER_INIT_FINISHED* args) {
    DeviceState* state = GetAdapterContext(adapter)->state;
    if (!NT_SUCCESS(args->AdapterInitStatus)) {
        Log(LogLevel::Error, "adapter start failed (0x%08lx)", args->AdapterInitStatus);
        return STATUS_SUCCESS;
    }
    ControlLock control(state);
    std::vector<std::shared_ptr<MonitorRecord>> records;
    {
        ExclusiveLock lock(&state->stateLock);
        if (state->adapter != adapter) return STATUS_SUCCESS; // a stale adapter from before a power cycle
        state->adapterReady = true;
        records = state->monitors;
    }
    Log(LogLevel::Info, "adapter ready, %zu monitor(s) to plug in", records.size());
    for (const auto& record : records) ArriveMonitor(state, record);
    return STATUS_SUCCESS;
}

void RecordCommittedMode(IDDCX_MONITOR monitor, IDDCX_PATH_FLAGS flags, const DISPLAYCONFIG_VIDEO_SIGNAL_INFO& signal) {
    std::shared_ptr<MonitorRecord> record = RecordOf(monitor);
    if (!record) return;
    ExclusiveLock lock(&record->lock);
    if ((flags & IDDCX_PATH_FLAGS_ACTIVE) != 0) {
        record->current.Width = signal.activeSize.cx;
        record->current.Height = signal.activeSize.cy;
        record->current.RefreshMilliHz = signal.vSyncFreq.Denominator
            ? static_cast<uint32_t>(static_cast<uint64_t>(signal.vSyncFreq.Numerator) * 1000 / signal.vSyncFreq.Denominator)
            : 0;
    } else {
        record->current = UBD_VDD_MODE{0, 0, 0};
    }
}

_Use_decl_annotations_
NTSTATUS EvtAdapterCommitModes(IDDCX_ADAPTER, const IDARG_IN_COMMITMODES* args) {
    // Nothing has to be reconfigured for a virtual monitor: the swap chain
    // that follows already has the new size. Only remember the mode.
    for (UINT i = 0; i < args->PathCount; ++i) {
        RecordCommittedMode(args->pPaths[i].MonitorObject, args->pPaths[i].Flags, args->pPaths[i].TargetVideoSignalInfo);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtAdapterCommitModes2(IDDCX_ADAPTER, const IDARG_IN_COMMITMODES2* args) {
    for (UINT i = 0; i < args->PathCount; ++i) {
        RecordCommittedMode(args->pPaths[i].MonitorObject, args->pPaths[i].Flags, args->pPaths[i].TargetVideoSignalInfo);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtParseMonitorDescription(const IDARG_IN_PARSEMONITORDESCRIPTION* in, IDARG_OUT_PARSEMONITORDESCRIPTION* out) {
    out->MonitorModeBufferOutputCount = 0;
    out->PreferredMonitorModeIdx = NO_PREFERRED_MODE;
    std::shared_ptr<MonitorRecord> record = g_deviceState ? FindByDescription(g_deviceState, in->MonitorDescription) : nullptr;
    if (!record) return STATUS_INVALID_PARAMETER; // not an EDID this driver generated
    ModeSnapshot snapshot;
    SnapshotModes(record.get(), &snapshot);

    out->MonitorModeBufferOutputCount = snapshot.count;
    if (in->MonitorModeBufferInputCount < snapshot.count) {
        // A zero count asks for the size only.
        return in->MonitorModeBufferInputCount > 0 ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
    }
    for (uint32_t i = 0; i < snapshot.count; ++i) {
        IDDCX_MONITOR_MODE* mode = &in->pMonitorModes[i];
        ZeroMemory(mode, sizeof(*mode));
        mode->Size = sizeof(*mode);
        mode->Origin = IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR;
        FillSignalInfo(snapshot.modes[i], false, &mode->MonitorVideoSignalInfo);
    }
    out->PreferredMonitorModeIdx = 0; // Modes[0] is the preferred mode
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtParseMonitorDescription2(const IDARG_IN_PARSEMONITORDESCRIPTION2* in, IDARG_OUT_PARSEMONITORDESCRIPTION* out) {
    out->MonitorModeBufferOutputCount = 0;
    out->PreferredMonitorModeIdx = NO_PREFERRED_MODE;
    std::shared_ptr<MonitorRecord> record = g_deviceState ? FindByDescription(g_deviceState, in->MonitorDescription) : nullptr;
    if (!record) return STATUS_INVALID_PARAMETER;
    ModeSnapshot snapshot;
    SnapshotModes(record.get(), &snapshot);

    out->MonitorModeBufferOutputCount = snapshot.count;
    if (in->MonitorModeBufferInputCount < snapshot.count) {
        return in->MonitorModeBufferInputCount > 0 ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
    }
    for (uint32_t i = 0; i < snapshot.count; ++i) {
        IDDCX_MONITOR_MODE2* mode = &in->pMonitorModes[i];
        ZeroMemory(mode, sizeof(*mode));
        mode->Size = sizeof(*mode);
        mode->Origin = IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR;
        FillSignalInfo(snapshot.modes[i], false, &mode->MonitorVideoSignalInfo);
        mode->BitsPerComponent = WireBits(snapshot.hdr);
    }
    out->PreferredMonitorModeIdx = 0;
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorGetDefaultModes(IDDCX_MONITOR, const IDARG_IN_GETDEFAULTDESCRIPTIONMODES* in,
                                   IDARG_OUT_GETDEFAULTDESCRIPTIONMODES* out) {
    // Only called for a monitor without a description. Every monitor of this
    // driver has an EDID, so this is a safe fallback and nothing more.
    static const UBD_VDD_MODE kDefault = {1920, 1080, 60000};
    out->DefaultMonitorModeBufferOutputCount = 1;
    out->PreferredMonitorModeIdx = 0;
    if (in->DefaultMonitorModeBufferInputCount == 0) return STATUS_SUCCESS;
    IDDCX_MONITOR_MODE* mode = &in->pDefaultMonitorModes[0];
    ZeroMemory(mode, sizeof(*mode));
    mode->Size = sizeof(*mode);
    mode->Origin = IDDCX_MONITOR_MODE_ORIGIN_DRIVER;
    FillSignalInfo(kDefault, false, &mode->MonitorVideoSignalInfo);
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorQueryTargetModes(IDDCX_MONITOR monitor, const IDARG_IN_QUERYTARGETMODES* in,
                                    IDARG_OUT_QUERYTARGETMODES* out) {
    out->TargetModeBufferOutputCount = 0;
    std::shared_ptr<MonitorRecord> record = RecordOf(monitor);
    if (!record) return STATUS_INVALID_PARAMETER;
    ModeSnapshot snapshot;
    SnapshotModes(record.get(), &snapshot);

    out->TargetModeBufferOutputCount = snapshot.count;
    if (in->TargetModeBufferInputCount >= snapshot.count) {
        for (uint32_t i = 0; i < snapshot.count; ++i) {
            IDDCX_TARGET_MODE* mode = &in->pTargetModes[i];
            ZeroMemory(mode, sizeof(*mode));
            mode->Size = sizeof(*mode);
            FillSignalInfo(snapshot.modes[i], true, &mode->TargetVideoSignalInfo.targetVideoSignalInfo);
        }
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorQueryTargetModes2(IDDCX_MONITOR monitor, const IDARG_IN_QUERYTARGETMODES2* in,
                                     IDARG_OUT_QUERYTARGETMODES* out) {
    out->TargetModeBufferOutputCount = 0;
    std::shared_ptr<MonitorRecord> record = RecordOf(monitor);
    if (!record) return STATUS_INVALID_PARAMETER;
    ModeSnapshot snapshot;
    SnapshotModes(record.get(), &snapshot);

    out->TargetModeBufferOutputCount = snapshot.count;
    if (in->TargetModeBufferInputCount >= snapshot.count) {
        for (uint32_t i = 0; i < snapshot.count; ++i) {
            IDDCX_TARGET_MODE2* mode = &in->pTargetModes[i];
            ZeroMemory(mode, sizeof(*mode));
            mode->Size = sizeof(*mode);
            FillSignalInfo(snapshot.modes[i], true, &mode->TargetVideoSignalInfo.targetVideoSignalInfo);
            mode->BitsPerComponent = WireBits(snapshot.hdr);
        }
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtAdapterQueryTargetInfo(IDDCX_ADAPTER, IDARG_IN_QUERYTARGET_INFO*, IDARG_OUT_QUERYTARGET_INFO* out) {
    // Asked once per connector before any monitor exists, so every connector
    // is HDR capable; whether a monitor is HDR is decided by its EDID and the
    // bits per component of its modes.
    ZeroMemory(out, sizeof(*out));
    out->TargetCaps = IDDCX_TARGET_CAPS_HIGH_COLOR_SPACE | IDDCX_TARGET_CAPS_WIDE_COLOR_SPACE;
    out->DitheringSupport.Rgb = IDDCX_BITS_PER_COMPONENT_10;
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorSetDefaultHdrMetadata(IDDCX_MONITOR, const IDARG_IN_MONITOR_SET_DEFAULT_HDR_METADATA*) {
    // There is no physical panel to forward the metadata to.
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorSetGammaRamp(IDDCX_MONITOR, const IDARG_IN_SET_GAMMARAMP*) {
    // Registered only for an HDR adapter, where IddCx requires it. The colour
    // transform is not applied to the frames (see README, "HDR").
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorAssignSwapChain(IDDCX_MONITOR monitor, const IDARG_IN_SETSWAPCHAIN* args) {
    std::shared_ptr<MonitorRecord> record = RecordOf(monitor);
    MonitorContext* context = GetMonitorContext(monitor);
    if (!record || !context || !context->state) {
        WdfObjectDelete(args->hSwapChain);
        return STATUS_SUCCESS;
    }
    DeviceState* state = context->state;
    uint32_t configFlags = 0;
    {
        SharedLock lock(&state->stateLock);
        configFlags = state->config.Flags;
    }

    SwapChainOptions options;
    options.slot = record->slot;
    options.useBuffer2 = state->hdrActive;
    options.frameExport = (configFlags & UBD_VDD_CONFIG_FRAME_EXPORT) != 0;

    bool started = false;
    HANDLE cursorEvent = nullptr;
    {
        ExclusiveLock lock(&record->lock);
        record->processor.reset(); // stop the thread of the previous swap chain first
        record->frames.store(0, std::memory_order_relaxed);
        record->renderAdapterLuid = args->RenderAdapterLuid;
        record->processor = SwapChainProcessor::Create(args->hSwapChain, args->RenderAdapterLuid,
                                                       args->hNextSurfaceAvailable, options, &record->frames);
        started = record->processor != nullptr;
        if (started && (configFlags & UBD_VDD_CONFIG_HARDWARE_CURSOR) != 0) {
            if (!record->cursorEvent) record->cursorEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
            cursorEvent = record->cursorEvent;
        }
    }
    if (!started) {
        // Deleting the swap chain makes the OS create a new one and try again.
        WdfObjectDelete(args->hSwapChain);
        return STATUS_SUCCESS;
    }

    if (cursorEvent) {
        // Declare a hardware cursor: Windows then keeps the pointer out of
        // the desktop image and reports its shape and position separately
        // (desktop duplication hands them to the host, which draws or
        // forwards the cursor itself). The driver does not need the data.
        IDARG_IN_SETUP_HWCURSOR cursor = {};
        cursor.CursorInfo.Size = sizeof(cursor.CursorInfo);
        cursor.CursorInfo.ColorXorCursorSupport = IDDCX_XOR_CURSOR_SUPPORT_FULL;
        cursor.CursorInfo.AlphaCursorSupport = TRUE;
        cursor.CursorInfo.MaxX = 256;
        cursor.CursorInfo.MaxY = 256;
        cursor.hNewCursorDataAvailable = cursorEvent;
        const NTSTATUS status = IddCxMonitorSetupHardwareCursor(monitor, &cursor);
        if (!NT_SUCCESS(status)) Log(LogLevel::Warning, "slot %u: hardware cursor setup failed (0x%08lx)", record->slot, status);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtMonitorUnassignSwapChain(IDDCX_MONITOR monitor) {
    std::shared_ptr<MonitorRecord> record = RecordOf(monitor);
    if (!record) return STATUS_SUCCESS;
    std::unique_ptr<SwapChainProcessor> processor;
    {
        ExclusiveLock lock(&record->lock);
        processor = std::move(record->processor);
    }
    processor.reset(); // waits for the thread, which deletes the swap chain
    return STATUS_SUCCESS;
}

// ---- IOCTL dispatch -------------------------------------------------------------------------------------

NTSTATUS CopyMonitorInfoOut(DeviceState* state, WDFREQUEST request, size_t outputLength,
                            const std::shared_ptr<MonitorRecord>& record, size_t* written) {
    *written = 0;
    if (outputLength == 0 || !record) return STATUS_SUCCESS; // the output is optional
    void* buffer = nullptr;
    const NTSTATUS status = WdfRequestRetrieveOutputBuffer(request, sizeof(UBD_VDD_MONITOR_INFO), &buffer, nullptr);
    if (!NT_SUCCESS(status)) return STATUS_BUFFER_TOO_SMALL;
    UBD_VDD_MONITOR_INFO info;
    FillMonitorInfo(state, record, &info);
    memcpy(buffer, &info, sizeof(info));
    *written = sizeof(info);
    return STATUS_SUCCESS;
}

// Returns the input buffer, or nullptr with length 0 when there is none.
const void* InputBuffer(WDFREQUEST request, size_t inputLength, size_t* length) {
    *length = 0;
    if (inputLength == 0) return nullptr;
    void* buffer = nullptr;
    size_t actual = 0;
    if (!NT_SUCCESS(WdfRequestRetrieveInputBuffer(request, 1, &buffer, &actual))) return nullptr;
    *length = actual;
    return buffer;
}

_Use_decl_annotations_
VOID EvtDeviceIoControl(WDFDEVICE device, WDFREQUEST request, size_t outputLength, size_t inputLength, ULONG code) {
    DeviceState* state = GetDeviceContext(device)->state;
    NTSTATUS status = STATUS_INVALID_DEVICE_REQUEST;
    size_t written = 0;
    size_t inLength = 0;
    const void* in = InputBuffer(request, inputLength, &inLength);

    ControlLock control(state);
    switch (code) {
    case IOCTL_UBD_VDD_GET_VERSION: {
        void* buffer = nullptr;
        status = WdfRequestRetrieveOutputBuffer(request, sizeof(UBD_VDD_VERSION_INFO), &buffer, nullptr);
        if (!NT_SUCCESS(status)) { status = STATUS_BUFFER_TOO_SMALL; break; }
        UBD_VDD_VERSION_INFO v = {};
        v.Size = sizeof(v);
        v.ProtocolVersion = UBD_VDD_PROTOCOL_VERSION;
        v.DriverVersion = UBD_VDD_DRIVER_VERSION;
        v.IddCxVersion = state->iddCxVersion;
        v.Capabilities = UBD_VDD_CAP_MULTI_MONITOR | UBD_VDD_CAP_RUNTIME_MODES | UBD_VDD_CAP_PERSISTENCE |
                         UBD_VDD_CAP_HARDWARE_CURSOR | UBD_VDD_CAP_FRAME_EXPORT;
        if (state->hdrAvailable) v.Capabilities |= UBD_VDD_CAP_HDR_AVAILABLE;
        if (state->hdrActive) v.Capabilities |= UBD_VDD_CAP_HDR_ACTIVE;
        v.HardMaxMonitors = UBD_VDD_HARD_MAX_MONITORS;
        v.MaxModesPerMonitor = UBD_VDD_MAX_MODES;
        v.MinLongSide = UBD_VDD_MIN_LONG_SIDE;
        v.MinShortSide = UBD_VDD_MIN_SHORT_SIDE;
        v.MaxDimension = UBD_VDD_MAX_DIMENSION;
        v.MaxPixels = UBD_VDD_MAX_PIXELS;
        v.MinRefreshMilliHz = UBD_VDD_MIN_REFRESH_MHZ;
        v.MaxRefreshMilliHz = UBD_VDD_MAX_REFRESH_MHZ;
        {
            SharedLock lock(&state->stateLock);
            v.ConfigFlags = state->config.Flags;
            v.MaxMonitors = state->config.MaxMonitors;
            v.MonitorCount = static_cast<uint32_t>(state->monitors.size());
            v.AdapterReady = state->adapterReady ? 1 : 0;
        }
        memcpy(buffer, &v, sizeof(v));
        written = sizeof(v);
        status = STATUS_SUCCESS;
        break;
    }
    case IOCTL_UBD_VDD_LIST_MONITORS: {
        void* buffer = nullptr;
        size_t capacity = 0;
        status = WdfRequestRetrieveOutputBuffer(request, sizeof(UBD_VDD_MONITOR_LIST_HEADER), &buffer, &capacity);
        if (!NT_SUCCESS(status)) { status = STATUS_BUFFER_TOO_SMALL; break; }
        std::vector<std::shared_ptr<MonitorRecord>> records;
        {
            SharedLock lock(&state->stateLock);
            records = state->monitors;
        }
        UBD_VDD_MONITOR_LIST_HEADER header = {};
        header.Size = sizeof(header);
        header.TotalCount = static_cast<uint32_t>(records.size());
        header.InfoSize = sizeof(UBD_VDD_MONITOR_INFO);
        uint8_t* cursor = static_cast<uint8_t*>(buffer) + sizeof(header);
        size_t room = capacity - sizeof(header);
        for (const auto& record : records) {
            if (room < sizeof(UBD_VDD_MONITOR_INFO)) break;
            UBD_VDD_MONITOR_INFO info;
            FillMonitorInfo(state, record, &info);
            memcpy(cursor, &info, sizeof(info));
            cursor += sizeof(info);
            room -= sizeof(info);
            ++header.Count;
        }
        memcpy(buffer, &header, sizeof(header));
        written = sizeof(header) + static_cast<size_t>(header.Count) * sizeof(UBD_VDD_MONITOR_INFO);
        status = STATUS_SUCCESS; // TotalCount > Count tells the caller to retry with a larger buffer
        break;
    }
    case IOCTL_UBD_VDD_ADD_MONITOR: {
        UBD_VDD_ADD_MONITOR spec;
        const Check check = ValidateAddMonitor(in, inLength, &spec);
        if (check != Check::Ok) {
            Log(LogLevel::Warning, "add monitor rejected: %s", CheckName(check));
            status = StatusFromCheck(check);
            break;
        }
        std::shared_ptr<MonitorRecord> record;
        status = AddMonitor(state, spec, UBD_VDD_HARD_MAX_MONITORS, true, &record);
        if (!NT_SUCCESS(status)) break;
        SaveMonitors(state);
        status = CopyMonitorInfoOut(state, request, outputLength, record, &written);
        break;
    }
    case IOCTL_UBD_VDD_UPDATE_MODES: {
        UBD_VDD_UPDATE_MODES update;
        const Check check = ValidateUpdateModes(in, inLength, &update);
        if (check != Check::Ok) {
            Log(LogLevel::Warning, "update modes rejected: %s", CheckName(check));
            status = StatusFromCheck(check);
            break;
        }
        std::shared_ptr<MonitorRecord> record;
        status = UpdateModes(state, update, &record);
        if (status == STATUS_NOT_FOUND) break;
        SaveMonitors(state); // the new list is stored even if the re-plug failed
        if (!NT_SUCCESS(status)) break;
        status = CopyMonitorInfoOut(state, request, outputLength, record, &written);
        break;
    }
    case IOCTL_UBD_VDD_REMOVE_MONITOR: {
        UBD_VDD_REMOVE_MONITOR remove;
        const Check check = ValidateRemoveMonitor(in, inLength, &remove);
        if (check != Check::Ok) { status = StatusFromCheck(check); break; }
        status = RemoveMonitor(state, remove.DeviceId);
        if (NT_SUCCESS(status)) SaveMonitors(state);
        break;
    }
    case IOCTL_UBD_VDD_REMOVE_ALL: {
        if (inLength != 0) { status = STATUS_INVALID_PARAMETER; break; }
        RemoveAllMonitors(state);
        SaveMonitors(state);
        status = STATUS_SUCCESS;
        break;
    }
    case IOCTL_UBD_VDD_GET_CONFIG:
    case IOCTL_UBD_VDD_SET_CONFIG: {
        if (code == IOCTL_UBD_VDD_SET_CONFIG) {
            UBD_VDD_CONFIG config;
            const Check check = ValidateConfig(in, inLength, &config);
            if (check != Check::Ok) {
                Log(LogLevel::Warning, "set config rejected: %s", CheckName(check));
                status = StatusFromCheck(check);
                break;
            }
            {
                ExclusiveLock lock(&state->stateLock);
                state->config = config;
            }
            SaveConfig(state);
            SaveMonitors(state); // writes or clears the stored monitors to match the PERSIST flag
            status = STATUS_SUCCESS;
            if (outputLength == 0) break;
        }
        void* buffer = nullptr;
        status = WdfRequestRetrieveOutputBuffer(request, sizeof(UBD_VDD_CONFIG), &buffer, nullptr);
        if (!NT_SUCCESS(status)) { status = STATUS_BUFFER_TOO_SMALL; break; }
        UBD_VDD_CONFIG config;
        {
            SharedLock lock(&state->stateLock);
            config = state->config;
        }
        // HDR is fixed when the adapter starts; the other flags apply to the
        // next swap chain.
        config.EffectiveFlags = (config.Flags & ~UBD_VDD_CONFIG_HDR) | (state->hdrActive ? UBD_VDD_CONFIG_HDR : 0);
        memcpy(buffer, &config, sizeof(config));
        written = sizeof(config);
        status = STATUS_SUCCESS;
        break;
    }
    default:
        status = STATUS_INVALID_DEVICE_REQUEST;
        break;
    }
    WdfRequestCompleteWithInformation(request, status, written);
}

// ---- device callbacks ----------------------------------------------------------------------------------------

EVT_WDF_DEVICE_D0_ENTRY EvtDeviceD0Entry;
EVT_WDF_DEVICE_D0_EXIT EvtDeviceD0Exit;
EVT_WDF_DRIVER_DEVICE_ADD EvtDeviceAdd;
EVT_WDF_OBJECT_CONTEXT_CLEANUP EvtDeviceCleanup;
EVT_WDF_OBJECT_CONTEXT_CLEANUP EvtDriverCleanup;

_Use_decl_annotations_
NTSTATUS EvtDeviceD0Entry(WDFDEVICE device, WDF_POWER_DEVICE_STATE) {
    DeviceState* state = GetDeviceContext(device)->state;
    ControlLock control(state);

    IDDCX_ENDPOINT_VERSION version = {};
    version.Size = sizeof(version);
    version.MajorVer = UBD_VDD_DRIVER_VERSION_MAJOR;
    version.MinorVer = UBD_VDD_DRIVER_VERSION_MINOR;
    version.Build = UBD_VDD_DRIVER_VERSION_PATCH;

    IDDCX_ADAPTER_CAPS caps = {};
    caps.Size = sizeof(caps);
    caps.Flags = state->hdrActive ? IDDCX_ADAPTER_FLAGS_CAN_PROCESS_FP16 : IDDCX_ADAPTER_FLAGS_NONE;
    // Connector indices must be below this and must not change across
    // reboots, so the adapter always exposes every slot; the configurable
    // limit is enforced when a monitor is added.
    caps.MaxMonitorsSupported = UBD_VDD_HARD_MAX_MONITORS;
    caps.EndPointDiagnostics.Size = sizeof(caps.EndPointDiagnostics);
    caps.EndPointDiagnostics.GammaSupport = IDDCX_FEATURE_IMPLEMENTATION_NONE;
    caps.EndPointDiagnostics.TransmissionType = IDDCX_TRANSMISSION_TYPE_NETWORK_OTHER;
    caps.EndPointDiagnostics.pEndPointFriendlyName = L"UberDisplay Virtual Display";
    caps.EndPointDiagnostics.pEndPointManufacturerName = L"UberDisplay";
    caps.EndPointDiagnostics.pEndPointModelName = L"UberDisplay VDD";
    caps.EndPointDiagnostics.pFirmwareVersion = &version;
    caps.EndPointDiagnostics.pHardwareVersion = &version;

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, AdapterContext);

    IDARG_IN_ADAPTER_INIT init = {};
    init.WdfDevice = device;
    init.pCaps = &caps;
    init.ObjectAttributes = &attributes;
    IDARG_OUT_ADAPTER_INIT out = {};
    const NTSTATUS status = IddCxAdapterInitAsync(&init, &out);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "IddCxAdapterInitAsync failed (0x%08lx)", status);
        return status;
    }
    GetAdapterContext(out.AdapterObject)->state = state;
    {
        ExclusiveLock lock(&state->stateLock);
        state->adapter = out.AdapterObject;
        state->adapterReady = false; // set by EvtAdapterInitFinished
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS EvtDeviceD0Exit(WDFDEVICE device, WDF_POWER_DEVICE_STATE) {
    DeviceState* state = GetDeviceContext(device)->state;
    ControlLock control(state);
    ForgetAdapter(state);
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
VOID EvtDeviceCleanup(WDFOBJECT object) {
    DeviceContext* context = GetDeviceContext(object);
    if (!context || !context->state) return;
    DeviceState* state = context->state;
    {
        ControlLock control(state);
        ForgetAdapter(state);
    }
    if (g_deviceState == state) g_deviceState = nullptr;
    context->state = nullptr;
    delete state;
}

_Use_decl_annotations_
NTSTATUS EvtDeviceAdd(WDFDRIVER, PWDFDEVICE_INIT init) {
    // Configuration is needed before the device exists: whether the HDR
    // callbacks are registered is fixed by IddCxDeviceInitConfig.
    UBD_VDD_CONFIG config = DefaultConfig();
    {
        WDFKEY key = nullptr;
        if (NT_SUCCESS(WdfFdoInitOpenRegistryKey(init, PLUGPLAY_REGKEY_DEVICE | WDF_REGKEY_DEVICE_SUBKEY, KEY_READ,
                                                 WDF_NO_OBJECT_ATTRIBUTES, &key))) {
            LoadConfigFromKey(key, &config);
            WdfRegistryClose(key);
        }
    }

    // The HDR DDIs exist from IddCx 1.10. On an older IddCx the driver runs
    // as an SDR-only 1.4 driver.
    const bool hdrAvailable = IDD_IS_FUNCTION_AVAILABLE(IddCxSwapChainReleaseAndAcquireBuffer2) &&
                              IDD_IS_FUNCTION_AVAILABLE(IddCxMonitorUpdateModes2) &&
                              IDD_IS_FIELD_AVAILABLE(IDD_CX_CLIENT_CONFIG, EvtIddCxMonitorQueryTargetModes2);
    const bool hdrActive = hdrAvailable && (config.Flags & UBD_VDD_CONFIG_HDR) != 0;

    WDF_PNPPOWER_EVENT_CALLBACKS power;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&power);
    power.EvtDeviceD0Entry = EvtDeviceD0Entry;
    power.EvtDeviceD0Exit = EvtDeviceD0Exit;
    WdfDeviceInitSetPnpPowerEventCallbacks(init, &power);

    IDD_CX_CLIENT_CONFIG client;
    IDD_CX_CLIENT_CONFIG_INIT(&client);
    client.EvtIddCxDeviceIoControl = EvtDeviceIoControl;
    client.EvtIddCxAdapterInitFinished = EvtAdapterInitFinished;
    client.EvtIddCxParseMonitorDescription = EvtParseMonitorDescription;
    client.EvtIddCxMonitorGetDefaultDescriptionModes = EvtMonitorGetDefaultModes;
    client.EvtIddCxMonitorQueryTargetModes = EvtMonitorQueryTargetModes;
    client.EvtIddCxAdapterCommitModes = EvtAdapterCommitModes;
    client.EvtIddCxMonitorAssignSwapChain = EvtMonitorAssignSwapChain;
    client.EvtIddCxMonitorUnassignSwapChain = EvtMonitorUnassignSwapChain;
    if (hdrActive) {
        // An adapter that reports CAN_PROCESS_FP16 must provide all of these.
        client.EvtIddCxAdapterQueryTargetInfo = EvtAdapterQueryTargetInfo;
        client.EvtIddCxParseMonitorDescription2 = EvtParseMonitorDescription2;
        client.EvtIddCxMonitorQueryTargetModes2 = EvtMonitorQueryTargetModes2;
        client.EvtIddCxAdapterCommitModes2 = EvtAdapterCommitModes2;
        client.EvtIddCxMonitorSetDefaultHdrMetaData = EvtMonitorSetDefaultHdrMetadata;
        client.EvtIddCxMonitorSetGammaRamp = EvtMonitorSetGammaRamp;
    }
    NTSTATUS status = IddCxDeviceInitConfig(init, &client);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "IddCxDeviceInitConfig failed (0x%08lx)", status);
        return status;
    }

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, DeviceContext);
    attributes.EvtCleanupCallback = EvtDeviceCleanup;
    WDFDEVICE device = nullptr;
    status = WdfDeviceCreate(&init, &attributes, &device);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "WdfDeviceCreate failed (0x%08lx)", status);
        return status;
    }

    DeviceState* state = new (std::nothrow) DeviceState();
    if (!state) return STATUS_INSUFFICIENT_RESOURCES;
    GetDeviceContext(device)->state = state; // freed by EvtDeviceCleanup from here on
    state->device = device;
    state->config = config;
    state->hdrAvailable = hdrAvailable;
    state->hdrActive = hdrActive;
    g_deviceState = state;

    status = IddCxDeviceInitialize(device);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "IddCxDeviceInitialize failed (0x%08lx)", status);
        return status;
    }

    IDARG_OUT_GETVERSION version = {};
    if (NT_SUCCESS(IddCxGetVersion(&version))) state->iddCxVersion = version.IddCxVersion;

    status = WdfDeviceCreateDeviceInterface(device, &GUID_DEVINTERFACE_UBERDISPLAY_VDD, nullptr);
    if (!NT_SUCCESS(status)) {
        Log(LogLevel::Error, "WdfDeviceCreateDeviceInterface failed (0x%08lx)", status);
        return status;
    }

    // Monitors saved by an earlier session wait in the list until the
    // adapter has started (EvtAdapterInitFinished plugs them in).
    if (config.Flags & UBD_VDD_CONFIG_PERSIST) {
        WDFKEY key = nullptr;
        if (NT_SUCCESS(OpenDeviceKey(device, KEY_READ, &key))) {
            std::unique_ptr<uint8_t[]> blob(new (std::nothrow) uint8_t[kPersistMaxSize]);
            std::unique_ptr<PersistRecord[]> records(new (std::nothrow) PersistRecord[UBD_VDD_HARD_MAX_MONITORS]);
            if (blob && records) {
                const size_t length = LoadBinary(key, kMonitorsValue, blob.get(), kPersistMaxSize);
                uint32_t count = 0;
                if (length && DecodePersist(blob.get(), length, records.get(), &count)) {
                    ControlLock control(state);
                    for (uint32_t i = 0; i < count; ++i) {
                        // Stored monitors are restored even above a lowered limit.
                        AddMonitor(state, records[i].Monitor, records[i].Slot, false, nullptr);
                    }
                    Log(LogLevel::Info, "restored %u stored monitor(s)", count);
                } else if (length) {
                    Log(LogLevel::Warning, "stored monitor list is damaged and was ignored");
                }
            }
            WdfRegistryClose(key);
        }
    }

    Log(LogLevel::Info, "device added: driver 0.26.1, IddCx 0x%lx, HDR %s", state->iddCxVersion,
        hdrActive ? "on" : (hdrAvailable ? "available, off" : "not available"));
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
VOID EvtDriverCleanup(WDFOBJECT) { LogShutdown(); }

} // namespace
} // namespace ubd

extern "C" DRIVER_INITIALIZE DriverEntry;

_Use_decl_annotations_
extern "C" NTSTATUS DriverEntry(PDRIVER_OBJECT driverObject, PUNICODE_STRING registryPath) {
    ubd::LogInit();

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT(&attributes);
    attributes.EvtCleanupCallback = ubd::EvtDriverCleanup;

    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, ubd::EvtDeviceAdd);
    const NTSTATUS status = WdfDriverCreate(driverObject, registryPath, &attributes, &config, WDF_NO_HANDLE);
    if (!NT_SUCCESS(status)) ubd::LogShutdown();
    return status;
}
