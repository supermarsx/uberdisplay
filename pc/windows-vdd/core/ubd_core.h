// ubd_core.h
//
// The pure parts of the UberDisplay virtual display driver: identity
// derivation, video timing, EDID generation, mode-list building, IOCTL input
// validation and the persisted-monitor blob. Nothing here touches the WDK,
// IddCx, Direct3D or the registry, so the same code is linked into the driver
// and into the user-mode unit test executable (tests/core_tests.cpp).
#pragma once

#include <cstddef>
#include <cstdint>

#include "../include/uberdisplay_vdd_ioctl.h"

namespace ubd {

// ---- result codes of the validators (mapped to NTSTATUS by the driver) ----
enum class Check : uint32_t {
    Ok = 0,
    BadSize,        // buffer length or Size member wrong
    BadFlags,       // unknown flag bit or non-zero reserved member
    BadDeviceId,    // empty, unterminated, bad character or dirty padding
    BadName,        // unterminated, control character or dirty padding
    BadModeCount,   // 0 or more than UBD_VDD_MAX_MODES
    BadMode,        // a mode outside the supported range
    BadLuminance,   // HDR luminance outside the supported range
    BadLimit,       // MaxMonitors outside 1..UBD_VDD_HARD_MAX_MONITORS
};
const char* CheckName(Check c);

// ---- device id / name ---------------------------------------------------
// A device id is 1..63 bytes of [A-Za-z0-9._:@+#-]; the rest of the 64-byte
// field must be NUL. Ids compare without regard to ASCII case.
Check ValidateDeviceId(const char field[UBD_VDD_MAX_DEVICE_ID]);
bool DeviceIdEquals(const char a[UBD_VDD_MAX_DEVICE_ID], const char b[UBD_VDD_MAX_DEVICE_ID]);
// A name is 0..31 bytes without control characters, NUL padded.
Check ValidateName(const char field[UBD_VDD_MAX_NAME]);

// ---- modes --------------------------------------------------------------
bool IsModeSupported(const UBD_VDD_MODE& m);
bool ModeEquals(const UBD_VDD_MODE& a, const UBD_VDD_MODE& b);
// Validates count and every mode, then writes the list without duplicates
// (first occurrence wins, order kept) to out[UBD_VDD_MAX_MODES].
Check NormalizeModes(const UBD_VDD_MODE* in, uint32_t count, UBD_VDD_MODE* out, uint32_t* outCount);
// The list reported to Windows: the client's modes, then (with
// UBD_VDD_MONITOR_STANDARD_MODES) common sizes that fit inside the preferred
// mode, in the preferred mode's orientation, at 60 Hz and at the preferred
// refresh rate. Never more than UBD_VDD_MAX_TARGET_MODES; returns the count.
uint32_t BuildTargetModes(const UBD_VDD_MODE* modes, uint32_t count, uint32_t monitorFlags,
                          UBD_VDD_MODE out[UBD_VDD_MAX_TARGET_MODES]);
// True when every mode of `subset` is in `set`.
bool ModesAreSubset(const UBD_VDD_MODE* subset, uint32_t subsetCount, const UBD_VDD_MODE* set, uint32_t setCount);

// ---- IOCTL input validation ----------------------------------------------
// Each takes the raw input buffer and its length, and on Check::Ok writes a
// normalized copy (modes de-duplicated, defaults applied, unused mode slots
// zeroed).
Check ValidateAddMonitor(const void* buffer, size_t length, UBD_VDD_ADD_MONITOR* out);
Check ValidateUpdateModes(const void* buffer, size_t length, UBD_VDD_UPDATE_MODES* out);
Check ValidateRemoveMonitor(const void* buffer, size_t length, UBD_VDD_REMOVE_MONITOR* out);
Check ValidateConfig(const void* buffer, size_t length, UBD_VDD_CONFIG* out);

// ---- identity -------------------------------------------------------------
struct Identity {
    uint8_t  containerId[16]; // GUID bytes (version 8, RFC 4122 variant)
    uint32_t edidSerial;      // never 0
    char     serialText[14];  // "UD" + 10 hex digits, for the EDID serial string
    uint32_t preferredSlot;   // 0..UBD_VDD_HARD_MAX_MONITORS-1
};
// Deterministic, case-insensitive in the device id. Same id, same identity,
// on every machine and across reboots.
Identity DeriveIdentity(const char deviceId[UBD_VDD_MAX_DEVICE_ID]);
// Picks the connector slot: the preferred one if free, else the next free one
// (wrapping). `usedMask` has bit n set when slot n is taken. Returns
// UBD_VDD_HARD_MAX_MONITORS when all slots are taken.
uint32_t ChooseSlot(uint32_t preferredSlot, uint32_t usedMask);

// ---- timing ---------------------------------------------------------------
struct Timing {
    uint32_t hActive, hFront, hSync, hBack, hTotal;
    uint32_t vActive, vFront, vSync, vBack, vTotal;
    uint64_t pixelClockHz;
    uint32_t refreshMilliHz;
};
// Reduced-blanking timing (CVT-RB v2 style: 80 pixel horizontal blank, 460 us
// minimum vertical blank). Defined for every supported mode.
Timing ComputeTiming(const UBD_VDD_MODE& m);
// True when the timing fits an 18-byte EDID detailed timing descriptor.
bool TimingFitsDtd(const Timing& t);

struct Rational { uint32_t num, den; };
// num/den reduced, and scaled down if either does not fit 32 bits.
Rational MakeRational(uint64_t num, uint64_t den);

// ---- EDID -----------------------------------------------------------------
constexpr size_t kEdidBlock = 128;
constexpr size_t kEdidMaxSize = 3 * kEdidBlock;
constexpr uint16_t kEdidProductCode = 0x5644; // "VD"
// PNP id packed as in EDID bytes 8-9. "UBD" is not a registered PNP id; a
// production driver needs one from the UEFI Forum registry.
constexpr char kEdidManufacturer[4] = "UBD";

struct EdidParams {
    Identity identity;
    char name[UBD_VDD_MAX_NAME]; // sanitized to 13 ASCII characters in the EDID
    UBD_VDD_MODE preferred;
    bool hdr;
    uint32_t maxLuminanceNits;      // HDR static metadata
    uint32_t minLuminanceMilliNits;
};
// Writes a base block and, when needed, a CTA-861 extension (HDR static
// metadata + BT.2020 colorimetry) and/or a DisplayID 1.3 extension (Type I
// detailed timing for a preferred mode an EDID DTD cannot express). Returns
// the size: 128, 256 or 384. Every block has a correct checksum.
size_t BuildEdid(const EdidParams& p, uint8_t out[kEdidMaxSize]);
// The mode put into the base block's first detailed timing descriptor.
UBD_VDD_MODE EdidDtdMode(const UBD_VDD_MODE& preferred);
uint8_t EdidBlockChecksum(const uint8_t block[kEdidBlock]);
// Copies up to 13 printable ASCII characters of `name` to out (NUL
// terminated); other bytes become '?'. Empty input gives "UberDisplay".
void EdidName(const char* name, char out[14]);

// ---- persistence blob -----------------------------------------------------
// Layout: PersistHeader, then Count * PersistRecord. Stored as REG_BINARY.
constexpr uint32_t kPersistMagic = 0x50444255; // "UBDP"
constexpr uint32_t kPersistVersion = 1;
struct PersistHeader {
    uint32_t Magic;
    uint32_t Version;
    uint32_t Count;
    uint32_t Checksum; // FNV-1a 32 over the records
};
struct PersistRecord {
    uint32_t Slot;
    uint32_t Reserved;
    UBD_VDD_ADD_MONITOR Monitor;
};
constexpr size_t kPersistMaxSize = sizeof(PersistHeader) + UBD_VDD_HARD_MAX_MONITORS * sizeof(PersistRecord);
// Returns bytes written, 0 if `capacity` is too small or count too large.
size_t EncodePersist(const PersistRecord* records, uint32_t count, uint8_t* out, size_t capacity);
// Returns false if the blob is damaged. Records that fail validation, repeat
// a device id or a slot are skipped. `out` holds up to
// UBD_VDD_HARD_MAX_MONITORS records.
bool DecodePersist(const uint8_t* blob, size_t length, PersistRecord* out, uint32_t* outCount);

uint32_t Fnv1a32(const uint8_t* data, size_t length);
uint64_t Fnv1a64(const uint8_t* data, size_t length, uint64_t seed);

} // namespace ubd
