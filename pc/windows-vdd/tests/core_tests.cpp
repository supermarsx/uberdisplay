// core_tests.cpp - unit tests for the pure parts of the driver (core/).
//
// Built as an ordinary console program by build/build.ps1; no driver, WDK or
// device is involved. Exit code 0 = all passed.
#include "../core/ubd_core.h"

#include <cmath>
#include <cstdio>
#include <cstring>
#include <set>
#include <string>

using namespace ubd;

static int g_checks = 0;
static int g_failures = 0;

#define CHECK(cond)                                                                    \
    do {                                                                               \
        ++g_checks;                                                                    \
        if (!(cond)) {                                                                 \
            ++g_failures;                                                              \
            std::printf("  FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);              \
        }                                                                              \
    } while (0)

#define CHECK_EQ(a, b)                                                                 \
    do {                                                                               \
        ++g_checks;                                                                    \
        const long long va_ = static_cast<long long>(a);                               \
        const long long vb_ = static_cast<long long>(b);                               \
        if (va_ != vb_) {                                                              \
            ++g_failures;                                                              \
            std::printf("  FAIL %s:%d: %s == %s (%lld vs %lld)\n", __FILE__, __LINE__, #a, #b, va_, vb_); \
        }                                                                              \
    } while (0)

static void SetField(char* field, size_t size, const char* text) {
    std::memset(field, 0, size);
    std::memcpy(field, text, std::strlen(text));
}

static UBD_VDD_ADD_MONITOR MakeAdd(const char* id, const char* name, uint32_t w, uint32_t h, uint32_t mhz) {
    UBD_VDD_ADD_MONITOR a;
    std::memset(&a, 0, sizeof(a));
    a.Size = sizeof(a);
    SetField(a.DeviceId, sizeof(a.DeviceId), id);
    SetField(a.Name, sizeof(a.Name), name);
    a.ModeCount = 1;
    a.Modes[0] = UBD_VDD_MODE{w, h, mhz};
    return a;
}

// ---- the mode table every EDID / timing test runs over ----------------------------
static const UBD_VDD_MODE kModes[] = {
    {640, 480, 60000},    {480, 640, 60000},    {800, 600, 75000},     {1280, 720, 24000},
    {1920, 1080, 59940},  {1920, 1080, 60000},  {1080, 1920, 60000},   {1920, 1080, 240000},
    {1920, 1080, 500000}, {2388, 1668, 120000}, {1668, 2388, 120000},  {2560, 1600, 120000},
    {2960, 1848, 120000}, {3840, 2160, 60000},  {3840, 2160, 144000},  {2160, 3840, 60000},
    {5120, 2880, 60000},  {7680, 4320, 60000},  {7680, 4320, 120000},  {7680, 4320, 500000},
    {4320, 7680, 500000}, {15360, 8640, 24000}, {16384, 640, 60000},
};

// ---- independent EDID readers used to check the generator --------------------------
struct ParsedDtd {
    uint32_t clock10k, hActive, hBlank, vActive, vBlank, hFront, hSync, vFront, vSync, widthMm, heightMm;
    uint8_t flags;
};
static ParsedDtd ParseDtd(const uint8_t* d) {
    ParsedDtd p;
    p.clock10k = d[0] | (d[1] << 8);
    p.hActive = d[2] | ((d[4] >> 4) << 8);
    p.hBlank = d[3] | ((d[4] & 0x0F) << 8);
    p.vActive = d[5] | ((d[7] >> 4) << 8);
    p.vBlank = d[6] | ((d[7] & 0x0F) << 8);
    p.hFront = d[8] | (((d[11] >> 6) & 3) << 8);
    p.hSync = d[9] | (((d[11] >> 4) & 3) << 8);
    p.vFront = (d[10] >> 4) | (((d[11] >> 2) & 3) << 4);
    p.vSync = (d[10] & 0x0F) | ((d[11] & 3) << 4);
    p.widthMm = d[12] | ((d[14] >> 4) << 8);
    p.heightMm = d[13] | ((d[14] & 0x0F) << 8);
    p.flags = d[17];
    return p;
}

static unsigned BlockSum(const uint8_t* block) {
    unsigned sum = 0;
    for (size_t i = 0; i < kEdidBlock; ++i) sum += block[i];
    return sum & 0xFF;
}

static std::string DescriptorText(const uint8_t* d) {
    std::string s;
    for (int i = 5; i < 18 && d[i] != 0x0A; ++i) s.push_back(static_cast<char>(d[i]));
    return s;
}

// ---- tests -----------------------------------------------------------------------------

static void TestDeviceIdAndName() {
    std::printf("device id / name validation\n");
    char id[UBD_VDD_MAX_DEVICE_ID];
    SetField(id, sizeof(id), "tablet-01");
    CHECK(ValidateDeviceId(id) == Check::Ok);
    SetField(id, sizeof(id), "a1b2c3d4:E5F6_g7.h8@host+x#2");
    CHECK(ValidateDeviceId(id) == Check::Ok);
    SetField(id, sizeof(id), "");
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);
    SetField(id, sizeof(id), "has space");
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);
    SetField(id, sizeof(id), "back\\slash");
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);
    SetField(id, sizeof(id), "quote\"");
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);
    SetField(id, sizeof(id), "caf\xC3\xA9");
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);
    std::memset(id, 'a', sizeof(id)); // no terminator
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);
    std::memset(id, 'a', sizeof(id));
    id[63] = '\0'; // longest legal id
    CHECK(ValidateDeviceId(id) == Check::Ok);
    SetField(id, sizeof(id), "abc");
    id[10] = 'x'; // data after the terminator
    CHECK(ValidateDeviceId(id) == Check::BadDeviceId);

    char a[UBD_VDD_MAX_DEVICE_ID], b[UBD_VDD_MAX_DEVICE_ID];
    SetField(a, sizeof(a), "Tablet-AB");
    SetField(b, sizeof(b), "tablet-ab");
    CHECK(DeviceIdEquals(a, b));
    SetField(b, sizeof(b), "tablet-abc");
    CHECK(!DeviceIdEquals(a, b));

    char name[UBD_VDD_MAX_NAME];
    SetField(name, sizeof(name), "");
    CHECK(ValidateName(name) == Check::Ok);
    SetField(name, sizeof(name), "Galaxy Tab S9 Ultra");
    CHECK(ValidateName(name) == Check::Ok);
    SetField(name, sizeof(name), "T\xC3\xA1blet"); // UTF-8 is allowed in the name
    CHECK(ValidateName(name) == Check::Ok);
    SetField(name, sizeof(name), "line\nbreak");
    CHECK(ValidateName(name) == Check::BadName);
    std::memset(name, 'n', sizeof(name));
    CHECK(ValidateName(name) == Check::BadName);
    SetField(name, sizeof(name), "ok");
    name[20] = 'z';
    CHECK(ValidateName(name) == Check::BadName);
}

