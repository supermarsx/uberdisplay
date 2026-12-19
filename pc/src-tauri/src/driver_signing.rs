//! Whether Windows will load a driver package before it is installed, found by asking Windows
//! (read-only) about the package's signature and the PC's boot state.
//!
//! A driver that Windows refuses to load installs anyway and then shows "Windows cannot verify
//! the digital signature" (Code 52) in Device Manager. To keep the owner from ending up there,
//! the Driver view and the elevated install task ask first:
//!
//! 1. The package's signature: its catalog (`.cat`) is checked with `WinVerifyTrust`
//!    (`WINTRUST_ACTION_GENERIC_VERIFY_V2`), and each driver program (`.sys`, `.dll`) is looked
//!    up in that catalog by its hash (`CryptCATAdminCalcHashFromFileHandle2`,
//!    `CryptCATGetMemberInfo`). Signed by Microsoft (hardware compatibility, attestation) loads
//!    normally; signed by any other certificate (a self-made test certificate) loads only in
//!    test mode and only when that certificate is in the computer's Trusted Root and Trusted
//!    Publishers stores; unsigned, without a catalog or with a file that does not match the
//!    catalog does not load at all.
//! 2. The boot state: test signing and memory integrity from
//!    `NtQuerySystemInformation(SystemCodeIntegrityInformation)`, Secure Boot from the
//!    registry. `bcdedit` is never run: reading it needs administrator rights, and changing it
//!    is the owner's decision.
//! 3. The two certificate stores, opened read-only.
//!
//! Nothing here changes the PC. The app never runs `bcdedit`, changes the boot configuration,
//! installs a certificate or restarts the PC: the next steps are given as text to copy.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::errors::CommandError;

pub mod codes {
    /// The package files were not found, or the package was never built.
    pub const PACKAGE_MISSING: &str = "driver.packageMissing";
    /// No catalog, no signature, or a file that does not match its catalog.
    pub const UNSIGNED: &str = "driver.unsigned";
    /// Signed for testing only, and test mode is off.
    pub const TEST_SIGNING_OFF: &str = "driver.testSigningOff";
    /// Signed for testing only, test mode is off, and Secure Boot keeps it from being turned on.
    pub const SECURE_BOOT_ON: &str = "driver.secureBootOn";
    /// Signed for testing only, and the certificate is not trusted by this PC.
    pub const CERT_NOT_TRUSTED: &str = "driver.certNotTrusted";
    /// Memory integrity is on: a warning on the checklist, never a refusal (see `evaluate`).
    pub const HVCI_BLOCKS: &str = "driver.hvciBlocks";
    /// Windows would not say whether test mode is on.
    pub const SIGNING_UNKNOWN: &str = "driver.signingUnknown";
}

/// The explanation of each code, as (code, what it means), for the error table and the report.
pub const EXPLANATIONS: &[(&str, &str)] = &[
    (codes::PACKAGE_MISSING, "The driver package files are not next to the app, or the package was never built."),
    (codes::UNSIGNED, "The driver package has no valid signature, so Windows does not load it, not even in test mode."),
    (codes::TEST_SIGNING_OFF, "The driver package is signed for testing only, and Windows test mode is off."),
    (codes::SECURE_BOOT_ON, "The driver package is signed for testing only, and Secure Boot keeps test mode from being turned on."),
    (codes::CERT_NOT_TRUSTED, "The driver package is signed for testing only with a certificate this PC does not trust."),
    (codes::HVCI_BLOCKS, "Memory integrity is on and may refuse a kernel driver that is not compatible with it."),
    (codes::SIGNING_UNKNOWN, "Windows did not say whether test mode is on, so the install is not tried."),
];

// ---------------------------------------------------------------------------------------------
// Code integrity flags
// ---------------------------------------------------------------------------------------------

/// `CodeIntegrityOptions` of `SYSTEM_CODEINTEGRITY_INFORMATION`, the public
/// `CODEINTEGRITY_OPTION_*` list (ntddk.h; Microsoft Learn, "SYSTEM_CODEINTEGRITY_INFORMATION").
/// The bits that matter for loading a driver are read into `CiFlags`; all of them stay in
/// `raw` for the report.
pub const CODEINTEGRITY_OPTION_ENABLED: u32 = 0x01;
pub const CODEINTEGRITY_OPTION_TESTSIGN: u32 = 0x02;
pub const CODEINTEGRITY_OPTION_UMCI_ENABLED: u32 = 0x04;
pub const CODEINTEGRITY_OPTION_UMCI_AUDITMODE_ENABLED: u32 = 0x08;
pub const CODEINTEGRITY_OPTION_UMCI_EXCLUSIONPATHS_ENABLED: u32 = 0x10;
pub const CODEINTEGRITY_OPTION_TEST_BUILD: u32 = 0x20;
pub const CODEINTEGRITY_OPTION_PREPRODUCTION_BUILD: u32 = 0x40;
pub const CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED: u32 = 0x80;
pub const CODEINTEGRITY_OPTION_FLIGHT_BUILD: u32 = 0x100;
pub const CODEINTEGRITY_OPTION_FLIGHTING_ENABLED: u32 = 0x200;
pub const CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED: u32 = 0x400;
pub const CODEINTEGRITY_OPTION_HVCI_KMCI_AUDITMODE_ENABLED: u32 = 0x800;
pub const CODEINTEGRITY_OPTION_HVCI_KMCI_STRICTMODE_ENABLED: u32 = 0x1000;
pub const CODEINTEGRITY_OPTION_HVCI_IUM_ENABLED: u32 = 0x2000;

/// The code integrity state of the running boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CiFlags {
    pub raw: u32,
    /// Code integrity checks drivers at all. Off only when integrity checks were turned off
    /// for this start of Windows.
    pub enabled: bool,
    /// Test signing is on for this boot: drivers signed for testing load.
    pub test_signing: bool,
    /// Programs and scripts are checked too (application control policy).
    pub umci: bool,
    /// A kernel debugger is allowed for this boot.
    pub debug_mode: bool,
    /// Drivers signed for Windows Insider (flight) builds also load.
    pub flight_signing: bool,
    /// Memory integrity (hypervisor-protected code integrity for kernel code) is enforced.
    pub hvci: bool,
    pub hvci_audit: bool,
    pub hvci_strict: bool,
}

pub fn parse_ci(raw: u32) -> CiFlags {
    CiFlags {
        raw,
        enabled: raw & CODEINTEGRITY_OPTION_ENABLED != 0,
        test_signing: raw & CODEINTEGRITY_OPTION_TESTSIGN != 0,
        umci: raw & CODEINTEGRITY_OPTION_UMCI_ENABLED != 0,
        debug_mode: raw & CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED != 0,
        flight_signing: raw & CODEINTEGRITY_OPTION_FLIGHTING_ENABLED != 0,
        hvci: raw & CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED != 0,
        hvci_audit: raw & CODEINTEGRITY_OPTION_HVCI_KMCI_AUDITMODE_ENABLED != 0,
        hvci_strict: raw & CODEINTEGRITY_OPTION_HVCI_KMCI_STRICTMODE_ENABLED != 0,
    }
}

/// Whether drivers are checked at all, in words: "on", "off: ...", plus what is relaxed.
pub fn enforcement_text(ci: Option<CiFlags>) -> String {
    let Some(ci) = ci else { return "not known: Windows did not say".to_string() };
    if !ci.enabled {
        return "off: driver signature checks are turned off for this start of Windows".to_string();
    }
    let mut relaxed = Vec::new();
    if ci.test_signing {
        relaxed.push("test mode is on");
    }
    if ci.debug_mode {
        relaxed.push("kernel debugging is allowed");
    }
    if ci.flight_signing {
        relaxed.push("Windows Insider (flight) signatures are accepted");
    }
    if relaxed.is_empty() {
        "on".to_string()
    } else {
        format!("on ({})", relaxed.join(", "))
    }
}

/// The policy in one sentence.
pub fn policy_sentence(ci: Option<CiFlags>) -> String {
    match ci {
        None => "Windows did not say which drivers it loads.".to_string(),
        Some(ci) if !ci.enabled => "Driver signature checks are off: Windows loads drivers whatever their signature.".to_string(),
        Some(ci) if ci.test_signing => "Test mode: drivers signed with a trusted test certificate also load.".to_string(),
        Some(ci) if ci.flight_signing => "This PC loads drivers signed through Microsoft, including Windows Insider (flight) signatures.".to_string(),
        Some(_) => "This PC loads only drivers signed through Microsoft.".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Packages and their files
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Package {
    /// The virtual display driver (a user-mode IddCx driver, `.dll`).
    Vdd,
    /// The USB filter driver that switches a device into accessory mode (a kernel driver, `.sys`).
    UsbFilter,
    /// The WinUSB package for a device in accessory mode: only a description and a catalog;
    /// the driver program is Windows' own `winusb.sys`.
    Accessory,
}

impl Package {
    pub const ALL: [Package; 3] = [Package::Vdd, Package::UsbFilter, Package::Accessory];

    pub fn name(self) -> &'static str {
        match self {
            Package::Vdd => "virtual display driver",
            Package::UsbFilter => "USB filter driver",
            Package::Accessory => "USB accessory driver",
        }
    }

    /// `vdd`, `usbFilter` or `accessory`, as the interface names them.
    pub fn from_name(name: &str) -> Option<Package> {
        match name {
            "vdd" => Some(Package::Vdd),
            "usbFilter" => Some(Package::UsbFilter),
            "accessory" => Some(Package::Accessory),
            _ => None,
        }
    }

    /// Runs in the kernel, where memory integrity applies. The accessory package uses
    /// Windows' own WinUSB driver, which is compatible with it.
    fn kernel(self) -> bool {
        matches!(self, Package::UsbFilter)
    }

    /// The package brings its own driver program (`.sys` or `.dll`).
    fn has_program(self) -> bool {
        !matches!(self, Package::Accessory)
    }

    /// The hardware ids the package's `.inf` installs on, to find its devices.
    pub fn hardware_ids(self) -> &'static [&'static str] {
        match self {
            Package::Vdd => &[r"Root\MttVDD", r"Root\UberDisplayVdd"],
            // An extension package: it rides on the Android devices it lists.
            Package::UsbFilter => &[r"USB\VID_18D1&PID_4EE1", r"USB\VID_18D1&PID_4EE2", r"USB\VID_04E8&PID_6860"],
            Package::Accessory => &[r"USB\VID_18D1&PID_2D00", r"USB\VID_18D1&PID_2D01&MI_00"],
        }
    }
}

