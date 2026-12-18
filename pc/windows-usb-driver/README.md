# UberDisplay Windows USB driver package (`uberdisplay_usbflt`)

A Windows kernel driver package that lets the UberDisplay host switch an
attached Android device into **Android Open Accessory (AOA)** mode **while USB
debugging is off**, by issuing the three AOA vendor control transfers (requests
51/52/53) on endpoint 0 — something no user-mode Windows path can do, because
the device's interfaces are owned by the MTP/composite drivers.

> **Status: UNVERIFIED AT RUNTIME.** Everything here has been compiled and
> passed static analysis (see [Build results](#build-results)). **No part of it
> has been installed, signed with a real certificate, loaded, or tested against
> a device.** A driver nobody has loaded is unverified; the AOA switch, the
> dg_ssudbus layering, the leave-accessory behaviour, and the WinUSB rebind are
> all reasoned designs, not observations. Treat the hardware test plan below as
> the acceptance gate.

## Contents

```
windows-usb-driver/
  include/uberdisplay_usb_ioctl.h   shared user/kernel ABI (IOCTLs + structs)
  IOCTL.md                          byte-exact ABI documentation (write a client from this)
  driver/                           KMDF lower-filter source (C)
    driver.c      DriverEntry, filter DeviceAdd, PrepareHardware, device list
    device.c      identity + mode classification (VID/PID, serial, adb iface)
    aoa.c         the ONLY three vendor transfers: AOA 51/52/53 + cycle-port
    control.c     control device, SDDL, validated IOCTL dispatcher
    registry.c    persisted configuration (service Parameters key)
    driver.h      internal types/prototypes
    uberdisplay_usbflt.inf   extension INF that adds the lower filter
    uberdisplay_usbflt.rc    version resource
  winusb-inf/uberdisplay_accessory.inf   INF-only WinUSB bind for 18D1:2D00/2D01
  build/build.ps1                   command-line x64/ARM64 build + static checks
  out/<arch>/                       build output (generated)
```

## The problem and the attach point

### Problem

An Android phone in its normal mode presents to Windows as a USB **composite
device**. The inbox `usbccgp` (USB Generic Parent) — or, on many Samsung
devices, the vendor parent `dg_ssudbus` — owns the device and spawns child PDOs
for each function (MTP, maybe RNDIS, maybe adb). None of those function drivers
expose a way for a user-mode app to send an arbitrary vendor **device-level**
control transfer on endpoint 0, which is what the AOA handshake requires:

- `51` GET_PROTOCOL (device→host, 2 bytes),
- `52` SEND_STRING (host→device, identity strings),
- `53` START (host→device, no data) — after which the device detaches and
  re-enumerates as an accessory (`18D1:2D00`/`2D01`).

With USB debugging **on**, the host can shell out to `adb` and let the device's
own accessory path run; this is the route the current host uses (see
`spec.md`, "USB via adb forward"). With debugging **off** there is no adb and no
user-mode control-transfer path, so a kernel component is required. A competing
second-screen product ships exactly such a filter driver for this reason.

### Decision: a KMDF **lower filter on the USB device stack**

We attach as a **lower filter** on the Android composite device's devnode, via
an **extension INF** (`Class=Extension`) that adds our service to the node's
filters and installs the `.sys`. Rationale:

- A lower filter's device object sits **directly above the USB bus driver**
  (`USBHUB3`/`UCX`) and **below the composite function driver**. Endpoint 0 (the
  default control pipe) is owned and serviced by the **bus driver**, not by the
  function driver, so from a lower filter we can create a `WDFUSBDEVICE` on our
  own stack and call
  `WdfUsbTargetDeviceSendControlTransferSynchronously` to place the AOA vendor
  requests on ep0 — **without touching the child interface PDOs** that
  `usbccgp`/`dg_ssudbus` expose. MTP and adb keep working.
- Because ep0 is below both composite parents, the same filter position works
  whether the function driver is `usbccgp` or `dg_ssudbus`: in both cases our
  filter is layered onto the same device node and talks to the same bus driver
  beneath it.
- An **extension INF** is the only clean way to *add* a filter to a device
  whose function driver is inbox/vendor-supplied: it **layers** on the base
  package instead of replacing the function-driver association (a primary INF
  would break MTP/adb). It is also the form that passes `infverif /u`.

### Why not the alternatives

- **Upper filter / function-level filter under usbccgp**: upper filters see the
  child-interface IRPs, not a clean device-level ep0 path, and usbccgp does not
  forward arbitrary device-level vendor URBs from above.
- **A WPD/MTP lower filter**: would bind to the MTP *interface* PDO, not the
  whole device; ep0 device-level transfers belong to the parent devnode.
- **A class lower-filter on the USB device setup class**: attaches to *every*
  USB device — too broad and a reliability/security liability. The extension
  INF matches specific Android hardware IDs instead; the driver's registry
  allow-list is a second runtime gate.

### Uncertainty (be honest)

- **dg_ssudbus**: that an extension INF layers a lower filter onto a
  dg_ssudbus-parented node, and that a `WDFUSBDEVICE` created there reaches ep0,
  is **reasoned from how the USB stack is structured, not observed.** Samsung's
  parent could behave differently (e.g. it may itself be a bus/filter that
  intercepts device requests). Must be validated on real Samsung hardware.
- **Creating a second `WDFUSBDEVICE`** on a stack whose function driver already
  has one: control transfers on the shared ep0 are expected to be allowed, but
  this is unverified against every device/host-controller combination.
- **Matching**: the exact hardware IDs that represent the "whole device" vary by
  OEM and by USB config. The INF ships examples; the real IDs must be captured
  per device (`pnputil /enum-devices`, Device Manager → Details → Hardware Ids).
- Whether a given phone offers AOA at all with debugging off is a **device**
  behaviour we cannot change.

## Build

Prerequisites actually used by `build.ps1`:

- Windows Driver Kit headers/libs (standalone "Windows Kits\10", with `km` libs
  and `wdf\kmdf` libs). **No Visual Studio WDK project integration is required**
  — the script drives `cl.exe`/`link.exe` directly, which is why it works on a
  box that has the WDK libs but not the VS driver-project VSIX.
- MSVC toolset (VS 2022 Build Tools / Community). x64 target for x64 builds;
  the **ARM64 cross compiler** (`...\bin\Hostx64\arm64\cl.exe`, VS component
  "MSVC v143 - VS 2022 C++ ARM64 build tools") for ARM64 builds.

```powershell
# both architectures (ARM64 is skipped with a message if its tools are absent)
pwsh -File build\build.ps1

# one architecture
pwsh -File build\build.ps1 -Arch x64
pwsh -File build\build.ps1 -Arch arm64

# skip the stampinf/infverif/analyze static checks
pwsh -File build\build.ps1 -Arch x64 -SkipChecks
```

Output lands in `out\<arch>\uberdisplay_usbflt.sys` (+ `.pdb`), with the stamped
INFs copied alongside.

### Build results (on the machine this was written on)

Measured, not claimed:

| Arch | Result | Detail |
|------|--------|--------|
| **x64** | **BUILT** | `cl` (MSVC 14.44) + `link` against WDK 10.0.26100 km libs and KMDF 1.33 → `uberdisplay_usbflt.sys`, ~26 KB. Links clean. |
| **ARM64** | **NOT BUILT — toolchain missing** | WDK ARM64 km + KMDF 1.33 libs are present, but the **MSVC ARM64 cross compiler is not installed** (`...\bin\Hostx64\arm64\cl.exe` absent; MSVC has only x64/x86 targets). Install the "MSVC v143 ARM64 build tools" component and re-run; the script and INF already target ARM64. |

Static checks that **did** run and pass:

- `infverif /u` (Universal) **and** `infverif /h` (WHQL) on both INFs → **0 errors**.
- MSVC `/analyze` with the WDK `DriverRecommendedRules.ruleset` and the
  `EspXEngine` SAL plugin on all five sources → **0 findings**.
- `stampinf` stamps DriverVer/arch/KMDF version into the INF.

The only compiler diagnostics are two `C4324` "structure padded due to
alignment" warnings originating **inside** the WDK header `wdfrequest.h`, not in
our code.

Not done (out of scope / needs secrets or hardware): catalog creation with a
real cert (`inf2cat`/`signtool` against a dev or EV cert), `apivalidator`
(targets UMDF), driver install, load, and any device interaction.

## Install / uninstall (for a developer who chooses to test — NOT done here)

These require a **test-signed** package and a machine in test-signing mode; see
the next section. Steps are given for completeness only.

Install the filter (layers onto a matching Android devnode):

```powershell
pnputil /add-driver out\x64\uberdisplay_usbflt.inf /install
# re-plug the device (or: disable/enable it in Device Manager) so the
# extension is applied and the lower filter attaches.
```

Install the accessory WinUSB binding (applies after AOA start):

```powershell
pnputil /add-driver winusb-inf\uberdisplay_accessory.inf /install
```

Uninstall:

```powershell
pnputil /enum-drivers                       # find the published oemNN.inf names
pnputil /delete-driver oemNN.inf /uninstall /force
```

`devcon` can also be used (`devcon classfilter`, `devcon remove`), but `pnputil`
is the supported path for extension/universal packages.

## Signing

### Development / test (what a tester would do — NOT done in this repo)

Kernel drivers will not load unless signed. For a dev box:

1. `bcdedit /set testsigning on` and reboot (puts the machine in test mode).
2. Create a self-signed test cert (`New-SelfSignedCertificate -Type CodeSigning
   -CertStoreLocation Cert:\CurrentUser\My`, or the WDK `MakeCert`), add it to
   `Root` and `TrustedPublisher` on the test machine.
3. Build a catalog: `inf2cat /driver:out\x64 /os:10_X64` then
   `signtool sign /fd sha256 /a /v out\x64\uberdisplay_usbflt.cat`.
4. Install as above.

> This repository intentionally does **not** create certificates, enable
> test-signing, or alter boot configuration.

### Production

Production kernel-mode drivers on current Windows require Microsoft's signature
obtained through **attestation/HLK submission at the Microsoft Partner Center
("Hardware Dev Center")**, using an **EV code-signing certificate** to sign in
to the dashboard. A filter that must load at boot/early needs this; there is no
cross-signing shortcut for new kernel drivers on Windows 10/11. Plan for:

- An organizational EV certificate and a Partner Center hardware account.
- A signed `.cab` submission; for a filter with no new hardware, an
  attestation-signed submission is typically sufficient, but verify current
  policy.
- Re-submission whenever the `.sys` changes.

## Known risks

- **Unverified kernel code.** It compiles and passes SAL, but has never run. Any
  kernel defect is a bugcheck (BSOD) risk. Exercise first in a VM/test machine
  with a kernel debugger attached.
- **Attach-point assumptions** (see Uncertainty): dg_ssudbus layering and the
  second-`WDFUSBDEVICE`-on-shared-ep0 approach need hardware confirmation.
- **Hardware-ID coverage.** The INF ships example IDs; real devices need their
  actual IDs added or the filter never attaches.
- **Leaving accessory mode is best-effort.** AOA has no exit request;
  `AOA_LEAVE` can only force a port cycle (`WdfUsbTargetDeviceCyclePortSync`),
  and the device decides what mode it comes back in. Often a physical re-plug is
  the only reliable return to normal. The IOCTL reports exactly what it did.
- **Security boundary.** The control device is ACL'd to SYSTEM/Admins + the
  interactive user, every IOCTL validates its buffers and ranges, and only AOA
  51/52/53 can ever reach the wire (no generic passthrough). Still, this is a
  kernel IOCTL surface reachable by the desktop user; review the SDDL choice for
  your deployment (drop the Interactive-User ACE to require elevation).
- **Signing cost/latency.** Production signing requires EV + Partner Center;
  budget time for it.

## Hardware test plan (the real acceptance gate)

Run on a dedicated test machine (ideally with a kernel debugger) for both a
Pixel-class (usbccgp) and a Samsung (dg_ssudbus) device.

1. **Install & attach.** Test-sign, `pnputil /add-driver … /install`, re-plug.
   Confirm in Device Manager the device still works (MTP visible) and the lower
   filter is present (`Upper/Lower filters` on the device, or
   `pnputil /enum-devices /stack`). **MTP/adb must be unaffected.**
2. **Enumerate.** From a user-mode client, open `\\.\UberDisplayUsbFlt`, call
   `GET_VERSION` and `ENUM_DEVICES`; verify VID/PID/serial/mode/location.
3. **Protocol.** `AOA_GET_PROTOCOL` returns ≥ 1 on an AOA-capable device with
   **debugging off**.
4. **Switch.** `AOA_SEND_STRING` (manufacturer/model/version matching the
   Android app's `accessory_filter.xml`) then `AOA_START`. Confirm the device
   re-enumerates as `18D1:2D00`/`2D01` and the Android app receives
   `USB_ACCESSORY_ATTACHED`.
5. **Bind accessory.** Install `uberdisplay_accessory.inf`; confirm WinUSB binds
   and the host can open the bulk pipes via interface GUID
   `{7F3A1C41-…}` and run the UberDisplay session.
6. **Leave.** `AOA_LEAVE`; record the actual behaviour (does the device return
   to normal, stay in accessory, or need a re-plug?). Document reality.
7. **Config.** `SET_CONFIG`/`GET_CONFIG` round-trip; reboot; confirm persistence
   from the service Parameters key. Verify allow-list gating.
8. **Robustness.** Surprise-remove during each IOCTL; fuzz IOCTL buffers
   (short/over-long/garbage) and confirm clean `STATUS_*` failures, no bugcheck.
   Run Driver Verifier (standard + DDI compliance + I/O verification) over a
   session.
9. **Both parents.** Repeat 1–8 on the Samsung device to validate the
   dg_ssudbus assumption specifically.

Only after steps 1–9 pass on real hardware should any "it works" claim be made.