static void TestModeLimits() {
    std::printf("mode limits\n");
    for (const auto& m : kModes) CHECK(IsModeSupported(m));
    CHECK(!IsModeSupported(UBD_VDD_MODE{639, 480, 60000}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{640, 479, 60000}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{479, 640, 60000}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{0, 0, 60000}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{1920, 1080, 23999}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{1920, 1080, 500001}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{1920, 1080, 0}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{16385, 1080, 60000}));
    CHECK(!IsModeSupported(UBD_VDD_MODE{16384, 16384, 60000})); // too many pixels
    CHECK(!IsModeSupported(UBD_VDD_MODE{0xFFFFFFFFu, 0xFFFFFFFFu, 60000}));
    CHECK(IsModeSupported(UBD_VDD_MODE{15360, 8640, 500000}));
    CHECK(IsModeSupported(UBD_VDD_MODE{640, 480, 24000}));
}

static void TestNormalizeAndTargetModes() {
    std::printf("mode list building\n");
    UBD_VDD_MODE in[UBD_VDD_MAX_MODES + 1] = {};
    UBD_VDD_MODE out[UBD_VDD_MAX_MODES];
    uint32_t n = 99;
    CHECK(NormalizeModes(in, 0, out, &n) == Check::BadModeCount);
    CHECK_EQ(n, 0);
    CHECK(NormalizeModes(in, UBD_VDD_MAX_MODES + 1, out, &n) == Check::BadModeCount);

    in[0] = {2560, 1600, 120000};
    in[1] = {1920, 1200, 60000};
    in[2] = {2560, 1600, 120000}; // duplicate of the preferred mode
    in[3] = {1280, 800, 60000};
    CHECK(NormalizeModes(in, 4, out, &n) == Check::Ok);
    CHECK_EQ(n, 3);
    CHECK(ModeEquals(out[0], in[0]));
    CHECK(ModeEquals(out[1], in[1]));
    CHECK(ModeEquals(out[2], in[3]));
    CHECK_EQ(out[3].Width, 0); // unused slots are zeroed

    in[1] = {100, 100, 60000};
    CHECK(NormalizeModes(in, 4, out, &n) == Check::BadMode);
    CHECK_EQ(n, 0);

    // A full list of distinct modes is kept whole.
    for (uint32_t i = 0; i < UBD_VDD_MAX_MODES; ++i) in[i] = {1920, 1080, 24000 + i * 1000};
    CHECK(NormalizeModes(in, UBD_VDD_MAX_MODES, out, &n) == Check::Ok);
    CHECK_EQ(n, UBD_VDD_MAX_MODES);

    // Target modes without the standard list: exactly the client's modes.
    UBD_VDD_MODE target[UBD_VDD_MAX_TARGET_MODES];
    const UBD_VDD_MODE one[] = {{2560, 1600, 120000}};
    CHECK_EQ(BuildTargetModes(one, 1, 0, target), 1);
    CHECK(ModeEquals(target[0], one[0]));

    // With the standard list: preferred first, nothing larger than it, nothing
    // faster than it, no duplicates, 60 Hz and the preferred rate present.
    uint32_t count = BuildTargetModes(one, 1, UBD_VDD_MONITOR_STANDARD_MODES, target);
    CHECK(count > 1 && count <= UBD_VDD_MAX_TARGET_MODES);
    CHECK(ModeEquals(target[0], one[0]));
    bool has1080at60 = false, has1080at120 = false;
    for (uint32_t i = 0; i < count; ++i) {
        CHECK(IsModeSupported(target[i]));
        CHECK(target[i].Width <= 2560 && target[i].Height <= 1600);
        CHECK(target[i].RefreshMilliHz <= 120000);
        for (uint32_t k = 0; k < i; ++k) CHECK(!ModeEquals(target[i], target[k]));
        if (ModeEquals(target[i], UBD_VDD_MODE{1920, 1080, 60000})) has1080at60 = true;
        if (ModeEquals(target[i], UBD_VDD_MODE{1920, 1080, 120000})) has1080at120 = true;
    }
    CHECK(has1080at60);
    CHECK(has1080at120);

    // Portrait monitors get portrait standard modes.
    const UBD_VDD_MODE portrait[] = {{1600, 2560, 60000}};
    count = BuildTargetModes(portrait, 1, UBD_VDD_MONITOR_STANDARD_MODES, target);
    CHECK(count > 1);
    for (uint32_t i = 0; i < count; ++i) CHECK(target[i].Height > target[i].Width);

    // A 30 Hz monitor is not offered 60 Hz.
    const UBD_VDD_MODE slow[] = {{3840, 2160, 30000}};
    count = BuildTargetModes(slow, 1, UBD_VDD_MONITOR_STANDARD_MODES, target);
    for (uint32_t i = 0; i < count; ++i) CHECK(target[i].RefreshMilliHz <= 30000);

    // The limit holds for the largest input: 64 modes plus the standard list.
    for (uint32_t i = 0; i < UBD_VDD_MAX_MODES; ++i) in[i] = {7680, 4320, 60000 + i * 1000};
    count = BuildTargetModes(in, UBD_VDD_MAX_MODES, UBD_VDD_MONITOR_STANDARD_MODES, target);
    CHECK(count >= UBD_VDD_MAX_MODES && count <= UBD_VDD_MAX_TARGET_MODES);

    CHECK(ModesAreSubset(one, 1, target, count) == false);
    CHECK(ModesAreSubset(in, 10, in, UBD_VDD_MAX_MODES));
    CHECK(ModesAreSubset(in, 0, in, 0));
}