/// The files of one driver package on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFiles {
    /// The description (`.inf`).
    pub inf: PathBuf,
    /// The signature catalog (`.cat`), when it is there.
    pub catalog: Option<PathBuf>,
    /// The catalog's name as the `.inf` gives it (`CatalogFile=`), when it gives one.
    pub catalog_named: Option<String>,
    /// The driver programs (`.sys`, `.dll`) next to the `.inf`.
    pub binaries: Vec<PathBuf>,
}

impl PackageFiles {
    fn names(&self) -> Vec<String> {
        let mut names = vec![file_name(&self.inf)];
        names.extend(self.catalog.iter().map(|path| file_name(path)));
        names.extend(self.binaries.iter().map(|path| file_name(path)));
        names
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The catalog an `.inf` names: `CatalogFile=`, `CatalogFile.NT=`, `CatalogFile.NTamd64=`.
pub fn catalog_name_in(inf: &str) -> Option<String> {
    inf.lines().find_map(|line| {
        let line = line.split(';').next().unwrap_or("").trim();
        let (key, value) = line.split_once('=')?;
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"').trim();
        (key == "catalogfile" || key.starts_with("catalogfile.")).then(|| value.to_string()).filter(|value| !value.is_empty())
    })
}

/// The text of an `.inf`, which may be UTF-16 or UTF-8.
fn read_inf(path: &Path) -> String {
    let Ok(bytes) = std::fs::read(path) else { return String::new() };
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The package around an `.inf`: its catalog and the driver programs next to it.
pub fn files_of(inf: &Path) -> PackageFiles {
    let dir = inf.parent().map(Path::to_path_buf).unwrap_or_default();
    let named = catalog_name_in(&read_inf(inf));
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|list| list.filter_map(|entry| entry.ok().map(|entry| entry.path())).filter(|path| path.is_file()).collect())
        .unwrap_or_default();
    entries.sort();
    let has_extension = |path: &PathBuf, wanted: &[&str]| {
        path.extension().map(|ext| ext.to_string_lossy().to_ascii_lowercase()).is_some_and(|ext| wanted.contains(&ext.as_str()))
    };
    let catalog = match &named {
        // The named catalog, and only it: another .cat next to it is not what Windows checks.
        Some(name) => entries.iter().find(|path| file_name(path).eq_ignore_ascii_case(name)).cloned(),
        None => entries.iter().find(|path| has_extension(path, &["cat"])).cloned(),
    };
    PackageFiles {
        inf: inf.to_path_buf(),
        catalog,
        catalog_named: named,
        binaries: entries.into_iter().filter(|path| has_extension(path, &["sys", "dll"])).collect(),
    }
}

fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "ARM64"
    } else {
        "x64"
    }
}

/// Where the package's `.inf` may be, relative to the app's folder, the working folder and
/// their parents. The virtual display driver is looked up where `vdd_ops` installs it from.
fn candidates(package: Package) -> Vec<PathBuf> {
    match package {
        Package::Vdd => vec![
            PathBuf::from("_vendor").join("virtual-display-driver").join("Virtual Display Driver (HDR)").join("MttVDD").join("MttVDD.inf"),
            PathBuf::from("drivers").join("vdd").join("MttVDD.inf"),
        ],
        Package::UsbFilter => vec![
            PathBuf::from("drivers").join("usbflt").join("uberdisplay_usbflt.inf"),
            PathBuf::from("windows-usb-driver").join("out").join(arch()).join("uberdisplay_usbflt.inf"),
            PathBuf::from("pc").join("windows-usb-driver").join("out").join(arch()).join("uberdisplay_usbflt.inf"),
        ],
        Package::Accessory => vec![
            PathBuf::from("drivers").join("accessory").join("uberdisplay_accessory.inf"),
            PathBuf::from("windows-usb-driver").join("out").join(arch()).join("uberdisplay_accessory.inf"),
            PathBuf::from("pc").join("windows-usb-driver").join("out").join(arch()).join("uberdisplay_accessory.inf"),
        ],
    }
}

/// The package files on this PC, when they are found.
pub fn locate(package: Package) -> Option<PackageFiles> {
    let mut roots = Vec::new();
    // The working folder first: that is where `vdd_ops` looks when it installs.
    if let Ok(dir) = std::env::current_dir() {
        roots.extend(dir.ancestors().take(7).map(Path::to_path_buf));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        roots.extend(dir.ancestors().take(7).map(Path::to_path_buf));
    }
    roots
        .iter()
        .flat_map(|root| candidates(package).into_iter().map(move |relative| root.join(relative)))
        .find(|path| path.is_file())
        .map(|inf| files_of(&inf))
}

// ---------------------------------------------------------------------------------------------
// What Windows says
// ---------------------------------------------------------------------------------------------

/// Who signed the package's catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignerInfo {
    pub subject: String,
    pub issuer: String,
    /// The top of the certificate chain.
    pub root: String,
    /// When the signature was timestamped (UTC), when it was.
    pub timestamp: Option<String>,
    /// SHA-1 thumbprints, in upper-case hexadecimal.
    pub thumbprint: String,
    pub root_thumbprint: String,
}

/// The package's signature, as `WinVerifyTrust` and its catalog say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageSignature {
    /// Signed by Microsoft (hardware compatibility or attestation): loads normally.
    MicrosoftSigned(SignerInfo),
    /// Signed by a certificate Windows does not trust for drivers, such as a test certificate.
    TestSigned(SignerInfo),
    /// The catalog has no signature.
    Unsigned,
    /// A driver program is not in the catalog or does not match its hash, or the catalog
    /// itself was changed after it was signed.
    HashMismatch { file: String },
    /// Windows refused the signature for another reason (revoked, explicitly distrusted, ...).
    Invalid { code: u32, signer: Option<SignerInfo> },
}

/// Whether a certificate is in the computer's stores. `None` when the store could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CertTrust {
    pub in_root: Option<bool>,
    pub in_trusted_publisher: Option<bool>,
}

/// Where the answers come from. The tests use a fake.
pub trait SigningProbe {
    /// Called only for a package with a catalog and at least one driver program.
    fn package_signature(&self, files: &PackageFiles) -> PackageSignature;
    /// `CodeIntegrityOptions` of the running boot, when Windows says.
    fn code_integrity(&self) -> Option<u32>;
    /// Whether Secure Boot is on, when Windows says.
    fn secure_boot(&self) -> Option<bool>;
    /// Whether the signer's root is in Trusted Root and the signer in Trusted Publishers.
    fn cert_trust(&self, signer: &SignerInfo) -> CertTrust;
    /// The state of a device with one of these hardware ids, `None` when there is none.
    fn device_problem(&self, hardware_ids: &[&str]) -> Option<DeviceNodeState>;
}

/// What Windows' device manager knows about a device the package installs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceNodeState {
    /// A device was set up with this hardware id (it may be unplugged now).
    pub installed: bool,
    /// It is attached now.
    pub present: bool,
    /// Windows started its driver.
    pub started: bool,
    /// The device manager problem code (`Code 52` and so on), when it has one.
    pub problem_code: Option<u32>,
}

/// Device manager problem codes (`CM_PROB_*`).
pub const CM_PROB_DISABLED: u32 = 22;
pub const CM_PROB_FAILED_INSTALL: u32 = 28;
pub const CM_PROB_FAILED_START: u32 = 10;
pub const CM_PROB_FAILED_ADD: u32 = 31;
pub const CM_PROB_DRIVER_FAILED_LOAD: u32 = 39;
pub const CM_PROB_UNSIGNED_DRIVER: u32 = 52;

/// A problem code in plain words: what it means and what to do.
pub fn explain_problem(code: u32, name: &str) -> (String, String) {
    match code {
        CM_PROB_UNSIGNED_DRIVER => (
            format!("Windows did not start the {name} because it could not verify the driver's signature (Code 52)."),
            "Use a package signed by Microsoft, or turn on test mode and trust the test certificate (see the steps above), then restart the PC.".to_string(),
        ),
        CM_PROB_DRIVER_FAILED_LOAD => (
            format!("Windows could not load the {name} (Code 39): its file may be missing or damaged, or it was blocked."),
            "Remove the driver on the Driver view and install it again; if it keeps failing, restart the PC.".to_string(),
        ),
        CM_PROB_FAILED_ADD => (
            format!("The {name} loaded but could not set up its device (Code 31)."),
            "Restart the PC. If it stays like this, remove the driver and install it again.".to_string(),
        ),
        CM_PROB_FAILED_START => (
            format!("The {name}'s device could not start (Code 10)."),
            "Unplug the device and plug it in again, or turn the driver off and on on the Driver view. A restart of the PC may help.".to_string(),
        ),
        CM_PROB_FAILED_INSTALL => (
            format!("The device has no driver installed (Code 28), so the {name} is not in use for it."),
            "Install the driver from the Driver view.".to_string(),
        ),
        CM_PROB_DISABLED => (
            format!("The {name}'s device is turned off in Device Manager (Code 22)."),
            "Turn it on from the Driver view, or in Device Manager with Enable device.".to_string(),
        ),
        other => (
            format!("Windows reports a problem with the {name}'s device (Code {other})."),
            "Open Device Manager and look at the device's properties for Windows' explanation.".to_string(),
        ),
    }
}

/// Whether an instance id (`USB\VID_18D1&PID_2D00\0123`) belongs to one of the hardware ids
/// (`USB\VID_18D1&PID_2D00`): its first two parts are that id, compared without case.
pub fn instance_matches(instance_id: &str, hardware_ids: &[&str]) -> bool {
    let mut parts = instance_id.splitn(3, '\\');
    let (Some(enumerator), Some(device)) = (parts.next(), parts.next()) else { return false };
    let id = format!("{enumerator}\\{device}");
    hardware_ids.iter().any(|wanted| wanted.eq_ignore_ascii_case(&id))
}

