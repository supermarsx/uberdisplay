// ubd_core.cpp - see ubd_core.h. No WDK / Windows dependencies.
#include "ubd_core.h"

#include <cmath>
#include <cstdio>
#include <cstring>

namespace ubd {

static_assert(sizeof(UBD_VDD_MODE) == 12, "UBD_VDD_MODE layout");
static_assert(sizeof(UBD_VDD_VERSION_INFO) == 80, "UBD_VDD_VERSION_INFO layout");
static_assert(sizeof(UBD_VDD_ADD_MONITOR) == 888, "UBD_VDD_ADD_MONITOR layout");
static_assert(sizeof(UBD_VDD_UPDATE_MODES) == 848, "UBD_VDD_UPDATE_MODES layout");
static_assert(sizeof(UBD_VDD_REMOVE_MONITOR) == 72, "UBD_VDD_REMOVE_MONITOR layout");
static_assert(sizeof(UBD_VDD_MONITOR_INFO) == 944, "UBD_VDD_MONITOR_INFO layout");
static_assert(sizeof(UBD_VDD_MONITOR_LIST_HEADER) == 16, "UBD_VDD_MONITOR_LIST_HEADER layout");
static_assert(sizeof(UBD_VDD_CONFIG) == 16, "UBD_VDD_CONFIG layout");
static_assert(sizeof(UBD_VDD_FRAME_INFO) == 64, "UBD_VDD_FRAME_INFO layout");
static_assert(sizeof(PersistRecord) == 896, "PersistRecord layout");
static_assert(UBD_VDD_HARD_MAX_MONITORS == 32, "slot masks are 32 bits wide");

const char* CheckName(Check c) {
    switch (c) {
    case Check::Ok: return "ok";
    case Check::BadSize: return "bad size";
    case Check::BadFlags: return "bad flags or reserved member";
    case Check::BadDeviceId: return "bad device id";
    case Check::BadName: return "bad name";
    case Check::BadModeCount: return "bad mode count";
    case Check::BadMode: return "mode out of range";
    case Check::BadLuminance: return "luminance out of range";
    case Check::BadLimit: return "monitor limit out of range";
    }
    return "unknown";
}

// ---- hashing ----------------------------------------------------------------

uint32_t Fnv1a32(const uint8_t* data, size_t length) {
    uint32_t h = 0x811C9DC5u;
    for (size_t i = 0; i < length; ++i) {
        h ^= data[i];
        h *= 0x01000193u;
    }
    return h;
}

uint64_t Fnv1a64(const uint8_t* data, size_t length, uint64_t seed) {
    uint64_t h = 0xCBF29CE484222325ull ^ seed;
    for (size_t i = 0; i < length; ++i) {
        h ^= data[i];
        h *= 0x100000001B3ull;
    }
    // splitmix64 finalizer, so short ids that differ in one character spread
    // over all bits.
    h ^= h >> 30; h *= 0xBF58476D1CE4E5B9ull;
    h ^= h >> 27; h *= 0x94D049BB133111EBull;
    h ^= h >> 31;
    return h;
}

// ---- device id / name ---------------------------------------------------------

static char LowerAscii(char c) { return (c >= 'A' && c <= 'Z') ? static_cast<char>(c + 32) : c; }

static bool IsDeviceIdChar(char c) {
    return (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
           c == '.' || c == '_' || c == ':' || c == '@' || c == '+' || c == '#' || c == '-';
}

// Length of the string in a fixed field, or `size` when it is not terminated.
static size_t FieldLength(const char* field, size_t size) {
    size_t n = 0;
    while (n < size && field[n] != '\0') ++n;
    return n;
}

static bool PaddingIsZero(const char* field, size_t from, size_t size) {
    for (size_t i = from; i < size; ++i) {
        if (field[i] != '\0') return false;
    }
    return true;
}

Check ValidateDeviceId(const char field[UBD_VDD_MAX_DEVICE_ID]) {
    const size_t n = FieldLength(field, UBD_VDD_MAX_DEVICE_ID);
    if (n == 0 || n >= UBD_VDD_MAX_DEVICE_ID) return Check::BadDeviceId;
    for (size_t i = 0; i < n; ++i) {
        if (!IsDeviceIdChar(field[i])) return Check::BadDeviceId;
    }
    if (!PaddingIsZero(field, n, UBD_VDD_MAX_DEVICE_ID)) return Check::BadDeviceId;
    return Check::Ok;
}

bool DeviceIdEquals(const char a[UBD_VDD_MAX_DEVICE_ID], const char b[UBD_VDD_MAX_DEVICE_ID]) {
    for (size_t i = 0; i < UBD_VDD_MAX_DEVICE_ID; ++i) {
        if (LowerAscii(a[i]) != LowerAscii(b[i])) return false;
        if (a[i] == '\0') return true;
    }
    return true;
}

Check ValidateName(const char field[UBD_VDD_MAX_NAME]) {
    const size_t n = FieldLength(field, UBD_VDD_MAX_NAME);
    if (n >= UBD_VDD_MAX_NAME) return Check::BadName;
    for (size_t i = 0; i < n; ++i) {
        const unsigned char c = static_cast<unsigned char>(field[i]);
        if (c < 0x20 || c == 0x7F) return Check::BadName;
    }
    if (!PaddingIsZero(field, n, UBD_VDD_MAX_NAME)) return Check::BadName;
    return Check::Ok;
}

// ---- modes ----------------------------------------------------------------------

bool IsModeSupported(const UBD_VDD_MODE& m) {
    const uint32_t longSide = m.Width > m.Height ? m.Width : m.Height;
    const uint32_t shortSide = m.Width > m.Height ? m.Height : m.Width;
    if (longSide < UBD_VDD_MIN_LONG_SIDE || shortSide < UBD_VDD_MIN_SHORT_SIDE) return false;
    if (longSide > UBD_VDD_MAX_DIMENSION) return false;
    if (static_cast<uint64_t>(m.Width) * m.Height > UBD_VDD_MAX_PIXELS) return false;
    if (m.RefreshMilliHz < UBD_VDD_MIN_REFRESH_MHZ || m.RefreshMilliHz > UBD_VDD_MAX_REFRESH_MHZ) return false;
    return true;
}

bool ModeEquals(const UBD_VDD_MODE& a, const UBD_VDD_MODE& b) {
    return a.Width == b.Width && a.Height == b.Height && a.RefreshMilliHz == b.RefreshMilliHz;
}

static bool ContainsMode(const UBD_VDD_MODE* list, uint32_t count, const UBD_VDD_MODE& m) {
    for (uint32_t i = 0; i < count; ++i) {
        if (ModeEquals(list[i], m)) return true;
    }
    return false;
}

Check NormalizeModes(const UBD_VDD_MODE* in, uint32_t count, UBD_VDD_MODE* out, uint32_t* outCount) {
    *outCount = 0;
    if (count == 0 || count > UBD_VDD_MAX_MODES) return Check::BadModeCount;
    for (uint32_t i = 0; i < count; ++i) {
        if (!IsModeSupported(in[i])) return Check::BadMode;
    }
    uint32_t n = 0;
    for (uint32_t i = 0; i < count; ++i) {
        if (!ContainsMode(out, n, in[i])) out[n++] = in[i];
    }
    for (uint32_t i = n; i < UBD_VDD_MAX_MODES; ++i) out[i] = UBD_VDD_MODE{0, 0, 0};
    *outCount = n;
    return Check::Ok;
}

uint32_t BuildTargetModes(const UBD_VDD_MODE* modes, uint32_t count, uint32_t monitorFlags,
                          UBD_VDD_MODE out[UBD_VDD_MAX_TARGET_MODES]) {
    uint32_t n = 0;
    for (uint32_t i = 0; i < count && n < UBD_VDD_MAX_TARGET_MODES; ++i) {
        if (IsModeSupported(modes[i]) && !ContainsMode(out, n, modes[i])) out[n++] = modes[i];
    }
    if (n == 0 || (monitorFlags & UBD_VDD_MONITOR_STANDARD_MODES) == 0) return n;

    static const uint16_t kStandard[][2] = {
        {640, 480},   {800, 600},   {1024, 768},  {1280, 720},  {1280, 800},
        {1366, 768},  {1600, 900},  {1920, 1080}, {1920, 1200}, {2560, 1440},
        {2560, 1600}, {3440, 1440}, {3840, 2160}, {5120, 2880}, {7680, 4320},
    };
    const UBD_VDD_MODE preferred = out[0];
    const bool portrait = preferred.Height > preferred.Width;
    const uint32_t rates[2] = {60000u, preferred.RefreshMilliHz};
    for (uint32_t r = 0; r < 2; ++r) {
        if (r == 1 && rates[1] == rates[0]) break;
        // Never offer a rate above the preferred one: the tablet asked for it.
        if (rates[r] > preferred.RefreshMilliHz) continue;
        for (const auto& s : kStandard) {
            UBD_VDD_MODE m;
            m.Width = portrait ? s[1] : s[0];
            m.Height = portrait ? s[0] : s[1];
            m.RefreshMilliHz = rates[r];
            if (m.Width > preferred.Width || m.Height > preferred.Height) continue;
            if (!IsModeSupported(m) || ContainsMode(out, n, m)) continue;
            if (n >= UBD_VDD_MAX_TARGET_MODES) return n;
            out[n++] = m;
        }
    }
    return n;
}

bool ModesAreSubset(const UBD_VDD_MODE* subset, uint32_t subsetCount, const UBD_VDD_MODE* set, uint32_t setCount) {
    for (uint32_t i = 0; i < subsetCount; ++i) {
        if (!ContainsMode(set, setCount, subset[i])) return false;
    }
    return true;
}

// ---- IOCTL input validation -------------------------------------------------------

Check ValidateAddMonitor(const void* buffer, size_t length, UBD_VDD_ADD_MONITOR* out) {
    if (buffer == nullptr || length != sizeof(UBD_VDD_ADD_MONITOR)) return Check::BadSize;
    UBD_VDD_ADD_MONITOR in;
    std::memcpy(&in, buffer, sizeof(in)); // the buffer may be unaligned and may change under us
    if (in.Size != sizeof(UBD_VDD_ADD_MONITOR)) return Check::BadSize;
    if ((in.Flags & ~UBD_VDD_MONITOR_VALID_FLAGS) != 0 || in.Reserved != 0) return Check::BadFlags;
    Check c = ValidateDeviceId(in.DeviceId);
    if (c != Check::Ok) return c;
    c = ValidateName(in.Name);
    if (c != Check::Ok) return c;
    if (in.MaxLuminanceNits != 0 && (in.MaxLuminanceNits < 100 || in.MaxLuminanceNits > 10000)) return Check::BadLuminance;
    if (in.MinLuminanceMilliNits > 10000) return Check::BadLuminance;
    if (in.ModeCount == 0 || in.ModeCount > UBD_VDD_MAX_MODES) return Check::BadModeCount;

    UBD_VDD_ADD_MONITOR result;
    std::memset(&result, 0, sizeof(result));
    result.Size = sizeof(result);
    result.Flags = in.Flags;
    std::memcpy(result.DeviceId, in.DeviceId, sizeof(result.DeviceId));
    std::memcpy(result.Name, in.Name, sizeof(result.Name));
    if (in.Flags & UBD_VDD_MONITOR_HDR) {
        result.MaxLuminanceNits = in.MaxLuminanceNits ? in.MaxLuminanceNits : 1000;
        result.MinLuminanceMilliNits = in.MinLuminanceMilliNits ? in.MinLuminanceMilliNits : 50;
    }
    c = NormalizeModes(in.Modes, in.ModeCount, result.Modes, &result.ModeCount);
    if (c != Check::Ok) return c;
    *out = result;
    return Check::Ok;
}

Check ValidateUpdateModes(const void* buffer, size_t length, UBD_VDD_UPDATE_MODES* out) {
    if (buffer == nullptr || length != sizeof(UBD_VDD_UPDATE_MODES)) return Check::BadSize;
    UBD_VDD_UPDATE_MODES in;
    std::memcpy(&in, buffer, sizeof(in));
    if (in.Size != sizeof(UBD_VDD_UPDATE_MODES)) return Check::BadSize;
    if (in.Reserved != 0 || in.Reserved2 != 0) return Check::BadFlags;
    Check c = ValidateDeviceId(in.DeviceId);
    if (c != Check::Ok) return c;
    UBD_VDD_UPDATE_MODES result;
    std::memset(&result, 0, sizeof(result));
    result.Size = sizeof(result);
    std::memcpy(result.DeviceId, in.DeviceId, sizeof(result.DeviceId));
    c = NormalizeModes(in.Modes, in.ModeCount, result.Modes, &result.ModeCount);
    if (c != Check::Ok) return c;
    *out = result;
    return Check::Ok;
}

Check ValidateRemoveMonitor(const void* buffer, size_t length, UBD_VDD_REMOVE_MONITOR* out) {
    if (buffer == nullptr || length != sizeof(UBD_VDD_REMOVE_MONITOR)) return Check::BadSize;
    UBD_VDD_REMOVE_MONITOR in;
    std::memcpy(&in, buffer, sizeof(in));
    if (in.Size != sizeof(UBD_VDD_REMOVE_MONITOR)) return Check::BadSize;
    if (in.Reserved != 0) return Check::BadFlags;
    const Check c = ValidateDeviceId(in.DeviceId);
    if (c != Check::Ok) return c;
    *out = in;
    return Check::Ok;
}

Check ValidateConfig(const void* buffer, size_t length, UBD_VDD_CONFIG* out) {
    if (buffer == nullptr || length != sizeof(UBD_VDD_CONFIG)) return Check::BadSize;
    UBD_VDD_CONFIG in;
    std::memcpy(&in, buffer, sizeof(in));
    if (in.Size != sizeof(UBD_VDD_CONFIG)) return Check::BadSize;
    if ((in.Flags & ~UBD_VDD_CONFIG_VALID_FLAGS) != 0) return Check::BadFlags;
    if (in.MaxMonitors < 1 || in.MaxMonitors > UBD_VDD_HARD_MAX_MONITORS) return Check::BadLimit;
    in.EffectiveFlags = 0; // output only
    *out = in;
    return Check::Ok;
}

// ---- identity -------------------------------------------------------------------------

Identity DeriveIdentity(const char deviceId[UBD_VDD_MAX_DEVICE_ID]) {
    uint8_t folded[UBD_VDD_MAX_DEVICE_ID];
    const size_t n = FieldLength(deviceId, UBD_VDD_MAX_DEVICE_ID);
    for (size_t i = 0; i < n; ++i) folded[i] = static_cast<uint8_t>(LowerAscii(deviceId[i]));

    const uint64_t h1 = Fnv1a64(folded, n, 0);
    const uint64_t h2 = Fnv1a64(folded, n, 0x9E3779B97F4A7C15ull);

    Identity id;
    std::memset(&id, 0, sizeof(id));
    for (int i = 0; i < 8; ++i) {
        id.containerId[i] = static_cast<uint8_t>(h1 >> (8 * i));
        id.containerId[8 + i] = static_cast<uint8_t>(h2 >> (8 * i));
    }
    // GUID version 8 (custom, RFC 9562) in the high nibble of Data3 and the
    // RFC 4122 variant in the first byte of Data4.
    id.containerId[7] = static_cast<uint8_t>((id.containerId[7] & 0x0F) | 0x80);
    id.containerId[8] = static_cast<uint8_t>((id.containerId[8] & 0x3F) | 0x80);

    id.edidSerial = static_cast<uint32_t>(h1 ^ (h1 >> 32));
    if (id.edidSerial == 0) id.edidSerial = 1;
    std::snprintf(id.serialText, sizeof(id.serialText), "UD%010llX",
                  static_cast<unsigned long long>(h2 & 0xFFFFFFFFFFull));
    id.preferredSlot = static_cast<uint32_t>((h2 >> 40) % UBD_VDD_HARD_MAX_MONITORS);
    return id;
}

uint32_t ChooseSlot(uint32_t preferredSlot, uint32_t usedMask) {
    for (uint32_t i = 0; i < UBD_VDD_HARD_MAX_MONITORS; ++i) {
        const uint32_t slot = (preferredSlot + i) % UBD_VDD_HARD_MAX_MONITORS;
        if ((usedMask & (1u << slot)) == 0) return slot;
    }
    return UBD_VDD_HARD_MAX_MONITORS;
}

// ---- timing -------------------------------------------------------------------------------

Timing ComputeTiming(const UBD_VDD_MODE& m) {
    Timing t;
    t.hActive = m.Width;
    t.hFront = 8;
    t.hSync = 32;
    t.hBack = 40;
    t.hTotal = t.hActive + t.hFront + t.hSync + t.hBack;

    t.vActive = m.Height;
    t.vSync = 8;
    // Minimum vertical blanking time of 460 microseconds:
    //   vBlank / (vActive + vBlank) >= 460e-6 * refresh
    const uint64_t f = 460ull * m.RefreshMilliHz; // fraction of the frame, scaled by 1e9
    const uint64_t den = 1000000000ull - f;
    uint64_t vBlank = (f * m.Height + den - 1) / den;
    if (vBlank < 15) vBlank = 15; // front 1 + sync 8 + back 6
    uint64_t vFront = vBlank - t.vSync - 6;
    if (vFront > 50) vFront = 50; // keeps the front porch inside an EDID DTD field
    t.vFront = static_cast<uint32_t>(vFront);
    t.vBack = static_cast<uint32_t>(vBlank) - t.vSync - t.vFront;
    t.vTotal = t.vActive + static_cast<uint32_t>(vBlank);

    t.pixelClockHz = (static_cast<uint64_t>(t.hTotal) * t.vTotal * m.RefreshMilliHz + 500) / 1000;
    t.refreshMilliHz = m.RefreshMilliHz;
    return t;
}

bool TimingFitsDtd(const Timing& t) {
    const uint64_t clock10k = (t.pixelClockHz + 5000) / 10000;
    return t.hActive <= 4095 && t.vActive <= 4095 &&
           (t.hTotal - t.hActive) <= 4095 && (t.vTotal - t.vActive) <= 4095 &&
           t.hFront <= 1023 && t.hSync <= 1023 && t.vFront <= 63 && t.vSync <= 63 &&
           clock10k >= 1 && clock10k <= 65535;
}

static uint64_t Gcd(uint64_t a, uint64_t b) {
    while (b != 0) {
        const uint64_t r = a % b;
        a = b;
        b = r;
    }
    return a;
}

Rational MakeRational(uint64_t num, uint64_t den) {
    if (den == 0) den = 1;
    const uint64_t g = Gcd(num, den);
    if (g > 1) {
        num /= g;
        den /= g;
    }
    while (num > 0xFFFFFFFFull || den > 0xFFFFFFFFull) {
        num >>= 1;
        den >>= 1;
        if (den == 0) den = 1;
    }
    return Rational{static_cast<uint32_t>(num), static_cast<uint32_t>(den)};
}

// ---- EDID ----------------------------------------------------------------------------------------

uint8_t EdidBlockChecksum(const uint8_t block[kEdidBlock]) {
    unsigned sum = 0;
    for (size_t i = 0; i < kEdidBlock - 1; ++i) sum += block[i];
    return static_cast<uint8_t>((256 - (sum & 0xFF)) & 0xFF);
}

void EdidName(const char* name, char out[14]) {
    size_t n = 0;
    for (; n < 13 && name[n] != '\0'; ++n) {
        const unsigned char c = static_cast<unsigned char>(name[n]);
        out[n] = (c >= 0x20 && c < 0x7F) ? static_cast<char>(c) : '?';
    }
    // Trailing spaces would be indistinguishable from EDID padding.
    while (n > 0 && out[n - 1] == ' ') --n;
    out[n] = '\0';
    if (n == 0) std::memcpy(out, "UberDisplay", 12);
}

UBD_VDD_MODE EdidDtdMode(const UBD_VDD_MODE& preferred) {
    if (TimingFitsDtd(ComputeTiming(preferred))) return preferred;
    static const uint32_t kRates[] = {120000, 60000, 30000, 24000};
    for (uint32_t rate : kRates) {
        if (rate >= preferred.RefreshMilliHz) continue;
        const UBD_VDD_MODE m{preferred.Width, preferred.Height, rate};
        if (IsModeSupported(m) && TimingFitsDtd(ComputeTiming(m))) return m;
    }
    return preferred.Height > preferred.Width ? UBD_VDD_MODE{1080, 1920, 60000} : UBD_VDD_MODE{1920, 1080, 60000};
}

// Physical size at roughly 96 pixels per inch, limited to what EDID can say.
static void PhysicalSizeMm(const UBD_VDD_MODE& m, uint32_t* widthMm, uint32_t* heightMm) {
    uint64_t w = (static_cast<uint64_t>(m.Width) * 254 + 480) / 960;
    uint64_t h = (static_cast<uint64_t>(m.Height) * 254 + 480) / 960;
    const uint64_t longest = w > h ? w : h;
    if (longest > 2550) { // byte 21/22 hold centimetres up to 255
        w = w * 2550 / longest;
        h = h * 2550 / longest;
    }
    *widthMm = static_cast<uint32_t>(w ? w : 1);
    *heightMm = static_cast<uint32_t>(h ? h : 1);
}

static void WriteDtd(uint8_t* d, const Timing& t, uint32_t widthMm, uint32_t heightMm) {
    const uint32_t clock = static_cast<uint32_t>((t.pixelClockHz + 5000) / 10000);
    const uint32_t hBlank = t.hTotal - t.hActive;
    const uint32_t vBlank = t.vTotal - t.vActive;
    d[0] = static_cast<uint8_t>(clock & 0xFF);
    d[1] = static_cast<uint8_t>(clock >> 8);
    d[2] = static_cast<uint8_t>(t.hActive & 0xFF);
    d[3] = static_cast<uint8_t>(hBlank & 0xFF);
    d[4] = static_cast<uint8_t>(((t.hActive >> 8) << 4) | (hBlank >> 8));
    d[5] = static_cast<uint8_t>(t.vActive & 0xFF);
    d[6] = static_cast<uint8_t>(vBlank & 0xFF);
    d[7] = static_cast<uint8_t>(((t.vActive >> 8) << 4) | (vBlank >> 8));
    d[8] = static_cast<uint8_t>(t.hFront & 0xFF);
    d[9] = static_cast<uint8_t>(t.hSync & 0xFF);
    d[10] = static_cast<uint8_t>(((t.vFront & 0x0F) << 4) | (t.vSync & 0x0F));
    d[11] = static_cast<uint8_t>(((t.hFront >> 8) << 6) | ((t.hSync >> 8) << 4) |
                                 ((t.vFront >> 4) << 2) | (t.vSync >> 4));
    d[12] = static_cast<uint8_t>(widthMm & 0xFF);
    d[13] = static_cast<uint8_t>(heightMm & 0xFF);
    d[14] = static_cast<uint8_t>(((widthMm >> 8) << 4) | ((heightMm >> 8) & 0x0F));
    d[15] = 0; // no border
    d[16] = 0;
    d[17] = 0x1A; // digital separate sync, hsync positive, vsync negative
}

static void WriteTextDescriptor(uint8_t* d, uint8_t tag, const char* text) {
    d[0] = d[1] = d[2] = 0;
    d[3] = tag;
    d[4] = 0;
    size_t n = 0;
    for (; n < 13 && text[n] != '\0'; ++n) d[5 + n] = static_cast<uint8_t>(text[n]);
    if (n < 13) d[5 + n++] = 0x0A;
    for (; n < 13; ++n) d[5 + n] = 0x20;
}

static void WriteChromaticity(uint8_t* e, bool wideGamut) {
    // CIE 1931 xy of red, green, blue, white; 10-bit fractions.
    static const double kSrgb[8] = {0.640, 0.330, 0.300, 0.600, 0.150, 0.060, 0.3127, 0.3290};
    static const double kBt2020[8] = {0.708, 0.292, 0.170, 0.797, 0.131, 0.046, 0.3127, 0.3290};
    const double* xy = wideGamut ? kBt2020 : kSrgb;
    uint32_t v[8];
    for (int i = 0; i < 8; ++i) v[i] = static_cast<uint32_t>(xy[i] * 1024.0 + 0.5) & 0x3FF;
    e[25] = static_cast<uint8_t>(((v[0] & 3) << 6) | ((v[1] & 3) << 4) | ((v[2] & 3) << 2) | (v[3] & 3));
    e[26] = static_cast<uint8_t>(((v[4] & 3) << 6) | ((v[5] & 3) << 4) | ((v[6] & 3) << 2) | (v[7] & 3));
    for (int i = 0; i < 8; ++i) e[27 + i] = static_cast<uint8_t>(v[i] >> 2);
}

static uint8_t ClampByte(double v) {
    if (v < 0) return 0;
    if (v > 255) return 255;
    return static_cast<uint8_t>(v + 0.5);
}

// CTA-861 extension with a colorimetry block and an HDR static metadata block.
static void WriteCtaHdrBlock(uint8_t* b, uint32_t maxNits, uint32_t minMilliNits) {
    std::memset(b, 0, kEdidBlock);
    b[0] = 0x02; // CTA extension tag
    b[1] = 0x03; // revision 3
    b[3] = 0x00; // no basic audio / YCbCr, no native DTDs
    size_t i = 4;
    // Colorimetry data block: extended tag 0x05, BT.2020 RGB and YCC.
    b[i++] = static_cast<uint8_t>((7 << 5) | 3);
    b[i++] = 0x05;
    b[i++] = 0xC0;
    b[i++] = 0x00;
    // HDR static metadata data block: extended tag 0x06.
    const double maxL = static_cast<double>(maxNits);
    const double minL = static_cast<double>(minMilliNits) / 1000.0;
    b[i++] = static_cast<uint8_t>((7 << 5) | 6);
    b[i++] = 0x06;
    b[i++] = 0x05; // EOTFs: traditional SDR gamma, SMPTE ST 2084 (PQ)
    b[i++] = 0x01; // static metadata type 1
    b[i++] = ClampByte(32.0 * std::log2(maxL / 50.0));           // desired content max luminance
    b[i++] = ClampByte(32.0 * std::log2(maxL / 50.0));           // max frame-average luminance
    b[i++] = ClampByte(255.0 * std::sqrt(100.0 * minL / maxL));  // desired content min luminance
    b[2] = static_cast<uint8_t>(i); // offset of the (absent) detailed timings
    b[127] = EdidBlockChecksum(b);
}

// DisplayID 1.3 extension carrying one Type I detailed timing, marked preferred.
static void WriteDisplayIdBlock(uint8_t* b, const Timing& t, bool hasWidescreenAspect) {
    (void)hasWidescreenAspect;
    std::memset(b, 0, kEdidBlock);
    b[0] = 0x70; // DisplayID extension tag
    b[1] = 0x13; // DisplayID version 1.3
    b[2] = 23;   // bytes of data blocks in this section
    b[3] = 0x00; // product type: extension section
    b[4] = 0x00; // no further DisplayID sections
    uint8_t* d = b + 5;
    d[0] = 0x03; // Type I detailed timing data block
    d[1] = 0x00; // revision 0
    d[2] = 20;   // payload: one 20-byte timing
    uint8_t* p = d + 3;
    const uint32_t clock = static_cast<uint32_t>((t.pixelClockHz + 5000) / 10000) - 1;
    p[0] = static_cast<uint8_t>(clock & 0xFF);
    p[1] = static_cast<uint8_t>((clock >> 8) & 0xFF);
    p[2] = static_cast<uint8_t>((clock >> 16) & 0xFF);
    p[3] = 0x88; // preferred timing, progressive, aspect ratio not specified
    const uint32_t fields[8] = {
        t.hActive - 1, (t.hTotal - t.hActive) - 1, (t.hFront - 1) | 0x8000u /* hsync positive */, t.hSync - 1,
        t.vActive - 1, (t.vTotal - t.vActive) - 1, (t.vFront - 1) /* vsync negative */, t.vSync - 1,
    };
    for (int i = 0; i < 8; ++i) {
        p[4 + 2 * i] = static_cast<uint8_t>(fields[i] & 0xFF);
        p[5 + 2 * i] = static_cast<uint8_t>((fields[i] >> 8) & 0xFF);
    }
    // Section checksum: bytes 1 .. 5+23 sum to zero.
    unsigned sum = 0;
    for (size_t i = 1; i < 5 + 23; ++i) sum += b[i];
    b[5 + 23] = static_cast<uint8_t>((256 - (sum & 0xFF)) & 0xFF);
    b[127] = EdidBlockChecksum(b);
}

size_t BuildEdid(const EdidParams& p, uint8_t out[kEdidMaxSize]) {
    std::memset(out, 0, kEdidMaxSize);
    uint8_t* e = out;

    const UBD_VDD_MODE dtdMode = EdidDtdMode(p.preferred);
    const bool dtdIsPreferred = ModeEquals(dtdMode, p.preferred);
    const bool needDisplayId = !dtdIsPreferred;

    // Header
    e[0] = 0x00;
    for (int i = 1; i <= 6; ++i) e[i] = 0xFF;
    e[7] = 0x00;
    // Manufacturer id: three letters, 5 bits each, big-endian.
    const uint16_t mfg = static_cast<uint16_t>(((kEdidManufacturer[0] - '@') << 10) |
                                               ((kEdidManufacturer[1] - '@') << 5) |
                                               (kEdidManufacturer[2] - '@'));
    e[8] = static_cast<uint8_t>(mfg >> 8);
    e[9] = static_cast<uint8_t>(mfg & 0xFF);
    e[10] = static_cast<uint8_t>(kEdidProductCode & 0xFF);
    e[11] = static_cast<uint8_t>(kEdidProductCode >> 8);
    e[12] = static_cast<uint8_t>(p.identity.edidSerial & 0xFF);
    e[13] = static_cast<uint8_t>((p.identity.edidSerial >> 8) & 0xFF);
    e[14] = static_cast<uint8_t>((p.identity.edidSerial >> 16) & 0xFF);
    e[15] = static_cast<uint8_t>((p.identity.edidSerial >> 24) & 0xFF);
    e[16] = 1;           // week of manufacture
    e[17] = 2026 - 1990; // year of manufacture
    e[18] = 1;           // EDID 1.4
    e[19] = 4;
    // Digital input, DisplayPort, 8 bits per colour (10 for HDR).
    e[20] = p.hdr ? 0xB5 : 0xA5;
    uint32_t widthMm = 0, heightMm = 0;
    PhysicalSizeMm(p.preferred, &widthMm, &heightMm);
    e[21] = static_cast<uint8_t>((widthMm + 5) / 10 ? (widthMm + 5) / 10 : 1);
    e[22] = static_cast<uint8_t>((heightMm + 5) / 10 ? (heightMm + 5) / 10 : 1);
    e[23] = 120; // gamma 2.20
    // RGB 4:4:4; sRGB is the default colour space for SDR; the first detailed
    // timing is the native mode unless a DisplayID block carries it.
    e[24] = static_cast<uint8_t>((p.hdr ? 0x00 : 0x04) | (dtdIsPreferred ? 0x02 : 0x00));
    WriteChromaticity(e, p.hdr);
    e[35] = e[36] = e[37] = 0; // no established timings
    for (int i = 38; i < 54; ++i) e[i] = 0x01; // no standard timings

    WriteDtd(e + 54, ComputeTiming(dtdMode), widthMm, heightMm);
    char name[14];
    EdidName(p.name, name);
    WriteTextDescriptor(e + 72, 0xFC, name);                    // display product name
    WriteTextDescriptor(e + 90, 0xFF, p.identity.serialText);   // display product serial
    e[108 + 3] = 0x10;                                          // dummy descriptor

    size_t blocks = 1;
    if (p.hdr) {
        WriteCtaHdrBlock(out + blocks * kEdidBlock, p.maxLuminanceNits ? p.maxLuminanceNits : 1000,
                         p.minLuminanceMilliNits ? p.minLuminanceMilliNits : 50);
        ++blocks;
    }
    if (needDisplayId) {
        WriteDisplayIdBlock(out + blocks * kEdidBlock, ComputeTiming(p.preferred), true);
        ++blocks;
    }
    e[126] = static_cast<uint8_t>(blocks - 1);
    e[127] = EdidBlockChecksum(e);
    return blocks * kEdidBlock;
}

// ---- persistence ------------------------------------------------------------------------------------

size_t EncodePersist(const PersistRecord* records, uint32_t count, uint8_t* out, size_t capacity) {
    if (count > UBD_VDD_HARD_MAX_MONITORS) return 0;
    const size_t body = static_cast<size_t>(count) * sizeof(PersistRecord);
    const size_t total = sizeof(PersistHeader) + body;
    if (capacity < total) return 0;
    if (body) std::memcpy(out + sizeof(PersistHeader), records, body);
    PersistHeader h;
    h.Magic = kPersistMagic;
    h.Version = kPersistVersion;
    h.Count = count;
    h.Checksum = Fnv1a32(out + sizeof(PersistHeader), body);
    std::memcpy(out, &h, sizeof(h));
    return total;
}

bool DecodePersist(const uint8_t* blob, size_t length, PersistRecord* out, uint32_t* outCount) {
    *outCount = 0;
    if (blob == nullptr || length < sizeof(PersistHeader)) return false;
    PersistHeader h;
    std::memcpy(&h, blob, sizeof(h));
    if (h.Magic != kPersistMagic || h.Version != kPersistVersion) return false;
    if (h.Count > UBD_VDD_HARD_MAX_MONITORS) return false;
    const size_t body = static_cast<size_t>(h.Count) * sizeof(PersistRecord);
    if (length != sizeof(PersistHeader) + body) return false;
    if (Fnv1a32(blob + sizeof(PersistHeader), body) != h.Checksum) return false;

    uint32_t usedSlots = 0;
    uint32_t n = 0;
    for (uint32_t i = 0; i < h.Count; ++i) {
        PersistRecord r;
        std::memcpy(&r, blob + sizeof(PersistHeader) + static_cast<size_t>(i) * sizeof(PersistRecord), sizeof(r));
        UBD_VDD_ADD_MONITOR normalized;
        if (r.Slot >= UBD_VDD_HARD_MAX_MONITORS || r.Reserved != 0) continue;
        if (ValidateAddMonitor(&r.Monitor, sizeof(r.Monitor), &normalized) != Check::Ok) continue;
        if (usedSlots & (1u << r.Slot)) continue;
        bool duplicate = false;
        for (uint32_t k = 0; k < n; ++k) {
            if (DeviceIdEquals(out[k].Monitor.DeviceId, normalized.DeviceId)) duplicate = true;
        }
        if (duplicate) continue;
        usedSlots |= 1u << r.Slot;
        out[n].Slot = r.Slot;
        out[n].Reserved = 0;
        out[n].Monitor = normalized;
        ++n;
    }
    *outCount = n;
    return true;
}

} // namespace ubd