static void TestIoctlValidation() {
    std::printf("IOCTL input validation\n");
    UBD_VDD_ADD_MONITOR out;
    UBD_VDD_ADD_MONITOR a = MakeAdd("tablet-1", "Tab", 2560, 1600, 120000);
    CHECK(ValidateAddMonitor(&a, sizeof(a), &out) == Check::Ok);
    CHECK_EQ(out.ModeCount, 1);
    CHECK_EQ(out.MaxLuminanceNits, 0); // luminance is only kept for HDR monitors

    CHECK(ValidateAddMonitor(nullptr, sizeof(a), &out) == Check::BadSize);
    CHECK(ValidateAddMonitor(&a, sizeof(a) - 1, &out) == Check::BadSize);
    CHECK(ValidateAddMonitor(&a, sizeof(a) + 1, &out) == Check::BadSize);
    CHECK(ValidateAddMonitor(&a, 0, &out) == Check::BadSize);

    UBD_VDD_ADD_MONITOR b = a;
    b.Size = sizeof(a) - 4;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadSize);
    b = a;
    b.Flags = 0x80000000u;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadFlags);
    b = a;
    b.Reserved = 1;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadFlags);
    b = a;
    b.DeviceId[0] = '\0';
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadDeviceId);
    b = a;
    std::memset(b.Name, 'x', sizeof(b.Name));
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadName);
    b = a;
    b.ModeCount = 0;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadModeCount);
    b = a;
    b.ModeCount = UBD_VDD_MAX_MODES + 1;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadModeCount);
    b = a;
    b.ModeCount = 0xFFFFFFFFu;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadModeCount);
    b = a;
    b.ModeCount = 2; // second mode is all zero
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadMode);
    b = a;
    b.Modes[0].RefreshMilliHz = 1000000;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadMode);
    b = a;
    b.MaxLuminanceNits = 50;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadLuminance);
    b = a;
    b.MinLuminanceMilliNits = 10001;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::BadLuminance);

    // HDR defaults are applied; modes beyond ModeCount are ignored and zeroed.
    b = a;
    b.Flags = UBD_VDD_MONITOR_HDR | UBD_VDD_MONITOR_STANDARD_MODES;
    b.Modes[5] = UBD_VDD_MODE{1, 2, 3};
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::Ok);
    CHECK_EQ(out.MaxLuminanceNits, 1000);
    CHECK_EQ(out.MinLuminanceMilliNits, 50);
    CHECK_EQ(out.Modes[5].Width, 0);
    b.MaxLuminanceNits = 600;
    b.MinLuminanceMilliNits = 5;
    CHECK(ValidateAddMonitor(&b, sizeof(b), &out) == Check::Ok);
    CHECK_EQ(out.MaxLuminanceNits, 600);
    CHECK_EQ(out.MinLuminanceMilliNits, 5);

    // An unaligned buffer is fine.
    uint8_t raw[sizeof(UBD_VDD_ADD_MONITOR) + 1];
    std::memcpy(raw + 1, &a, sizeof(a));
    CHECK(ValidateAddMonitor(raw + 1, sizeof(a), &out) == Check::Ok);

    // Random bytes never validate (and never crash).
    uint32_t seed = 12345;
    int accepted = 0;
    for (int round = 0; round < 2000; ++round) {
        uint8_t noise[sizeof(UBD_VDD_ADD_MONITOR)];
        for (auto& byte : noise) {
            seed = seed * 1664525u + 1013904223u;
            byte = static_cast<uint8_t>(seed >> 24);
        }
        if (round % 2) { // make the Size member right so later checks are reached
            const uint32_t size = sizeof(UBD_VDD_ADD_MONITOR);
            std::memcpy(noise, &size, sizeof(size));
        }
        if (ValidateAddMonitor(noise, sizeof(noise), &out) == Check::Ok) ++accepted;
    }
    CHECK_EQ(accepted, 0);

    UBD_VDD_UPDATE_MODES u;
    std::memset(&u, 0, sizeof(u));
    u.Size = sizeof(u);
    SetField(u.DeviceId, sizeof(u.DeviceId), "tablet-1");
    u.ModeCount = 2;
    u.Modes[0] = {1920, 1080, 60000};
    u.Modes[1] = {1280, 720, 60000};
    UBD_VDD_UPDATE_MODES uo;
    CHECK(ValidateUpdateModes(&u, sizeof(u), &uo) == Check::Ok);
    CHECK_EQ(uo.ModeCount, 2);
    CHECK(ValidateUpdateModes(&u, sizeof(u) - 8, &uo) == Check::BadSize);
    u.Reserved2 = 7;
    CHECK(ValidateUpdateModes(&u, sizeof(u), &uo) == Check::BadFlags);
    u.Reserved2 = 0;
    u.ModeCount = 0;
    CHECK(ValidateUpdateModes(&u, sizeof(u), &uo) == Check::BadModeCount);
    u.ModeCount = 1;
    u.DeviceId[0] = ' ';
    CHECK(ValidateUpdateModes(&u, sizeof(u), &uo) == Check::BadDeviceId);

    UBD_VDD_REMOVE_MONITOR r;
    std::memset(&r, 0, sizeof(r));
    r.Size = sizeof(r);
    SetField(r.DeviceId, sizeof(r.DeviceId), "tablet-1");
    UBD_VDD_REMOVE_MONITOR ro;
    CHECK(ValidateRemoveMonitor(&r, sizeof(r), &ro) == Check::Ok);
    CHECK(ValidateRemoveMonitor(&r, 4, &ro) == Check::BadSize);
    r.Reserved = 1;
    CHECK(ValidateRemoveMonitor(&r, sizeof(r), &ro) == Check::BadFlags);
    r.Reserved = 0;
    r.Size = 0;
    CHECK(ValidateRemoveMonitor(&r, sizeof(r), &ro) == Check::BadSize);

    UBD_VDD_CONFIG c = {sizeof(UBD_VDD_CONFIG), UBD_VDD_CONFIG_DEFAULT_FLAGS, 8, 0xFFFF};
    UBD_VDD_CONFIG co;
    CHECK(ValidateConfig(&c, sizeof(c), &co) == Check::Ok);
    CHECK_EQ(co.EffectiveFlags, 0); // output-only member is cleared
    c.MaxMonitors = 0;
    CHECK(ValidateConfig(&c, sizeof(c), &co) == Check::BadLimit);
    c.MaxMonitors = UBD_VDD_HARD_MAX_MONITORS + 1;
    CHECK(ValidateConfig(&c, sizeof(c), &co) == Check::BadLimit);
    c.MaxMonitors = UBD_VDD_HARD_MAX_MONITORS;
    CHECK(ValidateConfig(&c, sizeof(c), &co) == Check::Ok);
    c.Flags = 0x10;
    CHECK(ValidateConfig(&c, sizeof(c), &co) == Check::BadFlags);
    c.Flags = 0;
    CHECK(ValidateConfig(&c, sizeof(c) - 1, &co) == Check::BadSize);

    // IOCTL codes are what CTL_CODE would give.
    CHECK_EQ(IOCTL_UBD_VDD_GET_VERSION, (0x8A26u << 16) | (1u << 14) | (0x800u << 2));
    CHECK_EQ(IOCTL_UBD_VDD_ADD_MONITOR, (0x8A26u << 16) | (3u << 14) | (0x802u << 2));
    CHECK_EQ(IOCTL_UBD_VDD_SET_CONFIG, (0x8A26u << 16) | (3u << 14) | (0x807u << 2));
    CHECK_EQ(UBD_VDD_DRIVER_VERSION, 0x001A0001);
}

