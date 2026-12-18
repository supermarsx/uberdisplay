/*
 * registry.c - persisted configuration under the service Parameters key.
 *
 * Values live under:
 *   HKLM\SYSTEM\CurrentControlSet\Services\uberdisplay_usbflt\Parameters
 * Enabled / AutoSwitchOnAttach / LogLevel / DefaultPreferredMode are REG_DWORD;
 * AllowListVids is REG_BINARY (a packed array of little-endian uint16 VIDs).
 */
#include "driver.h"

VOID
UdDefaultConfig(_Out_ UD_CONFIG* Config)
{
    RtlZeroMemory(Config, sizeof(*Config));
    Config->StructSize = sizeof(UD_CONFIG);
    Config->Enabled = 1;
    Config->AutoSwitchOnAttach = 0;      /* conservative: no auto-switch */
    Config->LogLevel = UD_LOG_ERROR;
    Config->DefaultPreferredMode = UD_PREFER_DEBUG_BRIDGE;
    Config->AllowListCount = 1;
    Config->AllowListVids[0] = AOA_VID_GOOGLE; /* 0x18D1 */
}

BOOLEAN
UdConfigValid(_In_ const UD_CONFIG* Config)
{
    if (Config->StructSize != sizeof(UD_CONFIG)) return FALSE;
    if (Config->Enabled > 1) return FALSE;
    if (Config->AutoSwitchOnAttach > 1) return FALSE;
    if (Config->LogLevel > UD_LOG_VERBOSE) return FALSE;
    if (Config->DefaultPreferredMode > UD_PREFER_ACCESSORY) return FALSE;
    if (Config->AllowListCount > UD_ALLOWLIST_MAX_VIDS) return FALSE;
    return TRUE;
}

static VOID
UdReadDword(_In_ WDFKEY Key, _In_ PCUNICODE_STRING Name,
            _Inout_ uint8_t* Dest, _In_ ULONG Max)
{
    ULONG v = 0;
    if (NT_SUCCESS(WdfRegistryQueryULong(Key, Name, &v)) && v <= Max) {
        *Dest = (uint8_t)v;
    }
}

NTSTATUS
UdLoadConfig(_In_ WDFDRIVER Driver, _Out_ UD_CONFIG* Config)
{
    NTSTATUS status;
    WDFKEY key;
    UNICODE_STRING nEnabled, nAuto, nLog, nPref, nAllow;

    RtlInitUnicodeString(&nEnabled, UD_REG_ENABLED);
    RtlInitUnicodeString(&nAuto, UD_REG_AUTOSWITCH);
    RtlInitUnicodeString(&nLog, UD_REG_LOGLEVEL);
    RtlInitUnicodeString(&nPref, UD_REG_DEFAULTPREF);
    RtlInitUnicodeString(&nAllow, UD_REG_ALLOWLIST);

    UdDefaultConfig(Config);

    status = WdfDriverOpenParametersRegistryKey(
        Driver, KEY_READ, WDF_NO_OBJECT_ATTRIBUTES, &key);
    if (!NT_SUCCESS(status)) {
        /* No Parameters key yet: defaults stand. */
        return STATUS_SUCCESS;
    }

    UdReadDword(key, &nEnabled, &Config->Enabled, 1);
    UdReadDword(key, &nAuto, &Config->AutoSwitchOnAttach, 1);
    UdReadDword(key, &nLog, &Config->LogLevel, UD_LOG_VERBOSE);
    UdReadDword(key, &nPref, &Config->DefaultPreferredMode, UD_PREFER_ACCESSORY);

    /* Allow-list as REG_BINARY of uint16. */
    {
        WDFMEMORY mem = NULL;
        if (NT_SUCCESS(WdfRegistryQueryMemory(key, &nAllow, NonPagedPoolNx,
                                              WDF_NO_OBJECT_ATTRIBUTES,
                                              &mem, NULL)) && mem != NULL) {
            size_t bytes = 0;
            PVOID buf = WdfMemoryGetBuffer(mem, &bytes);
            ULONG n = (ULONG)(bytes / sizeof(uint16_t));
            if (n > UD_ALLOWLIST_MAX_VIDS) n = UD_ALLOWLIST_MAX_VIDS;
            if (buf != NULL && n > 0) {
                RtlCopyMemory(Config->AllowListVids, buf, n * sizeof(uint16_t));
                Config->AllowListCount = (uint16_t)n;
            }
            WdfObjectDelete(mem);
        }
    }

    WdfRegistryClose(key);
    if (!UdConfigValid(Config)) {
        UdDefaultConfig(Config);
    }
    return STATUS_SUCCESS;
}

NTSTATUS
UdSaveConfig(_In_ WDFDRIVER Driver, _In_ const UD_CONFIG* Config)
{
    NTSTATUS status;
    WDFKEY key;
    UNICODE_STRING nEnabled, nAuto, nLog, nPref, nAllow;
    ULONG count;

    RtlInitUnicodeString(&nEnabled, UD_REG_ENABLED);
    RtlInitUnicodeString(&nAuto, UD_REG_AUTOSWITCH);
    RtlInitUnicodeString(&nLog, UD_REG_LOGLEVEL);
    RtlInitUnicodeString(&nPref, UD_REG_DEFAULTPREF);
    RtlInitUnicodeString(&nAllow, UD_REG_ALLOWLIST);

    if (!UdConfigValid(Config)) {
        return STATUS_INVALID_PARAMETER;
    }

    status = WdfDriverOpenParametersRegistryKey(
        Driver, KEY_SET_VALUE, WDF_NO_OBJECT_ATTRIBUTES, &key);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    (void)WdfRegistryAssignULong(key, &nEnabled, Config->Enabled);
    (void)WdfRegistryAssignULong(key, &nAuto, Config->AutoSwitchOnAttach);
    (void)WdfRegistryAssignULong(key, &nLog, Config->LogLevel);
    (void)WdfRegistryAssignULong(key, &nPref, Config->DefaultPreferredMode);

    count = Config->AllowListCount;
    if (count > UD_ALLOWLIST_MAX_VIDS) count = UD_ALLOWLIST_MAX_VIDS;
    (void)WdfRegistryAssignValue(key, &nAllow, REG_BINARY,
                                 count * sizeof(uint16_t),
                                 (PVOID)Config->AllowListVids);

    WdfRegistryClose(key);
    return STATUS_SUCCESS;
}