pub const TRUST_E_NOSIGNATURE: u32 = 0x800B_0100;
pub const TRUST_E_SUBJECT_FORM_UNKNOWN: u32 = 0x800B_0003;
pub const TRUST_E_PROVIDER_UNKNOWN: u32 = 0x800B_0001;
pub const TRUST_E_BAD_DIGEST: u32 = 0x8009_6010;
pub const CERT_E_EXPIRED: u32 = 0x800B_0101;
pub const CERT_E_UNTRUSTEDROOT: u32 = 0x800B_0109;
pub const CERT_E_CHAINING: u32 = 0x800B_010A;
pub const CERT_E_REVOKED: u32 = 0x800B_010C;
pub const TRUST_E_EXPLICIT_DISTRUST: u32 = 0x800B_0111;
pub const CERT_E_UNTRUSTEDTESTROOT: u32 = 0x800B_010D;

/// Signed by Microsoft for drivers: the chain ends at a Microsoft root and the signer is the
/// hardware compatibility publisher (WHQL and attestation signing both use it) or Windows itself.
pub fn is_microsoft_driver_signer(subject: &str, root: &str) -> bool {
    let root = root.to_ascii_lowercase();
    let subject = subject.to_ascii_lowercase();
    root.starts_with("microsoft root")
        && (subject.contains("microsoft windows hardware compatibility") || subject == "microsoft windows" || subject.contains("microsoft windows production"))
}

/// What a `WinVerifyTrust` result over the catalog means, with the signer it found.
pub fn classify_status(status: u32, signer: Option<SignerInfo>) -> PackageSignature {
    match (status, signer) {
        (TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN, _) => PackageSignature::Unsigned,
        (TRUST_E_BAD_DIGEST, _) => PackageSignature::HashMismatch { file: "the catalog (.cat)".to_string() },
        (CERT_E_REVOKED | TRUST_E_EXPLICIT_DISTRUST, signer) => PackageSignature::Invalid { code: status, signer },
        // Signed: trusted, or by a certificate this PC does not trust (a test certificate whose
        // root is not installed), or expired. Who signed decides.
        (0 | CERT_E_UNTRUSTEDROOT | CERT_E_CHAINING | CERT_E_EXPIRED | CERT_E_UNTRUSTEDTESTROOT, Some(signer)) => {
            if status == 0 && is_microsoft_driver_signer(&signer.subject, &signer.root) {
                PackageSignature::MicrosoftSigned(signer)
            } else {
                PackageSignature::TestSigned(signer)
            }
        }
        (_, None) if status == 0 => PackageSignature::Invalid { code: status, signer: None },
        (_, signer) => PackageSignature::Invalid { code: status, signer },
    }
}

// ---------------------------------------------------------------------------------------------
// The decision
// ---------------------------------------------------------------------------------------------

/// One line of the checklist on the Driver view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    /// `package`, `testMode`, `secureBoot`, `memoryIntegrity`, `certificate`.
    pub id: &'static str,
    pub label: &'static str,
    /// "signed for testing only", "off", "on (must be turned off ...)".
    pub state_text: String,
    /// `true` fine, `false` keeps the install from working, `None` for information or a warning.
    pub ok: Option<bool>,
    pub explanation: String,
    /// The explanation code, when the line is a problem or a warning.
    pub code: Option<&'static str>,
}

/// Something the owner can do, with the command to copy when there is one. The app never runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextStep {
    pub text: String,
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverInstallReadiness {
    pub package: Package,
    /// "virtual display driver", "USB filter driver".
    pub package_name: &'static str,
    /// Windows will load the package as things are now.
    pub can_install: bool,
    /// Why the install button is disabled; `None` when it is not.
    pub blocked_reason: Option<String>,
    pub blocked_code: Option<&'static str>,
    pub checklist: Vec<CheckItem>,
    pub signer: Option<SignerInfo>,
    pub next_steps: Vec<NextStep>,
    /// The package's file names (no folders).
    pub files: Vec<String>,
    pub code_integrity: Option<CiFlags>,
    pub secure_boot: Option<bool>,
}

fn on_off(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "on",
        Some(false) => "off",
        None => "not known",
    }
}

const WATERMARK: &str = "While test mode is on, Windows shows \"Test Mode\" in a corner of the desktop and loads drivers signed only for testing, which lowers its protection against unwanted drivers.";

fn step_secure_boot() -> NextStep {
    NextStep {
        text: "Turn off Secure Boot in the PC's firmware (UEFI) settings: in Windows Settings, open System, Recovery, Advanced startup, Restart now, then Troubleshoot, Advanced options, UEFI Firmware Settings. Set Secure Boot to Disabled, save and restart. Test mode cannot be turned on while Secure Boot is on. The app does not change this.".to_string(),
        command: None,
    }
}

fn step_test_mode_on() -> NextStep {
    NextStep {
        text: format!("Turn on test mode: open a Command Prompt as administrator, run the command below, then restart the PC. {WATERMARK} The app does not run this."),
        command: Some("bcdedit /set testsigning on".to_string()),
    }
}

fn step_test_mode_off() -> NextStep {
    NextStep {
        text: "To turn test mode off again later, run the command below as administrator and restart. Drivers signed only for testing then stop loading.".to_string(),
        command: Some("bcdedit /set testsigning off".to_string()),
    }
}

fn step_certificate(signer: &SignerInfo, trust: CertTrust) -> NextStep {
    let stores = match (trust.in_root, trust.in_trusted_publisher) {
        (Some(true), _) => "Trusted Publishers",
        (_, Some(true)) => "Trusted Root Certification Authorities",
        _ => "Trusted Root Certification Authorities and Trusted Publishers",
    };
    NextStep {
        text: format!(
            "Add the signing certificate \"{}\" (thumbprint {}) to the computer's {stores} store: run certlm.msc as administrator, right-click the store, choose All Tasks, Import, and pick the certificate file (.cer) that came with the driver. The app does not install certificates.",
            signer.subject, signer.thumbprint
        ),
        command: Some("certlm.msc".to_string()),
    }
}

fn step_signed_package(package: Package) -> NextStep {
    NextStep {
        text: format!(
            "The {} package must be signed before Windows loads it, even in test mode: sign its catalog (.cat) with a test certificate for test mode, or use a package signed by Microsoft. Installing the app again brings its signed package.",
            package.name()
        ),
        command: None,
    }
}