static void TestIdentity() {
    std::printf("identity derivation\n");
    char id[UBD_VDD_MAX_DEVICE_ID];
    SetField(id, sizeof(id), "tablet-1");
    const Identity a = DeriveIdentity(id);
    const Identity again = DeriveIdentity(id);
    CHECK(std::memcmp(&a, &again, sizeof(a)) == 0); // deterministic

    SetField(id, sizeof(id), "TABLET-1");
    const Identity upper = DeriveIdentity(id);
    CHECK(std::memcmp(a.containerId, upper.containerId, 16) == 0); // case-insensitive
    CHECK_EQ(a.edidSerial, upper.edidSerial);

    SetField(id, sizeof(id), "tablet-2");
    const Identity b = DeriveIdentity(id);
    CHECK(std::memcmp(a.containerId, b.containerId, 16) != 0);
    CHECK(a.edidSerial != b.edidSerial);
    CHECK(std::strcmp(a.serialText, b.serialText) != 0);

    CHECK_EQ(a.containerId[7] & 0xF0, 0x80); // GUID version 8
    CHECK_EQ(a.containerId[8] & 0xC0, 0x80); // RFC 4122 variant
    CHECK(a.edidSerial != 0);
    CHECK_EQ(std::strlen(a.serialText), 12);
    CHECK(a.serialText[0] == 'U' && a.serialText[1] == 'D');
    CHECK(a.preferredSlot < UBD_VDD_HARD_MAX_MONITORS);

    // Pinned values: the identity must never change between releases, or
    // Windows would forget every tablet's arrangement.
    CHECK_EQ(Fnv1a32(reinterpret_cast<const uint8_t*>("abc"), 3), 0x1A47E90B);

    // 2000 ids: no container id or serial collision, slots spread over all 32.
    std::set<std::string> containers;
    std::set<uint32_t> serials;
    std::set<uint32_t> slots;
    for (int i = 0; i < 2000; ++i) {
        char text[32];
        std::snprintf(text, sizeof(text), "device-%04d", i);
        SetField(id, sizeof(id), text);
        const Identity x = DeriveIdentity(id);
        containers.insert(std::string(reinterpret_cast<const char*>(x.containerId), 16));
        serials.insert(x.edidSerial);
        slots.insert(x.preferredSlot);
    }
    CHECK_EQ(containers.size(), 2000);
    CHECK_EQ(serials.size(), 2000);
    CHECK_EQ(slots.size(), UBD_VDD_HARD_MAX_MONITORS);

    // Slot choice: preferred if free, next free otherwise, none when full.
    CHECK_EQ(ChooseSlot(5, 0), 5);
    CHECK_EQ(ChooseSlot(5, 1u << 5), 6);
    CHECK_EQ(ChooseSlot(31, 1u << 31), 0); // wraps
    CHECK_EQ(ChooseSlot(3, 0xFFFFFFFFu & ~(1u << 2)), 2);
    CHECK_EQ(ChooseSlot(3, 0xFFFFFFFFu), UBD_VDD_HARD_MAX_MONITORS);
}

