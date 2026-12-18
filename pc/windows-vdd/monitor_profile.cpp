// Owned UberDisplay IddCx ABI starter. No DriverEntry, device creation, or package.
#define NOMINMAX
#include <windows.h>
#include <bugcodes.h>
#include <wudfwdm.h>
#include <wdf.h>
#include <iddcx.h>
#include <array>
#include <cstddef>
#include <cstdint>

namespace uberdisplay::vdd {
using Edid = std::array<std::uint8_t, 128>;
constexpr bool valid_sdr_edid_envelope(const Edid& edid) noexcept {
    constexpr std::array<std::uint8_t, 8> header = {0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0};
    for (std::size_t i = 0; i < header.size(); ++i) {
        if (edid[i] != header[i]) return false;
    }
    // Require EDID 1.4, digital input, and no extension blocks in this SDR-only profile.
    if (edid[18] != 1 || edid[19] != 4 || !(edid[20] & 0x80) || edid[126] != 0) return false;
    unsigned checksum = 0;
    for (const auto byte : edid) checksum += byte;
    return (checksum & 0xff) == 0;
}

extern "C" bool UberDisplayBuildSdrDescriptor(Edid& edid, const GUID& container,
                             UINT connector_index, IDDCX_MONITOR_INFO& info) noexcept {
    info = {};
    if (!valid_sdr_edid_envelope(edid) || IsEqualGUID(container, GUID{})) return false;
    info.Size = sizeof(info);
    info.MonitorType = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED;
    info.ConnectorIndex = connector_index;
    info.MonitorDescription.Size = sizeof(info.MonitorDescription);
    info.MonitorDescription.Type = IDDCX_MONITOR_DESCRIPTION_TYPE_EDID;
    info.MonitorDescription.DataSize = static_cast<UINT>(edid.size());
    // Caller owns the validated buffer and keeps it alive through monitor creation.
    info.MonitorDescription.pData = edid.data();
    info.MonitorContainerId = container;
    return true;
}

constexpr Edid header_fixture() {
    Edid edid{};
    for (std::size_t i = 1; i < 7; ++i) edid[i] = 0xff;
    edid[18] = 1;
    edid[19] = 4;
    edid[20] = 0x80;
    edid[127] = 0x81;
    return edid;
}
static_assert(valid_sdr_edid_envelope(header_fixture()));
static_assert(!valid_sdr_edid_envelope(Edid{}));
static_assert(!valid_sdr_edid_envelope([] { auto e = header_fixture(); e[126] = 1; --e[127]; return e; }()));
static_assert(!valid_sdr_edid_envelope([] { auto e = header_fixture(); ++e[127]; return e; }()));
} // namespace uberdisplay::vdd