/// Decides whether the package can be installed now, and what to tell the owner.
///
/// Memory integrity is a warning, not a refusal: it applies to kernel drivers only (not to the
/// user-mode virtual display driver), it refuses only drivers that are not compatible with it,
/// and whether a driver is compatible cannot be read from its signature. UberDisplay's own
/// kernel driver is built to be compatible, so refusing would block a driver that loads; the
/// warning says where to look if it does not.
pub fn evaluate(probe: &dyn SigningProbe, package: Package, files: Option<&PackageFiles>) -> DriverInstallReadiness {
    let name = package.name();
    let ci = probe.code_integrity().map(parse_ci);
    let secure_boot = probe.secure_boot();
    let test_signing = ci.map(|ci| ci.test_signing);
    let hvci = ci.map(|ci| ci.hvci);

    enum Kind {
        Production,
        TestOnly,
        WillNotLoad,
    }

    let mut checklist = Vec::new();
    let mut next_steps = Vec::new();
    let mut blocked: Option<(&'static str, String)> = None;
    let mut signer_info = None;

    // ---- The package ----
    let signature = match files {
        None => Err(("not found", format!("The {name} package files were not found next to the app, so there is nothing to install."))),
        Some(files) if files.binaries.is_empty() && package.has_program() => Err((
            "not built",
            format!("The {name} package has its description ({}) but no driver program (.sys or .dll): it was not built.", file_name(&files.inf)),
        )),
        Some(files) if files.catalog.is_none() => Err((
            "no signature catalog",
            match &files.catalog_named {
                Some(named) => format!("The {name} package names the signature catalog {named}, but that file is missing, so Windows will not load the driver, not even in test mode."),
                None => format!("The {name} package has no signature catalog (.cat), so Windows will not load the driver, not even in test mode."),
            },
        )),
        Some(files) => Ok(probe.package_signature(files)),
    };
    let kind = match signature {
        Err((state, explanation)) => {
            let code = if state == "not found" || state == "not built" { codes::PACKAGE_MISSING } else { codes::UNSIGNED };
            checklist.push(CheckItem { id: "package", label: "Driver package", state_text: state.to_string(), ok: Some(false), explanation: explanation.clone(), code: Some(code) });
            blocked = Some((code, explanation));
            if code == codes::UNSIGNED {
                next_steps.push(step_signed_package(package));
            } else {
                next_steps.push(NextStep { text: "Install the app again so the driver package is next to it, or build the driver package, then check again.".to_string(), command: None });
            }
            Kind::WillNotLoad
        }
        Ok(PackageSignature::MicrosoftSigned(signer)) => {
            checklist.push(CheckItem {
                id: "package",
                label: "Driver package",
                state_text: "signed by Microsoft".to_string(),
                ok: Some(true),
                explanation: format!("Signed by {} through {}. Windows loads it normally.", signer.subject, signer.issuer),
                code: None,
            });
            signer_info = Some(signer);
            Kind::Production
        }
        Ok(PackageSignature::TestSigned(signer)) => {
            checklist.push(CheckItem {
                id: "package",
                label: "Driver package",
                state_text: "signed for testing only".to_string(),
                ok: None,
                explanation: format!(
                    "Signed by \"{}\" (issued by \"{}\"), a certificate Windows does not trust for drivers. Windows loads it only in test mode, and only when this PC trusts that certificate.",
                    signer.subject, signer.issuer
                ),
                code: None,
            });
            signer_info = Some(signer);
            Kind::TestOnly
        }
        Ok(other) => {
            let (state, explanation) = match &other {
                PackageSignature::Unsigned => ("unsigned".to_string(), format!("The {name} package's catalog has no signature, so Windows will not load the driver, not even in test mode.")),
                PackageSignature::HashMismatch { file } => (
                    "does not match its signature".to_string(),
                    format!("In the {name} package, {file} does not match the signed catalog: a file was changed or replaced after signing. Windows will not load the driver."),
                ),
                PackageSignature::Invalid { code, .. } => (
                    "signature refused".to_string(),
                    format!("Windows refused the {name} package's signature (0x{code:08X}): the certificate may be revoked or distrusted. Windows will not load the driver."),
                ),
                _ => unreachable!(),
            };
            if let PackageSignature::Invalid { signer: Some(signer), .. } = &other {
                signer_info = Some(signer.clone());
            }
            checklist.push(CheckItem { id: "package", label: "Driver package", state_text: state, ok: Some(false), explanation: explanation.clone(), code: Some(codes::UNSIGNED) });
            blocked = Some((codes::UNSIGNED, explanation));
            next_steps.push(step_signed_package(package));
            Kind::WillNotLoad
        }
    };

    // ---- Test mode and Secure Boot ----
    match kind {
        Kind::Production => {
            checklist.push(CheckItem {
                id: "testMode",
                label: "Test mode",
                state_text: format!("{} (not needed)", on_off(test_signing)),
                ok: Some(true),
                explanation: "A driver signed by Microsoft does not need test mode.".to_string(),
                code: None,
            });
            checklist.push(CheckItem {
                id: "secureBoot",
                label: "Secure Boot",
                state_text: on_off(secure_boot).to_string(),
                ok: Some(true),
                explanation: "Secure Boot does not keep a driver signed by Microsoft from loading.".to_string(),
                code: None,
            });
        }
        Kind::TestOnly => {
            let secure_blocks = test_signing != Some(true) && secure_boot == Some(true);
            checklist.push(CheckItem {
                id: "testMode",
                label: "Test mode",
                state_text: on_off(test_signing).to_string(),
                ok: Some(test_signing == Some(true)),
                explanation: match test_signing {
                    Some(true) => format!("Test mode is on for this start of Windows, so drivers signed for testing load. {WATERMARK}"),
                    Some(false) => "Test mode is off, so Windows does not load drivers signed only for testing.".to_string(),
                    None => "Windows did not say whether test mode is on, so the install is not tried.".to_string(),
                },
                code: if test_signing == Some(true) { None } else if test_signing.is_none() { Some(codes::SIGNING_UNKNOWN) } else { Some(codes::TEST_SIGNING_OFF) },
            });
            checklist.push(CheckItem {
                id: "secureBoot",
                label: "Secure Boot",
                state_text: if secure_blocks {
                    "on (must be turned off in the firmware settings before test mode can be enabled)".to_string()
                } else {
                    on_off(secure_boot).to_string()
                },
                ok: Some(!secure_blocks),
                explanation: if secure_blocks {
                    "Windows ignores the test mode setting while Secure Boot is on.".to_string()
                } else if test_signing == Some(true) {
                    "Test mode is on, so Secure Boot is not in the way.".to_string()
                } else {
                    "Secure Boot is not in the way of turning test mode on.".to_string()
                },
                code: secure_blocks.then_some(codes::SECURE_BOOT_ON),
            });
            if secure_blocks {
                next_steps.push(step_secure_boot());
            }
            if test_signing != Some(true) {
                next_steps.push(step_test_mode_on());
                blocked = Some(if secure_blocks {
                    (codes::SECURE_BOOT_ON, format!("The {name} package is signed for testing only. Test mode is off, and Secure Boot is on, so test mode cannot be turned on until Secure Boot is turned off in the firmware settings."))
                } else if test_signing.is_none() {
                    (codes::SIGNING_UNKNOWN, format!("The {name} package is signed for testing only, and Windows did not say whether test mode is on, so the install is not tried."))
                } else {
                    (codes::TEST_SIGNING_OFF, format!("The {name} package is signed for testing only, and Windows test mode is off, so the driver would not start."))
                });
            }
        }
        Kind::WillNotLoad => {
            checklist.push(CheckItem {
                id: "testMode",
                label: "Test mode",
                state_text: on_off(test_signing).to_string(),
                ok: None,
                explanation: "Test mode does not help a package without a valid signature.".to_string(),
                code: None,
            });
            checklist.push(CheckItem { id: "secureBoot", label: "Secure Boot", state_text: on_off(secure_boot).to_string(), ok: None, explanation: String::new(), code: None });
        }
    }

    // ---- Memory integrity ----
    checklist.push(CheckItem {
        id: "memoryIntegrity",
        label: "Memory integrity",
        state_text: on_off(hvci).to_string(),
        ok: if hvci == Some(true) && package.kernel() { None } else { Some(true) },
        explanation: if !package.kernel() {
            "Memory integrity applies to kernel drivers; this driver runs in user mode.".to_string()
        } else if hvci == Some(true) {
            "Memory integrity (Core isolation) is on. It refuses kernel drivers that are not compatible with it; UberDisplay's driver is built to be compatible. If the driver does not start after installing, Device Manager says why, and memory integrity can be turned off under Windows Security, Device security, Core isolation.".to_string()
        } else {
            "Memory integrity is not in the way.".to_string()
        },
        code: (hvci == Some(true) && package.kernel()).then_some(codes::HVCI_BLOCKS),
    });

    // ---- The test certificate ----
    if let (Kind::TestOnly, Some(signer)) = (&kind, &signer_info) {
        let trust = probe.cert_trust(signer);
        let trusted = trust.in_root == Some(true) && trust.in_trusted_publisher == Some(true);
        let state_text = match (trust.in_root, trust.in_trusted_publisher) {
            (Some(true), Some(true)) => "trusted by this PC".to_string(),
            (Some(false), Some(false)) => "not in Trusted Root or Trusted Publishers".to_string(),
            (Some(false), _) => "not in Trusted Root".to_string(),
            (_, Some(false)) => "not in Trusted Publishers".to_string(),
            _ => "not known".to_string(),
        };
        checklist.push(CheckItem {
            id: "certificate",
            label: "Test certificate",
            state_text,
            ok: Some(trusted),
            explanation: format!(
                "Test mode loads the driver only when its certificate (\"{}\", thumbprint {}) is in the computer's Trusted Root Certification Authorities and Trusted Publishers stores.",
                signer.subject, signer.thumbprint
            ),
            code: (!trusted).then_some(codes::CERT_NOT_TRUSTED),
        });
        if !trusted {
            next_steps.push(step_certificate(signer, trust));
            if blocked.is_none() {
                blocked = Some((codes::CERT_NOT_TRUSTED, format!("The {name} package is signed for testing only with a certificate this PC does not trust, so the driver would not start.")));
            }
        }
        next_steps.push(step_test_mode_off());
    }

    let (blocked_code, blocked_reason) = match blocked {
        Some((code, reason)) => (Some(code), Some(reason)),
        None => (None, None),
    };
    DriverInstallReadiness {
        package,
        package_name: name,
        can_install: blocked_reason.is_none(),
        blocked_reason,
        blocked_code,
        checklist,
        signer: signer_info,
        next_steps,
        files: files.map(PackageFiles::names).unwrap_or_default(),
        code_integrity: ci,
        secure_boot,
    }
}

/// The refusal as an explained error, when the package cannot be installed now.
pub fn to_error(readiness: &DriverInstallReadiness) -> Option<CommandError> {
    let reason = readiness.blocked_reason.clone()?;
    let code = readiness.blocked_code.unwrap_or(codes::UNSIGNED);
    let hint = readiness
        .next_steps
        .iter()
        .map(|step| match &step.command {
            Some(command) => format!("{} ({command})", step.text),
            None => step.text.clone(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut detail = format!(
        "Code integrity options: {}; Secure Boot: {}",
        readiness.code_integrity.map(|ci| format!("0x{:08X}", ci.raw)).unwrap_or_else(|| "not known".to_string()),
        on_off(readiness.secure_boot)
    );
    if let Some(signer) = &readiness.signer {
        detail.push_str(&format!("; signer: {} (issuer {}, root {}, thumbprint {})", signer.subject, signer.issuer, signer.root, signer.thumbprint));
    }
    if !readiness.files.is_empty() {
        detail.push_str(&format!("; files: {}", readiness.files.join(", ")));
    }
    Some(
        CommandError::new(code, format!("{reason} Nothing was installed."))
            .with_hint(if hint.is_empty() { "Check the Driver view for what is needed.".to_string() } else { hint })
            .with_detail(detail),
    )
}

/// The checklist for a package on this PC as it is now. Read-only.
pub fn current(package: Package) -> DriverInstallReadiness {
    evaluate(&platform::System, package, locate(package).as_ref())
}

/// For the elevated install task, right before it installs: refuses when Windows would not
/// load the package (defence in depth; the Driver view already disables the button).
pub fn require_installable(package: Package) -> Result<(), CommandError> {
    match to_error(&current(package)) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The real code integrity options and Secure Boot state, for the diagnostics report.
pub fn boot_state() -> (Option<CiFlags>, Option<bool>) {
    use platform::System;
    (System.code_integrity().map(parse_ci), System.secure_boot())
}

// ---------------------------------------------------------------------------------------------
// The "Driver signing" panel
// ---------------------------------------------------------------------------------------------

/// One UberDisplay driver on the "Driver signing" panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverSigningRow {
    pub package: Package,
    pub name: &'static str,
    /// `microsoft`, `test`, `unsigned` or `missing`.
    pub signature_kind: &'static str,
    /// "Microsoft-signed", "test-signed by UberDisplay Test", "unsigned", "not found".
    pub signature: String,
    pub signer: Option<SignerInfo>,
    /// For a test-signed package: its certificate is in Trusted Root and Trusted Publishers.
    pub certificate_trusted: Option<bool>,
    /// Windows would load the package as this PC is set up now.
    pub would_load: bool,
    pub device: Option<DeviceNodeState>,
    pub what_this_means: String,
    pub next_step: Option<NextStep>,
}

/// Everything the "Driver signing" panel, Diagnostics and the report show. Read-only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningStatus {
    pub code_integrity: Option<CiFlags>,
    /// Driver signature checks are on.
    pub enforcement: Option<bool>,
    /// "on", "on (test mode is on)", "off: ...".
    pub enforcement_text: String,
    pub test_mode: Option<bool>,
    pub secure_boot: Option<bool>,
    pub memory_integrity: Option<bool>,
    /// "This PC loads only drivers signed through Microsoft."
    pub policy: String,
    pub drivers: Vec<DriverSigningRow>,
}

fn signing_row(probe: &dyn SigningProbe, package: Package, files: Option<&PackageFiles>) -> DriverSigningRow {
    let name = package.name();
    let readiness = evaluate(probe, package, files);
    let line = |id: &str| readiness.checklist.iter().find(|line| line.id == id);
    let package_state = line("package").map(|line| line.state_text.clone()).unwrap_or_default();
    let (signature_kind, signature) = match (package_state.as_str(), &readiness.signer) {
        ("signed by Microsoft", _) => ("microsoft", "Microsoft-signed".to_string()),
        ("signed for testing only", Some(signer)) => ("test", format!("test-signed by {}", signer.subject)),
        ("not found" | "not built", _) => ("missing", package_state.clone()),
        _ => ("unsigned", package_state.clone()),
    };
    let certificate_trusted = line("certificate").and_then(|line| line.ok);
    let device = probe.device_problem(package.hardware_ids());
    let first_step = readiness.next_steps.first().cloned();
    let (what_this_means, next_step) = match device {
        Some(DeviceNodeState { problem_code: Some(code), .. }) => {
            let (meaning, step) = explain_problem(code, name);
            // For Code 52 the steps of the checklist say exactly what to change.
            let step = if code == CM_PROB_UNSIGNED_DRIVER { first_step.unwrap_or(NextStep { text: step, command: None }) } else { NextStep { text: step, command: None } };
            (meaning, Some(step))
        }
        Some(DeviceNodeState { installed: true, present: true, started: true, .. }) => (format!("The {name} is installed and Windows started it."), None),
        Some(DeviceNodeState { installed: true, present: false, .. }) => (
            format!("The {name} is installed; its device is not attached now, so Windows has not started it."),
            None,
        ),
        Some(DeviceNodeState { installed: true, .. }) => (format!("The {name} is installed, but Windows has not started it yet."), first_step),
        _ if readiness.can_install => (format!("The {name} is not installed. Windows would load it as this PC is set up now."), None),
        _ => (
            format!("The {name} is not installed. {}", readiness.blocked_reason.clone().unwrap_or_default()).trim().to_string(),
            first_step,
        ),
    };
    DriverSigningRow {
        package,
        name,
        signature_kind,
        signature,
        signer: readiness.signer.clone(),
        certificate_trusted,
        would_load: readiness.can_install,
        device,
        what_this_means,
        next_step,
    }
}

/// The panel over any probe and package files; `signing_status` uses this PC's.
pub fn signing_status_with(probe: &dyn SigningProbe, packages: &[(Package, Option<PackageFiles>)]) -> SigningStatus {
    let ci = probe.code_integrity().map(parse_ci);
    SigningStatus {
        code_integrity: ci,
        enforcement: ci.map(|ci| ci.enabled),
        enforcement_text: enforcement_text(ci),
        test_mode: ci.map(|ci| ci.test_signing),
        secure_boot: probe.secure_boot(),
        memory_integrity: ci.map(|ci| ci.hvci),
        policy: policy_sentence(ci),
        drivers: packages.iter().map(|(package, files)| signing_row(probe, *package, files.as_ref())).collect(),
    }
}

/// The "Driver signing" panel for this PC as it is now. Read-only.
pub fn signing_status() -> SigningStatus {
    let packages: Vec<(Package, Option<PackageFiles>)> = Package::ALL.iter().map(|package| (*package, locate(*package))).collect();
    signing_status_with(&platform::System, &packages)
}

/// The panel as plain text for the diagnostics report. Names no folders and no serials.
pub fn report_section(status: &SigningStatus) -> String {
    let mut text = String::from("Driver signing\n");
    text.push_str(&format!(
        "  Signature checks: {}\n  Code integrity options: {}\n  Test mode: {}\n  Secure Boot: {}\n  Memory integrity: {}\n  Policy: {}\n",
        status.enforcement_text,
        status.code_integrity.map(|ci| format!("0x{:08X}", ci.raw)).unwrap_or_else(|| "not known".to_string()),
        on_off(status.test_mode),
        on_off(status.secure_boot),
        on_off(status.memory_integrity),
        status.policy
    ));
    for row in &status.drivers {
        text.push_str(&format!("  {}: {}", row.name, row.signature));
        if let Some(trusted) = row.certificate_trusted {
            text.push_str(if trusted { ", certificate trusted" } else { ", certificate not trusted" });
        }
        match row.device {
            Some(device) if device.installed => {
                text.push_str(&format!(
                    ", installed, {}{}",
                    if device.started { "started" } else if device.present { "not started" } else { "not attached" },
                    device.problem_code.map(|code| format!(", Code {code}")).unwrap_or_default()
                ));
            }
            _ => text.push_str(", not installed"),
        }
        text.push_str(&format!("\n    {}\n", row.what_this_means));
        if let Some(step) = &row.next_step {
            text.push_str(&format!("    Next: {}{}\n", step.text, step.command.as_ref().map(|command| format!(" [{command}]")).unwrap_or_default()));
        }
    }
    text
}

/// `YYYY-MM-DD HH:MM:SS UTC` from a Windows file time (100 ns since 1601).
pub fn file_time_text(ticks: u64) -> Option<String> {
    let seconds = (ticks / 10_000_000).checked_sub(11_644_473_600)? as i64;
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", rest / 3600, rest % 3600 / 60, rest % 60))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect()
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    use windows::core::{s, w, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_Status, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Locate_DevNodeW, CM_DEVNODE_STATUS_FLAGS,
        CM_GETIDLIST_FILTER_ENUMERATOR, CM_LOCATE_DEVNODE_PHANTOM, CM_PROB, CR_SUCCESS, DN_HAS_PROBLEM, DN_STARTED,
    };
    use windows::Win32::Foundation::{BOOL, HANDLE, HWND, INVALID_HANDLE_VALUE};
    use windows::Win32::Security::Cryptography::Catalog::{
        CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2, CryptCATAdminReleaseContext, CryptCATClose, CryptCATGetMemberInfo,
        CryptCATOpen, CRYPTCAT_OPEN_EXISTING, CRYPTCAT_VERSION,
    };
    use windows::Win32::Security::Cryptography::{
        CertCloseStore, CertFindCertificateInStore, CertFreeCertificateContext, CertGetCertificateContextProperty, CertGetNameStringW, CertOpenStore,
        CERT_CONTEXT, CERT_FIND_SHA1_HASH, CERT_NAME_ISSUER_FLAG, CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_OPEN_STORE_FLAGS, CERT_QUERY_ENCODING_TYPE,
        CERT_SHA1_HASH_PROP_ID, CERT_STORE_OPEN_EXISTING_FLAG, CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_LOCAL_MACHINE_ID,
        CRYPT_INTEGER_BLOB, HCRYPTPROV_LEGACY, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };
    use windows::Win32::Security::WinTrust::{
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA,
        WINTRUST_DATA_PROVIDER_FLAGS, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE,
        WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

    use super::{classify_status, file_name, hex, CertTrust, DeviceNodeState, PackageFiles, PackageSignature, SignerInfo, SigningProbe};

    /// `SystemCodeIntegrityInformation`.
    const SYSTEM_CODE_INTEGRITY_INFORMATION: u32 = 103;
    /// `CERT_SYSTEM_STORE_LOCATION_SHIFT`.
    const LOCATION_SHIFT: u32 = 16;

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    fn text(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn name_of(cert: *const CERT_CONTEXT, flags: u32) -> String {
        let length = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, None);
        if length <= 1 {
            return String::new();
        }
        let mut buffer = vec![0u16; length as usize];
        let written = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, Some(&mut buffer));
        String::from_utf16_lossy(&buffer[..(written as usize).saturating_sub(1)])
    }

    unsafe fn thumbprint(cert: *const CERT_CONTEXT) -> String {
        let mut hash = [0u8; 20];
        let mut size = hash.len() as u32;
        match CertGetCertificateContextProperty(cert, CERT_SHA1_HASH_PROP_ID, Some(hash.as_mut_ptr() as *mut c_void), &mut size) {
            Ok(()) => hex(&hash[..size as usize]),
            Err(_) => String::new(),
        }
    }

    /// The signer of a verified file, read from the state `WinVerifyTrust` kept.
    unsafe fn signer_of(state: HANDLE) -> Option<SignerInfo> {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, BOOL(0), 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let chain = std::slice::from_raw_parts((*signer).pasCertChain, (*signer).csCertChain as usize);
        let leaf = chain[0].pCert;
        let root = chain[chain.len() - 1].pCert;
        if leaf.is_null() || root.is_null() {
            return None;
        }
        let timestamp = ((*signer).csCounterSigners > 0)
            .then(|| {
                let time = (*signer).sftVerifyAsOf;
                super::file_time_text(((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64)
            })
            .flatten();
        Some(SignerInfo {
            subject: name_of(leaf, 0),
            issuer: name_of(leaf, CERT_NAME_ISSUER_FLAG),
            root: name_of(root, 0),
            timestamp,
            thumbprint: thumbprint(leaf),
            root_thumbprint: thumbprint(root),
        })
    }

    /// `WinVerifyTrust` over one file (a `.cat` is recognised by its own format), without
    /// network access and without any window. Gives the result and the signer.
    fn verify(path: &Path) -> (u32, Option<SignerInfo>) {
        let path = wide(path);
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR::from_raw(path.as_ptr()),
            hFile: HANDLE::default(),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(WTD_CACHE_ONLY_URL_RETRIEVAL.0 | WTD_REVOCATION_CHECK_NONE.0),
            ..Default::default()
        };
        data.Anonymous.pFile = &mut file;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        unsafe {
            let status = WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as *mut c_void) as u32;
            let signer = signer_of(data.hWVTStateData);
            data.dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as *mut c_void);
            (status, signer)
        }
    }

    /// Whether `file` is in `catalog` with the hash it has now. `None` when the catalog cannot
    /// be opened or the file cannot be read.
    fn member_of(catalog: &Path, file: &Path) -> Option<bool> {
        let opened = std::fs::File::open(file).ok()?;
        let handle = HANDLE(opened.as_raw_handle() as isize);
        let catalog = wide(catalog);
        unsafe {
            let cat = CryptCATOpen(PCWSTR::from_raw(catalog.as_ptr()), CRYPTCAT_OPEN_EXISTING, 0, CRYPTCAT_VERSION(0), 0);
            if cat.is_invalid() || cat == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut found = false;
            // A catalog lists SHA-256 tags (version 2) or SHA-1 tags (version 1).
            for algorithm in [w!("SHA256"), w!("SHA1")] {
                let mut admin: isize = 0;
                if CryptCATAdminAcquireContext2(&mut admin, None, algorithm, None, 0).is_err() {
                    continue;
                }
                let mut size = 0u32;
                let _ = CryptCATAdminCalcHashFromFileHandle2(admin, handle, &mut size, None, 0);
                if size == 0 || size > 64 {
                    size = 64;
                }
                let mut hash = vec![0u8; size as usize];
                let computed = CryptCATAdminCalcHashFromFileHandle2(admin, handle, &mut size, Some(hash.as_mut_ptr()), 0).is_ok();
                CryptCATAdminReleaseContext(admin, 0);
                if !computed {
                    continue;
                }
                let tag = text(&hex(&hash[..size as usize]));
                if !CryptCATGetMemberInfo(cat, PCWSTR::from_raw(tag.as_ptr())).is_null() {
                    found = true;
                    break;
                }
            }
            CryptCATClose(cat);
            Some(found)
        }
    }

    fn in_store(store: &str, thumbprint: &str) -> Option<bool> {
        let bytes: Vec<u8> = (0..thumbprint.len())
            .step_by(2)
            .filter_map(|at| thumbprint.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
            .collect();
        if bytes.len() != 20 {
            return None;
        }
        let name = text(store);
        unsafe {
            let flags = CERT_OPEN_STORE_FLAGS((CERT_SYSTEM_STORE_LOCAL_MACHINE_ID << LOCATION_SHIFT) | CERT_STORE_READONLY_FLAG.0 | CERT_STORE_OPEN_EXISTING_FLAG.0);
            let handle = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, CERT_QUERY_ENCODING_TYPE(0), HCRYPTPROV_LEGACY(0), flags, Some(name.as_ptr() as *const c_void)).ok()?;
            let blob = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 };
            let found = CertFindCertificateInStore(
                handle,
                CERT_QUERY_ENCODING_TYPE(X509_ASN_ENCODING.0 | PKCS_7_ASN_ENCODING.0),
                0,
                CERT_FIND_SHA1_HASH,
                Some(&blob as *const _ as *const c_void),
                None,
            );
            let present = !found.is_null();
            if present {
                let _ = CertFreeCertificateContext(Some(found));
            }
            let _ = CertCloseStore(handle, 0);
            Some(present)
        }
    }

    pub struct System;

    impl SigningProbe for System {
        fn package_signature(&self, files: &PackageFiles) -> PackageSignature {
            let Some(catalog) = files.catalog.as_deref() else { return PackageSignature::Unsigned };
            let (status, signer) = verify(catalog);
            let verdict = classify_status(status, signer);
            if !matches!(verdict, PackageSignature::MicrosoftSigned(_) | PackageSignature::TestSigned(_)) {
                return verdict;
            }
            // The driver programs must be in the catalog; a package without one (WinUSB) is
            // checked by its description instead.
            let members = if files.binaries.is_empty() { std::slice::from_ref(&files.inf) } else { files.binaries.as_slice() };
            for binary in members {
                match member_of(catalog, binary) {
                    Some(true) => {}
                    Some(false) => return PackageSignature::HashMismatch { file: file_name(binary) },
                    None => return PackageSignature::Invalid { code: super::TRUST_E_SUBJECT_FORM_UNKNOWN, signer: None },
                }
            }
            verdict
        }

        fn code_integrity(&self) -> Option<u32> {
            type Query = unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;
            #[repr(C)]
            struct Information {
                length: u32,
                options: u32,
            }
            unsafe {
                let module = GetModuleHandleW(w!("ntdll.dll")).ok()?;
                let address = GetProcAddress(module, s!("NtQuerySystemInformation"))?;
                let query: Query = std::mem::transmute(address);
                let mut information = Information { length: std::mem::size_of::<Information>() as u32, options: 0 };
                let mut returned = 0u32;
                let status = query(
                    SYSTEM_CODE_INTEGRITY_INFORMATION,
                    &mut information as *mut _ as *mut c_void,
                    std::mem::size_of::<Information>() as u32,
                    &mut returned,
                );
                (status >= 0).then_some(information.options)
            }
        }

        fn secure_boot(&self) -> Option<bool> {
            let mut value = 0u32;
            let mut size = 4u32;
            unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    w!(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State"),
                    w!("UEFISecureBootEnabled"),
                    RRF_RT_REG_DWORD,
                    None,
                    Some(&mut value as *mut _ as *mut c_void),
                    Some(&mut size),
                )
                .is_ok()
                .then_some(value != 0)
            }
        }

        fn cert_trust(&self, signer: &SignerInfo) -> CertTrust {
            CertTrust { in_root: in_store("Root", &signer.root_thumbprint), in_trusted_publisher: in_store("TrustedPublisher", &signer.thumbprint) }
        }

        fn device_problem(&self, hardware_ids: &[&str]) -> Option<DeviceNodeState> {
            let mut enumerators: Vec<String> = hardware_ids.iter().filter_map(|id| id.split('\\').next()).map(str::to_ascii_uppercase).collect();
            enumerators.dedup();
            // The most telling device first: one with a problem, then one that is attached.
            let rank = |state: &DeviceNodeState| (state.problem_code.is_some(), state.present, state.started);
            let mut best: Option<DeviceNodeState> = None;
            for enumerator in enumerators {
                let filter = text(&enumerator);
                unsafe {
                    let mut size = 0u32;
                    if CM_Get_Device_ID_List_SizeW(&mut size, PCWSTR::from_raw(filter.as_ptr()), CM_GETIDLIST_FILTER_ENUMERATOR) != CR_SUCCESS || size == 0 {
                        continue;
                    }
                    let mut buffer = vec![0u16; size as usize];
                    if CM_Get_Device_ID_ListW(PCWSTR::from_raw(filter.as_ptr()), &mut buffer, CM_GETIDLIST_FILTER_ENUMERATOR) != CR_SUCCESS {
                        continue;
                    }
                    for id in buffer.split(|unit| *unit == 0).filter(|id| !id.is_empty()) {
                        if !super::instance_matches(&String::from_utf16_lossy(id), hardware_ids) {
                            continue;
                        }
                        let wide_id: Vec<u16> = id.iter().copied().chain(std::iter::once(0)).collect();
                        let mut node = 0u32;
                        // A device that is not attached now is still found ("phantom").
                        if CM_Locate_DevNodeW(&mut node, PCWSTR::from_raw(wide_id.as_ptr()), CM_LOCATE_DEVNODE_PHANTOM) != CR_SUCCESS {
                            continue;
                        }
                        let mut status = CM_DEVNODE_STATUS_FLAGS(0);
                        let mut problem = CM_PROB(0);
                        let state = if CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) == CR_SUCCESS {
                            DeviceNodeState {
                                installed: true,
                                present: true,
                                started: status.0 & DN_STARTED.0 != 0,
                                problem_code: (status.0 & DN_HAS_PROBLEM.0 != 0).then_some(problem.0),
                            }
                        } else {
                            DeviceNodeState { installed: true, present: false, started: false, problem_code: None }
                        };
                        if best.as_ref().map_or(true, |previous| rank(&state) > rank(previous)) {
                            best = Some(state);
                        }
                    }
                }
            }
            best
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{CertTrust, DeviceNodeState, PackageFiles, PackageSignature, SignerInfo, SigningProbe};

    pub struct System;

    impl SigningProbe for System {
        fn package_signature(&self, _files: &PackageFiles) -> PackageSignature {
            PackageSignature::Unsigned
        }
        fn device_problem(&self, _hardware_ids: &[&str]) -> Option<DeviceNodeState> {
            None
        }
        fn code_integrity(&self) -> Option<u32> {
            None
        }
        fn secure_boot(&self) -> Option<bool> {
            None
        }
        fn cert_trust(&self, _signer: &SignerInfo) -> CertTrust {
            CertTrust::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        signature: PackageSignature,
        ci: Option<u32>,
        secure_boot: Option<bool>,
        trust: CertTrust,
        device: Option<DeviceNodeState>,
    }

    impl SigningProbe for Fake {
        fn device_problem(&self, _hardware_ids: &[&str]) -> Option<DeviceNodeState> {
            self.device
        }
        fn package_signature(&self, _files: &PackageFiles) -> PackageSignature {
            self.signature.clone()
        }
        fn code_integrity(&self) -> Option<u32> {
            self.ci
        }
        fn secure_boot(&self) -> Option<bool> {
            self.secure_boot
        }
        fn cert_trust(&self, _signer: &SignerInfo) -> CertTrust {
            self.trust
        }
    }

    fn signer(subject: &str, issuer: &str, root: &str) -> SignerInfo {
        SignerInfo {
            subject: subject.into(),
            issuer: issuer.into(),
            root: root.into(),
            timestamp: Some("2026-01-02 03:04:05 UTC".into()),
            thumbprint: "AB".repeat(20),
            root_thumbprint: "CD".repeat(20),
        }
    }

    fn microsoft() -> PackageSignature {
        PackageSignature::MicrosoftSigned(signer(
            "Microsoft Windows Hardware Compatibility Publisher",
            "Microsoft Windows Third Party Component CA 2014",
            "Microsoft Root Certificate Authority 2010",
        ))
    }

    fn test_signed() -> PackageSignature {
        PackageSignature::TestSigned(signer("UberDisplay Test", "UberDisplay Test", "UberDisplay Test"))
    }

    fn package() -> PackageFiles {
        PackageFiles {
            inf: PathBuf::from("pkg/uberdisplay_usbflt.inf"),
            catalog: Some(PathBuf::from("pkg/uberdisplay_usbflt.cat")),
            catalog_named: Some("uberdisplay_usbflt.cat".into()),
            binaries: vec![PathBuf::from("pkg/uberdisplay_usbflt.sys")],
        }
    }

    const TRUSTED: CertTrust = CertTrust { in_root: Some(true), in_trusted_publisher: Some(true) };
    const UNTRUSTED: CertTrust = CertTrust { in_root: Some(false), in_trusted_publisher: Some(false) };
    const ENABLED: u32 = CODEINTEGRITY_OPTION_ENABLED;
    const TEST_MODE: u32 = CODEINTEGRITY_OPTION_ENABLED | CODEINTEGRITY_OPTION_TESTSIGN;

    fn look(signature: PackageSignature, ci: Option<u32>, secure_boot: Option<bool>, trust: CertTrust) -> DriverInstallReadiness {
        evaluate(&Fake { signature, ci, secure_boot, trust, device: None }, Package::UsbFilter, Some(&package()))
    }

    fn item<'a>(readiness: &'a DriverInstallReadiness, id: &str) -> &'a CheckItem {
        readiness.checklist.iter().find(|item| item.id == id).unwrap_or_else(|| panic!("no {id} line"))
    }

    #[test]
    fn the_code_integrity_flags_are_read_from_the_options_word() {
        let plain = parse_ci(0x0000_0001);
        assert!(plain.enabled && !plain.test_signing && !plain.hvci && !plain.debug_mode);
        let test = parse_ci(0x0000_0003);
        assert!(test.enabled && test.test_signing);
        let hvci = parse_ci(0x0000_2401);
        assert!(hvci.hvci && !hvci.hvci_audit && !hvci.test_signing);
        let all = parse_ci(0x1C83);
        assert!(all.test_signing && all.debug_mode && all.hvci && all.hvci_audit && all.hvci_strict);
        assert_eq!(all.raw, 0x1C83);
    }

    #[test]
    fn a_microsoft_signed_package_installs_in_any_mode() {
        for (ci, secure) in [(Some(ENABLED), Some(true)), (Some(TEST_MODE), Some(false)), (None, None)] {
            let readiness = look(microsoft(), ci, secure, UNTRUSTED);
            assert!(readiness.can_install, "{ci:?} {secure:?}");
            assert_eq!(item(&readiness, "package").state_text, "signed by Microsoft");
            assert!(readiness.checklist.iter().all(|line| line.id != "certificate"));
            assert!(readiness.next_steps.is_empty());
        }
    }

    #[test]
    fn a_test_signed_package_installs_in_test_mode_with_its_certificate_trusted() {
        let readiness = look(test_signed(), Some(TEST_MODE), Some(false), TRUSTED);
        assert!(readiness.can_install, "{:?}", readiness.blocked_reason);
        assert_eq!(item(&readiness, "package").state_text, "signed for testing only");
        assert_eq!(item(&readiness, "testMode").ok, Some(true));
        assert_eq!(item(&readiness, "certificate").ok, Some(true));
        // How to turn test mode off later is always said.
        assert!(readiness.next_steps.iter().any(|step| step.command.as_deref() == Some("bcdedit /set testsigning off")));
        assert!(item(&readiness, "testMode").explanation.contains("Test Mode"));
    }

    #[test]
    fn a_test_signed_package_is_refused_while_test_mode_is_off() {
        let readiness = look(test_signed(), Some(ENABLED), Some(false), TRUSTED);
        assert!(!readiness.can_install);
        assert_eq!(readiness.blocked_code, Some(codes::TEST_SIGNING_OFF));
        assert_eq!(item(&readiness, "testMode").state_text, "off");
        assert_eq!(item(&readiness, "testMode").ok, Some(false));
        assert!(readiness.next_steps.iter().any(|step| step.command.as_deref() == Some("bcdedit /set testsigning on")));
        // Without Secure Boot in the way, nothing about the firmware is asked for.
        assert!(!readiness.next_steps.iter().any(|step| step.text.contains("firmware")));
        // Windows not saying is no reason to try.
        let unknown = look(test_signed(), None, Some(false), TRUSTED);
        assert!(!unknown.can_install);
        assert_eq!(unknown.blocked_code, Some(codes::SIGNING_UNKNOWN));
    }

    #[test]
    fn a_test_signed_package_needs_its_certificate_in_both_stores() {
        let missing = look(test_signed(), Some(TEST_MODE), Some(false), UNTRUSTED);
        assert!(!missing.can_install);
        assert_eq!(missing.blocked_code, Some(codes::CERT_NOT_TRUSTED));
        let line = item(&missing, "certificate");
        assert_eq!(line.state_text, "not in Trusted Root or Trusted Publishers");
        assert!(missing.next_steps.iter().any(|step| step.text.contains("certlm.msc") && step.text.contains(&"AB".repeat(20))));
        let half = look(test_signed(), Some(TEST_MODE), Some(false), CertTrust { in_root: Some(true), in_trusted_publisher: Some(false) });
        assert!(!half.can_install);
        assert_eq!(item(&half, "certificate").state_text, "not in Trusted Publishers");
        assert!(half.next_steps.iter().any(|step| step.text.contains("Trusted Publishers store")));
    }

    #[test]
    fn an_unsigned_package_is_refused_even_in_test_mode() {
        for signature in [
            PackageSignature::Unsigned,
            PackageSignature::HashMismatch { file: "uberdisplay_usbflt.sys".into() },
            PackageSignature::Invalid { code: CERT_E_REVOKED, signer: None },
        ] {
            let readiness = look(signature.clone(), Some(TEST_MODE), Some(false), TRUSTED);
            assert!(!readiness.can_install, "{signature:?}");
            assert_eq!(readiness.blocked_code, Some(codes::UNSIGNED));
            assert_eq!(item(&readiness, "package").ok, Some(false));
            assert!(!readiness.next_steps.iter().any(|step| step.command.as_deref() == Some("bcdedit /set testsigning on")));
        }
        // No catalog at all: decided without asking Windows.
        let mut files = package();
        files.catalog = None;
        let readiness = evaluate(&Fake { signature: microsoft(), ci: Some(TEST_MODE), secure_boot: Some(false), trust: TRUSTED, device: None }, Package::UsbFilter, Some(&files));
        assert!(!readiness.can_install);
        assert_eq!(readiness.blocked_code, Some(codes::UNSIGNED));
        assert!(readiness.blocked_reason.unwrap().contains("uberdisplay_usbflt.cat"));
    }

    #[test]
    fn secure_boot_must_be_turned_off_before_test_mode() {
        let readiness = look(test_signed(), Some(ENABLED), Some(true), TRUSTED);
        assert!(!readiness.can_install);
        assert_eq!(readiness.blocked_code, Some(codes::SECURE_BOOT_ON));
        let line = item(&readiness, "secureBoot");
        assert_eq!(line.state_text, "on (must be turned off in the firmware settings before test mode can be enabled)");
        assert_eq!(line.ok, Some(false));
        // The firmware step comes before the test mode step.
        let firmware = readiness.next_steps.iter().position(|step| step.text.contains("firmware")).unwrap();
        let test_mode = readiness.next_steps.iter().position(|step| step.command.as_deref() == Some("bcdedit /set testsigning on")).unwrap();
        assert!(firmware < test_mode);
        // Secure Boot on does not matter to a package signed by Microsoft.
        assert!(look(microsoft(), Some(ENABLED), Some(true), UNTRUSTED).can_install);
    }

    #[test]
    fn memory_integrity_is_a_warning_and_not_a_refusal() {
        let hvci = CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED;
        let readiness = look(test_signed(), Some(TEST_MODE | hvci), Some(false), TRUSTED);
        assert!(readiness.can_install);
        let line = item(&readiness, "memoryIntegrity");
        assert_eq!((line.state_text.as_str(), line.ok, line.code), ("on", None, Some(codes::HVCI_BLOCKS)));
        // The virtual display driver runs in user mode, where memory integrity does not apply.
        let vdd = evaluate(&Fake { signature: test_signed(), ci: Some(TEST_MODE | hvci), secure_boot: Some(false), trust: TRUSTED, device: None }, Package::Vdd, Some(&package()));
        assert_eq!(item(&vdd, "memoryIntegrity").ok, Some(true));
        assert_eq!(item(&vdd, "memoryIntegrity").code, None);
    }

    #[test]
    fn missing_or_unbuilt_package_files_are_explained() {
        let probe = Fake { signature: microsoft(), ci: Some(ENABLED), secure_boot: Some(false), trust: TRUSTED, device: None };
        let none = evaluate(&probe, Package::Vdd, None);
        assert!(!none.can_install);
        assert_eq!(none.blocked_code, Some(codes::PACKAGE_MISSING));
        assert_eq!(item(&none, "package").state_text, "not found");
        let mut files = package();
        files.binaries.clear();
        let unbuilt = evaluate(&probe, Package::UsbFilter, Some(&files));
        assert_eq!(unbuilt.blocked_code, Some(codes::PACKAGE_MISSING));
        assert_eq!(item(&unbuilt, "package").state_text, "not built");
    }

    #[test]
    fn a_refusal_is_an_explained_command_error() {
        let readiness = look(test_signed(), Some(ENABLED), Some(true), UNTRUSTED);
        let error = to_error(&readiness).expect("refused");
        assert_eq!(error.code, codes::SECURE_BOOT_ON);
        assert!(error.message.ends_with("Nothing was installed."));
        let hint = error.hint.unwrap();
        assert!(hint.contains("bcdedit /set testsigning on") && hint.contains("firmware") && hint.contains("does not run this"));
        let detail = error.detail.unwrap();
        assert!(detail.contains("0x00000001") && detail.contains("UberDisplay Test"));
        assert!(to_error(&look(microsoft(), Some(ENABLED), Some(true), UNTRUSTED)).is_none());
        // Every code has its explanation in the table.
        for code in [codes::PACKAGE_MISSING, codes::UNSIGNED, codes::TEST_SIGNING_OFF, codes::SECURE_BOOT_ON, codes::CERT_NOT_TRUSTED, codes::HVCI_BLOCKS, codes::SIGNING_UNKNOWN] {
            assert!(EXPLANATIONS.iter().any(|(listed, _)| *listed == code), "{code}");
        }
    }

    #[test]
    fn the_catalog_name_is_read_from_the_inf() {
        assert_eq!(catalog_name_in("[Version]\nSignature=\"$WINDOWS NT$\"\nCatalogFile=uberdisplay_usbflt.cat ; signed\n"), Some("uberdisplay_usbflt.cat".into()));
        assert_eq!(catalog_name_in("CatalogFile.NTamd64 = \"mttvdd.cat\""), Some("mttvdd.cat".into()));
        assert_eq!(catalog_name_in("; CatalogFile=commented.cat\nClass=Display"), None);
        assert_eq!(catalog_name_in("CatalogFile="), None);
    }

    #[test]
    fn the_verification_result_is_classified() {
        let ms = signer("Microsoft Windows Hardware Compatibility Publisher", "Microsoft Windows Third Party Component CA 2014", "Microsoft Root Certificate Authority 2010");
        let own = signer("UberDisplay Test", "UberDisplay Test", "UberDisplay Test");
        assert!(matches!(classify_status(0, Some(ms.clone())), PackageSignature::MicrosoftSigned(_)));
        assert!(matches!(classify_status(0, Some(own.clone())), PackageSignature::TestSigned(_)));
        assert!(matches!(classify_status(CERT_E_UNTRUSTEDROOT, Some(own.clone())), PackageSignature::TestSigned(_)));
        // A Microsoft name over a chain that is not trusted is not taken at its word.
        assert!(matches!(classify_status(CERT_E_UNTRUSTEDROOT, Some(ms)), PackageSignature::TestSigned(_)));
        assert_eq!(classify_status(TRUST_E_NOSIGNATURE, None), PackageSignature::Unsigned);
        assert!(matches!(classify_status(TRUST_E_BAD_DIGEST, Some(own.clone())), PackageSignature::HashMismatch { .. }));
        assert!(matches!(classify_status(CERT_E_REVOKED, Some(own)), PackageSignature::Invalid { code: CERT_E_REVOKED, .. }));
        assert!(is_microsoft_driver_signer("Microsoft Windows Hardware Compatibility Publisher", "Microsoft Root Certificate Authority 2010"));
        assert!(!is_microsoft_driver_signer("Microsoft Windows Hardware Compatibility Publisher", "UberDisplay Test"));
        assert!(!is_microsoft_driver_signer("UberDisplay Test", "Microsoft Root Certificate Authority 2010"));
    }

    #[test]
    fn the_policy_and_enforcement_follow_the_flags() {
        assert_eq!(policy_sentence(Some(parse_ci(ENABLED))), "This PC loads only drivers signed through Microsoft.");
        assert_eq!(enforcement_text(Some(parse_ci(ENABLED))), "on");
        assert_eq!(policy_sentence(Some(parse_ci(TEST_MODE))), "Test mode: drivers signed with a trusted test certificate also load.");
        assert_eq!(enforcement_text(Some(parse_ci(TEST_MODE))), "on (test mode is on)");
        let debug = parse_ci(ENABLED | CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED | CODEINTEGRITY_OPTION_FLIGHTING_ENABLED);
        assert_eq!(enforcement_text(Some(debug)), "on (kernel debugging is allowed, Windows Insider (flight) signatures are accepted)");
        assert!(policy_sentence(Some(debug)).contains("flight"));
        // Integrity checks turned off: the ENABLED bit is clear.
        assert!(enforcement_text(Some(parse_ci(0))).starts_with("off"));
        assert!(policy_sentence(Some(parse_ci(CODEINTEGRITY_OPTION_TESTSIGN))).contains("whatever their signature"));
        assert!(enforcement_text(None).starts_with("not known"));
        let umci = parse_ci(ENABLED | CODEINTEGRITY_OPTION_UMCI_ENABLED);
        assert!(umci.umci && !umci.test_signing);
    }

    #[test]
    fn each_problem_code_is_explained() {
        for (code, words) in [(52, "signature"), (39, "could not load"), (31, "could not set up"), (10, "could not start"), (28, "no driver"), (22, "turned off")] {
            let (meaning, step) = explain_problem(code, "USB filter driver");
            assert!(meaning.contains(words) && meaning.contains(&format!("Code {code}")), "{meaning}");
            assert!(!step.is_empty());
        }
        assert!(explain_problem(43, "x").0.contains("Code 43"));
    }

    #[test]
    fn an_instance_is_matched_to_its_hardware_id() {
        let ids = Package::Accessory.hardware_ids();
        assert!(instance_matches(r"USB\VID_18D1&PID_2D00\0123456789", ids));
        assert!(instance_matches(r"usb\vid_18d1&pid_2d01&mi_00\6&1a2b&0&0000", ids));
        assert!(!instance_matches(r"USB\VID_18D1&PID_2D01\0123", ids));
        assert!(!instance_matches("USB", ids));
        assert!(instance_matches(r"ROOT\MTTVDD\0000", Package::Vdd.hardware_ids()));
    }

    fn panel(signature: PackageSignature, ci: u32, trust: CertTrust, device: Option<DeviceNodeState>) -> DriverSigningRow {
        let probe = Fake { signature, ci: Some(ci), secure_boot: Some(false), trust, device };
        signing_status_with(&probe, &[(Package::UsbFilter, Some(package()))]).drivers.remove(0)
    }

    #[test]
    fn the_panel_rows_say_what_the_state_means() {
        let running = DeviceNodeState { installed: true, present: true, started: true, problem_code: None };
        let ms = panel(microsoft(), ENABLED, UNTRUSTED, Some(running));
        assert_eq!((ms.signature_kind, ms.signature.as_str()), ("microsoft", "Microsoft-signed"));
        assert!(ms.what_this_means.contains("installed and Windows started it") && ms.next_step.is_none());

        let test = panel(test_signed(), TEST_MODE, TRUSTED, None);
        assert_eq!(test.signature, "test-signed by UberDisplay Test");
        assert_eq!(test.certificate_trusted, Some(true));
        assert!(test.would_load && test.what_this_means.contains("not installed"));

        // Installed while test mode was on, now off: Code 52, with the step to fix it.
        let refused = panel(test_signed(), ENABLED, TRUSTED, Some(DeviceNodeState { installed: true, present: true, started: false, problem_code: Some(52) }));
        assert!(refused.what_this_means.contains("Code 52"));
        assert_eq!(refused.next_step.unwrap().command.as_deref(), Some("bcdedit /set testsigning on"));

        let unplugged = panel(microsoft(), ENABLED, UNTRUSTED, Some(DeviceNodeState { installed: true, present: false, started: false, problem_code: None }));
        assert!(unplugged.what_this_means.contains("not attached"));

        for code in [10, 22, 28, 31, 39] {
            let row = panel(microsoft(), ENABLED, UNTRUSTED, Some(DeviceNodeState { installed: true, present: true, started: false, problem_code: Some(code) }));
            assert!(row.what_this_means.contains(&format!("Code {code}")), "{code}");
            assert!(row.next_step.is_some());
        }

        let missing = signing_status_with(&Fake { signature: microsoft(), ci: Some(ENABLED), secure_boot: Some(true), trust: TRUSTED, device: None }, &[(Package::Vdd, None)]);
        assert_eq!(missing.drivers[0].signature_kind, "missing");
        assert_eq!(missing.drivers[0].signature, "not found");
        assert!(!missing.drivers[0].would_load);
    }

    #[test]
    fn the_report_section_lists_the_state_and_each_driver() {
        let probe = Fake { signature: test_signed(), ci: Some(TEST_MODE), secure_boot: Some(false), trust: UNTRUSTED, device: None };
        let status = signing_status_with(&probe, &[(Package::UsbFilter, Some(package())), (Package::Vdd, None)]);
        let text = report_section(&status);
        assert!(text.contains("Test mode: on") && text.contains("Secure Boot: off") && text.contains("0x00000003"), "{text}");
        assert!(text.contains("USB filter driver: test-signed by UberDisplay Test, certificate not trusted, not installed"), "{text}");
        assert!(text.contains("virtual display driver: not found, not installed"), "{text}");
        assert!(text.contains("Next: ") && text.contains("certlm.msc"), "{text}");
    }

    #[test]
    fn the_accessory_package_needs_no_program_of_its_own() {
        let mut files = package();
        files.binaries.clear();
        let probe = Fake { signature: microsoft(), ci: Some(ENABLED), secure_boot: Some(true), trust: TRUSTED, device: None };
        assert!(evaluate(&probe, Package::Accessory, Some(&files)).can_install);
        assert_eq!(evaluate(&probe, Package::UsbFilter, Some(&files)).blocked_code, Some(codes::PACKAGE_MISSING));
        assert_eq!(Package::from_name("accessory"), Some(Package::Accessory));
    }

    #[test]
    fn a_file_time_is_written_as_a_utc_date() {
        // 2021-01-01 00:00:00 UTC.
        assert_eq!(file_time_text(132_539_328_000_000_000).as_deref(), Some("2021-01-01 00:00:00 UTC"));
        assert_eq!(file_time_text(0), None);
    }

    #[test]
    fn the_package_and_its_files_are_found_by_the_inf() {
        let dir = std::env::temp_dir().join(format!("uberdisplay-signing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("drv.inf"), "[Version]\nCatalogFile=drv.cat\n").unwrap();
        std::fs::write(dir.join("drv.sys"), b"MZ").unwrap();
        std::fs::write(dir.join("other.cat"), b"x").unwrap();
        let files = files_of(&dir.join("drv.inf"));
        assert_eq!(files.catalog, None, "only the named catalog counts");
        assert_eq!(files.catalog_named.as_deref(), Some("drv.cat"));
        assert_eq!(files.binaries.len(), 1);
        std::fs::write(dir.join("drv.cat"), b"x").unwrap();
        assert!(files_of(&dir.join("drv.inf")).catalog.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reads the real state of this PC. Read-only: nothing is changed.
    #[test]
    fn the_real_state_of_this_pc_can_be_read() {
        let (ci, secure_boot) = boot_state();
        eprintln!("code integrity: {ci:?}");
        eprintln!("secure boot: {secure_boot:?}");
        let status = signing_status();
        eprintln!("{}", report_section(&status));
        assert_eq!(status.drivers.len(), Package::ALL.len());
        for package in Package::ALL {
            let readiness = current(package);
            eprintln!(
                "{}: can install {}, {:?}, files {:?}, checklist {:?}",
                readiness.package_name,
                readiness.can_install,
                readiness.blocked_reason,
                readiness.files,
                readiness.checklist.iter().map(|line| format!("{}: {}", line.label, line.state_text)).collect::<Vec<_>>()
            );
            assert!(!readiness.checklist.is_empty());
        }
        if cfg!(windows) {
            assert!(ci.is_some(), "Windows always answers the code integrity query");
        }
    }
}