static void TestTiming() {
    std::printf("timing\n");
    for (const auto& m : kModes) {
        const Timing t = ComputeTiming(m);
        CHECK_EQ(t.hActive, m.Width);
        CHECK_EQ(t.vActive, m.Height);
        CHECK_EQ(t.hTotal, t.hActive + t.hFront + t.hSync + t.hBack);
        CHECK_EQ(t.vTotal, t.vActive + t.vFront + t.vSync + t.vBack);
        CHECK(t.vFront >= 1 && t.vBack >= 6 && t.vSync == 8);
        // The refresh rate the timing produces matches the request to 1 mHz.
        const double hz = static_cast<double>(t.pixelClockHz) / (static_cast<double>(t.hTotal) * t.vTotal);
        CHECK(std::fabs(hz * 1000.0 - m.RefreshMilliHz) < 1.0);
        // At least 460 microseconds of vertical blanking.
        const double blankSeconds = static_cast<double>(t.vTotal - t.vActive) / (t.vTotal * hz);
        CHECK(blankSeconds >= 460e-6 * 0.999);
        // The horizontal sync frequency fits a 32-bit rational.
        const Rational h = MakeRational(t.pixelClockHz, t.hTotal);
        CHECK(h.den != 0);
        const double hsync = static_cast<double>(h.num) / h.den;
        const double expect = static_cast<double>(t.pixelClockHz) / t.hTotal;
        CHECK(std::fabs(hsync - expect) / expect < 1e-6);
    }
    const Rational r = MakeRational(59940, 1000);
    CHECK_EQ(r.num, 2997);
    CHECK_EQ(r.den, 50);
    const Rational big = MakeRational(0x1FFFFFFFFull, 1);
    CHECK(big.num <= 0xFFFFFFFFu && big.den >= 1);
    const Rational zeroDen = MakeRational(5, 0);
    CHECK_EQ(zeroDen.den, 1);

    // 1920x1080@60: a known reduced-blanking shape.
    const Timing t = ComputeTiming(UBD_VDD_MODE{1920, 1080, 60000});
    CHECK_EQ(t.hTotal, 2000);
    CHECK_EQ(t.vTotal, 1111);
    CHECK_EQ(t.pixelClockHz, 2000ull * 1111 * 60);
    CHECK(TimingFitsDtd(t));
    CHECK(!TimingFitsDtd(ComputeTiming(UBD_VDD_MODE{7680, 4320, 60000})));  // active > 4095
    CHECK(!TimingFitsDtd(ComputeTiming(UBD_VDD_MODE{3840, 2160, 144000}))); // clock > 655.35 MHz
}

static void TestEdid() {
    std::printf("EDID generation\n");
    for (const auto& m : kModes) {
        for (int hdr = 0; hdr < 2; ++hdr) {
            EdidParams p;
            std::memset(&p, 0, sizeof(p));
            char id[UBD_VDD_MAX_DEVICE_ID];
            SetField(id, sizeof(id), "tablet-edid");
            p.identity = DeriveIdentity(id);
            SetField(p.name, sizeof(p.name), "Galaxy Tab S9 Ultra 5G");
            p.preferred = m;
            p.hdr = hdr != 0;
            p.maxLuminanceNits = 1000;
            p.minLuminanceMilliNits = 50;

            uint8_t edid[kEdidMaxSize];
            const size_t size = BuildEdid(p, edid);
            const UBD_VDD_MODE dtdMode = EdidDtdMode(m);
            const bool needDisplayId = !ModeEquals(dtdMode, m);
            const size_t expectBlocks = 1 + (hdr ? 1 : 0) + (needDisplayId ? 1 : 0);
            CHECK_EQ(size, expectBlocks * kEdidBlock);
            CHECK_EQ(edid[126], expectBlocks - 1);

            // Every block sums to zero.
            for (size_t b = 0; b < expectBlocks; ++b) CHECK_EQ(BlockSum(edid + b * kEdidBlock), 0);
            CHECK_EQ(edid[127], EdidBlockChecksum(edid));

            // Header, version, identity.
            static const uint8_t kHeader[8] = {0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0};
            CHECK(std::memcmp(edid, kHeader, 8) == 0);
            CHECK(edid[18] == 1 && edid[19] == 4);
            const uint16_t mfg = static_cast<uint16_t>((edid[8] << 8) | edid[9]);
            CHECK_EQ(((mfg >> 10) & 0x1F) + '@', 'U');
            CHECK_EQ(((mfg >> 5) & 0x1F) + '@', 'B');
            CHECK_EQ((mfg & 0x1F) + '@', 'D');
            CHECK_EQ(mfg & 0x8000, 0);
            CHECK_EQ(edid[10] | (edid[11] << 8), kEdidProductCode);
            const uint32_t serial = edid[12] | (edid[13] << 8) | (edid[14] << 16) | (static_cast<uint32_t>(edid[15]) << 24);
            CHECK_EQ(serial, p.identity.edidSerial);
            CHECK(edid[20] & 0x80); // digital input
            CHECK_EQ((edid[20] >> 4) & 7, hdr ? 3 : 2); // 10 or 8 bits per colour
            CHECK(edid[21] >= 1 && edid[22] >= 1);
            CHECK_EQ((edid[24] >> 1) & 1, needDisplayId ? 0 : 1); // DTD is the native mode
            for (int i = 38; i < 54; ++i) CHECK_EQ(edid[i], 0x01);

            // Preferred timing descriptor matches the timing of the DTD mode.
            const ParsedDtd d = ParseDtd(edid + 54);
            const Timing t = ComputeTiming(dtdMode);
            CHECK(d.clock10k != 0); // a zero clock would make it a display descriptor
            CHECK_EQ(d.clock10k, (t.pixelClockHz + 5000) / 10000);
            CHECK_EQ(d.hActive, t.hActive);
            CHECK_EQ(d.vActive, t.vActive);
            CHECK_EQ(d.hBlank, t.hTotal - t.hActive);
            CHECK_EQ(d.vBlank, t.vTotal - t.vActive);
            CHECK_EQ(d.hFront, t.hFront);
            CHECK_EQ(d.hSync, t.hSync);
            CHECK_EQ(d.vFront, t.vFront);
            CHECK_EQ(d.vSync, t.vSync);
            CHECK_EQ(d.flags, 0x1A);
            CHECK(d.widthMm > 0 && d.heightMm > 0);
            // Refresh rate recovered from the descriptor, within its 10 kHz clock resolution.
            const double dtdHz = d.clock10k * 10000.0 / (static_cast<double>(d.hActive + d.hBlank) * (d.vActive + d.vBlank));
            CHECK(std::fabs(dtdHz - dtdMode.RefreshMilliHz / 1000.0) < 0.1);
            // Aspect ratio of the physical size follows the mode.
            const double pixelAspect = static_cast<double>(m.Width) / m.Height;
            const double mmAspect = static_cast<double>(d.widthMm) / d.heightMm;
            CHECK(std::fabs(pixelAspect - mmAspect) / pixelAspect < 0.03);

            // Name and serial descriptors, then the dummy descriptor.
            CHECK(edid[72] == 0 && edid[73] == 0 && edid[75] == 0xFC);
            CHECK(DescriptorText(edid + 72) == "Galaxy Tab S9");
            CHECK(edid[90] == 0 && edid[91] == 0 && edid[93] == 0xFF);
            CHECK(DescriptorText(edid + 90) == p.identity.serialText);
            CHECK(edid[108] == 0 && edid[109] == 0 && edid[111] == 0x10);

            size_t block = 1;
            if (hdr) {
                const uint8_t* c = edid + block * kEdidBlock;
                CHECK_EQ(c[0], 0x02);
                CHECK_EQ(c[1], 0x03);
                CHECK_EQ(c[2], 15); // data blocks end where DTDs would begin
                CHECK_EQ(c[4], 0xE3); // extended tag, 3 bytes
                CHECK_EQ(c[5], 0x05); // colorimetry
                CHECK_EQ(c[6], 0xC0); // BT.2020 YCC + RGB
                CHECK_EQ(c[8], 0xE6); // extended tag, 6 bytes
                CHECK_EQ(c[9], 0x06); // HDR static metadata
                CHECK_EQ(c[10] & 0x04, 0x04); // SMPTE ST 2084
                CHECK_EQ(c[11], 0x01);
                // 1000 nits -> 32*log2(1000/50) = 138.3
                CHECK_EQ(c[12], 138);
                // 0.05 nit of 1000 -> 255*sqrt(100*0.05/1000) = 18.03
                CHECK_EQ(c[14], 18);
                ++block;
            }
            if (needDisplayId) {
                const uint8_t* x = edid + block * kEdidBlock;
                CHECK_EQ(x[0], 0x70);
                CHECK_EQ(x[1], 0x13);
                CHECK_EQ(x[2], 23);
                unsigned sectionSum = 0;
                for (size_t i = 1; i <= 5 + 23; ++i) sectionSum += x[i];
                CHECK_EQ(sectionSum & 0xFF, 0);
                CHECK_EQ(x[5], 0x03); // Type I detailed timing
                CHECK_EQ(x[7], 20);
                const uint8_t* q = x + 8;
                const Timing full = ComputeTiming(m);
                const uint32_t clock = (q[0] | (q[1] << 8) | (q[2] << 16)) + 1;
                CHECK_EQ(clock, (full.pixelClockHz + 5000) / 10000);
                CHECK(q[3] & 0x80); // preferred
                CHECK_EQ((q[4] | (q[5] << 8)) + 1, full.hActive);
                CHECK_EQ((q[6] | (q[7] << 8)) + 1, full.hTotal - full.hActive);
                CHECK_EQ(((q[8] | (q[9] << 8)) & 0x7FFF) + 1, full.hFront);
                CHECK_EQ((q[10] | (q[11] << 8)) + 1, full.hSync);
                CHECK_EQ((q[12] | (q[13] << 8)) + 1, full.vActive);
                CHECK_EQ((q[14] | (q[15] << 8)) + 1, full.vTotal - full.vActive);
                CHECK_EQ(((q[16] | (q[17] << 8)) & 0x7FFF) + 1, full.vFront);
                CHECK_EQ((q[18] | (q[19] << 8)) + 1, full.vSync);
            }
        }
    }

    // What fits a DTD stays a single block; what does not falls back sensibly.
    CHECK(ModeEquals(EdidDtdMode(UBD_VDD_MODE{1920, 1080, 60000}), UBD_VDD_MODE{1920, 1080, 60000}));
    CHECK(ModeEquals(EdidDtdMode(UBD_VDD_MODE{3840, 2160, 144000}), UBD_VDD_MODE{3840, 2160, 60000}));
    CHECK(ModeEquals(EdidDtdMode(UBD_VDD_MODE{7680, 4320, 60000}), UBD_VDD_MODE{1920, 1080, 60000}));
    CHECK(ModeEquals(EdidDtdMode(UBD_VDD_MODE{4320, 7680, 60000}), UBD_VDD_MODE{1080, 1920, 60000}));

    // Two tablets with the same mode get different EDIDs; the same tablet gets
    // the same EDID every time.
    EdidParams p;
    std::memset(&p, 0, sizeof(p));
    char id[UBD_VDD_MAX_DEVICE_ID];
    SetField(id, sizeof(id), "tablet-a");
    p.identity = DeriveIdentity(id);
    p.preferred = UBD_VDD_MODE{2560, 1600, 120000};
    uint8_t first[kEdidMaxSize], second[kEdidMaxSize], other[kEdidMaxSize];
    CHECK_EQ(BuildEdid(p, first), BuildEdid(p, second));
    CHECK(std::memcmp(first, second, kEdidMaxSize) == 0);
    SetField(id, sizeof(id), "tablet-b");
    p.identity = DeriveIdentity(id);
    BuildEdid(p, other);
    CHECK(std::memcmp(first, other, kEdidBlock) != 0);

    // Name handling.
    char name[14];
    EdidName("", name);
    CHECK(std::strcmp(name, "UberDisplay") == 0);
    EdidName("T\xC3\xA1" "b", name);
    CHECK(std::strcmp(name, "T??b") == 0);
    EdidName("ABCDEFGHIJKLMNOPQRSTUVWXYZ", name);
    CHECK(std::strcmp(name, "ABCDEFGHIJKLM") == 0);
    EdidName("Exactly 13 ch", name);
    CHECK_EQ(std::strlen(name), 13);
    // The default name is used in the EDID when the client gives none.
    CHECK(DescriptorText(first + 72) == "UberDisplay");
}

static void TestPersist() {
    std::printf("persistence blob\n");
    PersistRecord records[3];
    std::memset(records, 0, sizeof(records));
    records[0].Slot = 4;
    records[0].Monitor = MakeAdd("tablet-a", "A", 2560, 1600, 120000);
    records[1].Slot = 9;
    records[1].Monitor = MakeAdd("tablet-b", "B", 1080, 1920, 60000);
    records[1].Monitor.Flags = UBD_VDD_MONITOR_STANDARD_MODES;
    records[2].Slot = 31;
    records[2].Monitor = MakeAdd("tablet-c", "", 7680, 4320, 60000);

    static uint8_t blob[kPersistMaxSize];
    const size_t size = EncodePersist(records, 3, blob, sizeof(blob));
    CHECK_EQ(size, sizeof(PersistHeader) + 3 * sizeof(PersistRecord));
    CHECK_EQ(EncodePersist(records, 3, blob, size - 1), 0);
    CHECK_EQ(EncodePersist(records, UBD_VDD_HARD_MAX_MONITORS + 1, blob, sizeof(blob)), 0);
    CHECK_EQ(EncodePersist(records, 3, blob, sizeof(blob)), size);

    static PersistRecord out[UBD_VDD_HARD_MAX_MONITORS];
    uint32_t count = 0;
    CHECK(DecodePersist(blob, size, out, &count));
    CHECK_EQ(count, 3);
    CHECK_EQ(out[0].Slot, 4);
    CHECK_EQ(out[1].Slot, 9);
    CHECK_EQ(out[2].Slot, 31);
    CHECK(std::strcmp(out[1].Monitor.DeviceId, "tablet-b") == 0);
    CHECK_EQ(out[1].Monitor.Flags, UBD_VDD_MONITOR_STANDARD_MODES);
    CHECK(ModeEquals(out[2].Monitor.Modes[0], UBD_VDD_MODE{7680, 4320, 60000}));

    // Damage is detected.
    CHECK(!DecodePersist(blob, size - 1, out, &count));
    CHECK(!DecodePersist(blob, 3, out, &count));
    CHECK(!DecodePersist(nullptr, 0, out, &count));
    blob[sizeof(PersistHeader) + 40] ^= 0x01;
    CHECK(!DecodePersist(blob, size, out, &count)); // checksum
    blob[sizeof(PersistHeader) + 40] ^= 0x01;
    blob[0] ^= 0xFF;
    CHECK(!DecodePersist(blob, size, out, &count)); // magic
    blob[0] ^= 0xFF;
    blob[4] = 2;
    CHECK(!DecodePersist(blob, size, out, &count)); // version
    blob[4] = 1;
    CHECK(DecodePersist(blob, size, out, &count));

    // Records that are invalid, repeat a device id or repeat a slot are skipped.
    records[1].Monitor = MakeAdd("TABLET-A", "dup id", 1920, 1080, 60000);
    records[2].Slot = 4; // same slot as the first
    CHECK_EQ(EncodePersist(records, 3, blob, sizeof(blob)), size);
    CHECK(DecodePersist(blob, size, out, &count));
    CHECK_EQ(count, 1);
    records[0].Monitor.Modes[0].Width = 10; // invalid mode
    CHECK_EQ(EncodePersist(records, 1, blob, sizeof(blob)), sizeof(PersistHeader) + sizeof(PersistRecord));
    CHECK(DecodePersist(blob, sizeof(PersistHeader) + sizeof(PersistRecord), out, &count));
    CHECK_EQ(count, 0);

    // An empty list round-trips.
    const size_t emptySize = EncodePersist(nullptr, 0, blob, sizeof(blob));
    CHECK_EQ(emptySize, sizeof(PersistHeader));
    CHECK(DecodePersist(blob, emptySize, out, &count));
    CHECK_EQ(count, 0);
}

int main() {
    TestDeviceIdAndName();
    TestModeLimits();
    TestNormalizeAndTargetModes();
    TestIoctlValidation();
    TestIdentity();
    TestTiming();
    TestEdid();
    TestPersist();
    std::printf("\n%d checks, %d failed\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}
