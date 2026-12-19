//! The parts of this PC that USB connections need, as the Driver view lists them: Android
//! platform tools (adb), the adb server, the WinUSB driver for a device in accessory mode,
//! the USB filter driver and the virtual display driver. Each has a state in plain words and
//! the actions that make sense now: install, update, remove, start, stop.
//!
//! Reading the state changes nothing. An action runs only when the owner presses its button,
//! and an action that carries a `confirm` text runs only after the interface has shown that
//! text and the owner accepted it. Actions that need administrator rights run through the
//! app's one elevated helper (`UsbTask`, an allow-list of names with strictly checked
//! arguments). Every step is written to the event log, and the list is read again afterwards.
//!
//! What is downloaded comes only from Google's own address over HTTPS, is unpacked into a new
//! empty folder, and `adb.exe` is used only after Windows confirmed it is signed by Google.
//!
//! Everything that touches the system goes through `Platform`, so the tests use fakes and
//! never download, install, remove, start a program or touch a certificate store.

use std::path::{Component as PathComponent, Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::driver_errors::{self, Target, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_INSTALL_FAILURE};
use crate::driver_signing::Package;
use crate::errors::{codes as error_codes, CommandError};

/// The only address platform tools are downloaded from.
pub const PLATFORM_TOOLS_URL: &str = "https://dl.google.com/android/repository/platform-tools-latest-windows.zip";
/// A generic client name: nothing about this PC or its owner is sent.
pub const USER_AGENT: &str = "Mozilla/5.0 (compatible)";
/// The folder in the app data folder that holds the downloaded platform tools.
pub const TOOLS_DIR: &str = "platform-tools";
/// Subject of the certificate option (c) makes on this PC. Also how it is found to remove it.
pub const LOCAL_CERT_NAME: &str = "UberDisplay accessory driver (made on this PC)";
/// The INF that binds WinUSB to a device in accessory mode (18D1:2D00 and 2D01).
pub const ACCESSORY_INF: &str = "uberdisplay_accessory.inf";
pub const ACCESSORY_CAT: &str = "uberdisplay_accessory.cat";
pub const FILTER_INF: &str = "uberdisplay_usbflt.inf";

const ERROR_INVALID_PARAMETER: u32 = 87;
/// Windows cannot verify the digital signature: used when an install is refused because the
/// package would not load.
const ERROR_INVALID_IMAGE_HASH: u32 = 577;
/// pnputil: done, a restart finishes it.
const ERROR_SUCCESS_REBOOT_REQUIRED: i32 = 3010;

// ---------------------------------------------------------------------------------------------
// What the interface receives
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionInfo {
    /// `install`, `update`, `remove`, `start`, `stop`, `installSigned`, `installLocal`.
    pub id: &'static str,
    pub label: String,
    /// Runs through the elevated helper: Windows asks for permission unless the app has it.
    pub needs_admin: bool,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    /// Shown to the owner, who must accept it, before the action runs.
    pub confirm: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Component {
    /// `platformTools`, `adbServer`, `accessoryWinusb`, `usbFilter` or `vdd`.
    pub id: &'static str,
    pub label: &'static str,
    /// `installed`, `missing`, `running`, `stopped`, `notNeeded` or `unknown`.
    pub state: &'static str,
    /// The state in plain words.
    pub state_text: String,
    /// Where it is, its version, what an option does.
    pub detail: Option<String>,
    pub actions: Vec<ActionInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentsStatus {
    pub components: Vec<Component>,
    /// The app runs with administrator rights (no prompt for marked actions).
    pub elevated: bool,
}

// ---------------------------------------------------------------------------------------------
// What the system is asked through
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunOutput {
    /// The exit code; `None` when the program was stopped.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    pub fn ok(&self) -> bool {
        matches!(self.code, Some(0) | Some(ERROR_SUCCESS_REBOOT_REQUIRED))
    }

    fn text(&self) -> String {
        let text = if self.stderr.trim().is_empty() { self.stdout.trim() } else { self.stderr.trim() };
        text.chars().take(600).collect()
    }
}

/// Why a file's signature was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureProblem {
    Unsigned,
    /// Windows refused it; the Windows error.
    Invalid(u32),
    Unreadable(String),
}

/// Everything that reaches outside this module. The real one is `System`; the tests use fakes.
pub trait Platform {
    /// Runs a program without a window and waits for it.
    fn run(&self, program: &Path, args: &[String], cwd: Option<&Path>) -> Result<RunOutput, String>;
    /// Downloads `url` (HTTPS only) to the file `to`.
    fn download(&self, url: &str, to: &Path) -> Result<(), String>;
    /// Unpacks the zip `archive` into the existing empty folder `into`.
    fn unpack(&self, archive: &Path, into: &Path) -> Result<(), String>;
    /// Who signed `file`, after Windows checked the signature.
    fn signer(&self, file: &Path) -> Result<String, SignatureProblem>;
    /// A text that differs on every call, for new folder names.
    fn stamp(&self) -> String;
    /// A program of Windows itself (`System32`).
    fn system_program(&self, name: &str) -> PathBuf;
}

// ---------------------------------------------------------------------------------------------
// The data folder and the adb the app downloaded
// ---------------------------------------------------------------------------------------------

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// At start: remembers the data folder and lets the adb resolver use a downloaded copy, if one
/// is there and Windows confirms Google signed it.
pub fn init(data_dir: &Path) {
    let _ = DATA_DIR.set(data_dir.to_path_buf());
    let adb = data_dir.join(TOOLS_DIR).join("adb.exe");
    if adb.is_file() && google_signed(&System, &adb).is_ok() {
        crate::adb_bridge::set_app_platform_tools(Some(data_dir.join(TOOLS_DIR)));
    }
}

pub fn data_dir() -> Option<PathBuf> {
    DATA_DIR.get().cloned()
}

/// `Ok` when `file` carries a valid signature by Google.
pub fn google_signed(platform: &dyn Platform, file: &Path) -> Result<String, String> {
    match platform.signer(file) {
        Ok(subject) if is_google(&subject) => Ok(subject),
        Ok(subject) => Err(format!("{} is signed by \"{subject}\", not by Google, so it is not used.", file_label(file))),
        Err(SignatureProblem::Unsigned) => Err(format!("{} is not signed, so it is not used.", file_label(file))),
        Err(SignatureProblem::Invalid(code)) => Err(format!("Windows did not accept the signature of {} (0x{code:08X}), so it is not used.", file_label(file))),
        Err(SignatureProblem::Unreadable(why)) => Err(format!("The signature of {} could not be checked: {why}", file_label(file))),
    }
}

/// Google signs adb as "Google LLC" (earlier "Google Inc").
pub fn is_google(subject: &str) -> bool {
    let subject = subject.trim();
    subject == "Google LLC" || subject == "Google Inc" || subject == "Google Inc." || subject.starts_with("Google LLC")
}

fn file_label(file: &Path) -> String {
    file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "The file".to_string())
}

/// `Pkg.Revision` of a platform tools `source.properties`.
pub fn read_revision(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "Pkg.Revision")
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
}

/// The useful line of `adb version`: "35.0.2-12147458", else its first line.
pub fn read_adb_version(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    lines
        .iter()
        .find_map(|line| line.strip_prefix("Version ").map(str::to_string))
        .or_else(|| lines.first().map(|line| line.to_string()))
}

/// Whether `path` (already resolved) lies inside `root` (already resolved).
pub fn stays_inside(root: &Path, path: &Path) -> bool {
    path.starts_with(root) && !path.components().any(|part| matches!(part, PathComponent::ParentDir))
}

/// After unpacking: every entry must be inside `root` and none may be a link that leads out.
pub fn check_unpacked(root: &Path) -> Result<(), String> {
    let root = std::fs::canonicalize(root).map_err(|error| format!("The unpacked folder cannot be read: {error}"))?;
    let mut pending = vec![root.clone()];
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|error| format!("The unpacked folder cannot be read: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = std::fs::symlink_metadata(entry.path()).map_err(|error| error.to_string())?;
            if kind.file_type().is_symlink() {
                return Err(format!("The download holds a link ({}), so it is not used.", entry.file_name().to_string_lossy()));
            }
            let real = std::fs::canonicalize(entry.path()).map_err(|error| error.to_string())?;
            if !stays_inside(&root, &real) {
                return Err("The download holds a file outside its folder, so it is not used.".to_string());
            }
            if kind.is_dir() {
                pending.push(real);
            }
        }
    }
    Ok(())
}

/// Downloads the latest platform tools into the data folder and puts them in use. Used for
/// both "install" and "update". Nothing is replaced until the new copy is unpacked, checked
/// and confirmed to be signed by Google. Returns the installed revision.
pub fn install_platform_tools(platform: &dyn Platform, data_dir: &Path) -> Result<String, String> {
    let staging = data_dir.join(format!("{TOOLS_DIR}-download-{}", platform.stamp()));
    // A new, empty folder every time: nothing left over from before is ever used.
    std::fs::create_dir_all(data_dir).map_err(|error| format!("The app data folder cannot be written: {error}"))?;
    std::fs::create_dir(&staging).map_err(|error| format!("A new folder for the download could not be made: {error}"))?;
    let result = (|| {
        let archive = staging.join("platform-tools.zip");
        platform.download(PLATFORM_TOOLS_URL, &archive).map_err(|why| format!("The download did not work: {why}"))?;
        let unpacked = staging.join("unpacked");
        std::fs::create_dir(&unpacked).map_err(|error| error.to_string())?;
        platform.unpack(&archive, &unpacked).map_err(|why| format!("The download could not be unpacked: {why}"))?;
        check_unpacked(&unpacked)?;
        let tools = unpacked.join(TOOLS_DIR);
        let adb = tools.join("adb.exe");
        if !adb.is_file() {
            return Err("The download does not hold adb.exe.".to_string());
        }
        google_signed(platform, &adb)?;
        let revision = std::fs::read_to_string(tools.join("source.properties")).ok().and_then(|text| read_revision(&text)).unwrap_or_else(|| "not known".to_string());
        // Put in place: the old copy aside first, so a failure leaves it as it was.
        let target = data_dir.join(TOOLS_DIR);
        let old = data_dir.join(format!("{TOOLS_DIR}-old-{}", platform.stamp()));
        let had_old = target.exists();
        if had_old {
            std::fs::rename(&target, &old).map_err(|error| {
                format!("The installed copy is in use and cannot be replaced ({error}). Stop the adb server, then try again.")
            })?;
        }
        if let Err(error) = std::fs::rename(&tools, &target) {
            if had_old {
                let _ = std::fs::rename(&old, &target);
            }
            return Err(format!("The new copy could not be put in place: {error}"));
        }
        if had_old {
            let _ = std::fs::remove_dir_all(&old);
        }
        Ok(revision)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Removes the copy the app downloaded (never one in the Android SDK or on `PATH`).
pub fn remove_platform_tools(data_dir: &Path) -> Result<(), String> {
    let target = data_dir.join(TOOLS_DIR);
    if !target.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(&target).map_err(|error| format!("The downloaded platform tools could not be removed ({error}). Stop the adb server, then try again."))
}

// ---------------------------------------------------------------------------------------------
// Option (c): a WinUSB package signed with a certificate made on this PC
// ---------------------------------------------------------------------------------------------

/// What the owner must accept before option (c) runs.
pub const LOCAL_CERT_CONFIRM: &str = "This makes a new certificate on this PC, signs the accessory WinUSB driver package with it, and adds the certificate to this PC's Trusted Root Certification Authorities and Trusted Publishers stores. That is a real security change: Windows will trust anything signed with that certificate as if a recognised publisher had signed it. The certificate's private key is made on this PC, used once to sign the package, and deleted straight away, so nothing can be signed with it afterwards and nothing secret is kept. \"Remove\" takes the driver package and the certificate off this PC again. Windows asks for administrator permission.";

/// The catalog definition `makecat` turns into the signed catalog of the accessory package.
pub fn catalog_definition(catalog: &str, inf: &str) -> String {
    format!("[CatalogHeader]\r\nName={catalog}\r\nCatalogVersion=2\r\nHashAlgorithms=SHA256\r\nPageHashes=false\r\n\r\n[CatalogFiles]\r\n<hash>{inf}={inf}\r\n")
}

/// The Windows Driver Kit programs option (c) needs: `makecat` and `signtool`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitTools {
    pub makecat: PathBuf,
    pub signtool: PathBuf,
}

/// Finds the newest Windows Kit that has both programs.
pub fn find_kit_tools(kits_bin: &Path) -> Result<KitTools, String> {
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits_bin)
        .map(|entries| entries.filter_map(|entry| entry.ok().map(|entry| entry.path())).filter(|path| path.is_dir()).collect())
        .unwrap_or_default();
    versions.sort();
    versions.push(kits_bin.to_path_buf());
    for version in versions.iter().rev() {
        let makecat = version.join(arch).join("makecat.exe");
        let signtool = version.join(arch).join("signtool.exe");
        if makecat.is_file() && signtool.is_file() {
            return Ok(KitTools { makecat, signtool });
        }
    }
    Err("This needs makecat and signtool from the Windows Driver Kit or Windows SDK, which were not found on this PC.".to_string())
}

fn kits_bin() -> PathBuf {
    let base = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());
    Path::new(&base).join("Windows Kits").join("10").join("bin")
}

/// A thumbprint as PowerShell prints it: 40 hexadecimal digits.
fn is_thumbprint(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Option (c), run with administrator rights. Every step is a fixed program with arguments
/// made here. The private key is deleted whatever happens after it was made, and a failure
/// after the certificate was trusted takes it out of the stores again.
pub fn install_accessory_local(platform: &dyn Platform, tools: &KitTools, inf: &Path, work: &Path) -> Result<(), String> {
    std::fs::create_dir(work).map_err(|error| format!("A new working folder could not be made: {error}"))?;
    let result = install_accessory_local_in(platform, tools, inf, work);
    let _ = std::fs::remove_dir_all(work);
    result
}

fn install_accessory_local_in(platform: &dyn Platform, tools: &KitTools, inf: &Path, work: &Path) -> Result<(), String> {
    let copy = work.join(ACCESSORY_INF);
    std::fs::copy(inf, &copy).map_err(|error| format!("The driver package could not be copied: {error}"))?;
    std::fs::write(work.join("catalog.cdf"), catalog_definition(ACCESSORY_CAT, ACCESSORY_INF)).map_err(|error| error.to_string())?;
    let step = |program: &Path, args: Vec<String>, what: &str| -> Result<RunOutput, String> {
        let output = platform.run(program, &args, Some(work))?;
        if output.ok() {
            Ok(output)
        } else {
            Err(format!("{what} did not work: {}", output.text()))
        }
    };
    step(&tools.makecat, vec!["-v".into(), "catalog.cdf".into()], "Making the catalog")?;
    let powershell = platform.system_program(r"WindowsPowerShell\v1.0\powershell.exe");
    let cer = work.join("local.cer");
    let make = format!(
        "$c = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN={LOCAL_CERT_NAME}' -CertStoreLocation Cert:\\LocalMachine\\My -KeyExportPolicy NonExportable -NotAfter (Get-Date).AddYears(10); Export-Certificate -Cert $c -FilePath '{}' | Out-Null; $c.Thumbprint",
        cer.display()
    );
    let made = step(&powershell, vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), make], "Making the certificate")?;
    let thumbprint = made.stdout.lines().map(str::trim).rev().find(|line| is_thumbprint(line)).map(str::to_string).ok_or("The new certificate was not reported.")?;
    let signed = step(
        &tools.signtool,
        vec!["sign".into(), "/fd".into(), "sha256".into(), "/sm".into(), "/s".into(), "My".into(), "/sha1".into(), thumbprint.clone(), ACCESSORY_CAT.into()],
        "Signing the catalog",
    );
    // The private key goes at once, whether signing worked or not.
    let forget = format!("Remove-Item -Path 'Cert:\\LocalMachine\\My\\{thumbprint}' -DeleteKey");
    let forgot = step(&powershell, vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), forget], "Deleting the private key");
    signed?;
    forgot?;
    let certutil = platform.system_program("certutil.exe");
    let untrust = || {
        for store in ["TrustedPublisher", "Root"] {
            let _ = platform.run(&certutil, &["-delstore".into(), store.into(), thumbprint.clone()], Some(work));
        }
    };
    for store in ["Root", "TrustedPublisher"] {
        if let Err(why) = step(&certutil, vec!["-addstore".into(), store.into(), cer.display().to_string()], "Trusting the certificate") {
            untrust();
            return Err(why);
        }
    }
    let pnputil = platform.system_program("pnputil.exe");
    if let Err(why) = step(&pnputil, vec!["/add-driver".into(), copy.display().to_string(), "/install".into()], "Installing the driver package") {
        untrust();
        return Err(why);
    }
    Ok(())
}

/// Removes an installed package by its published name, and for the accessory package the
/// certificate option (c) made, if there is one.
pub fn remove_package(platform: &dyn Platform, published: &str, with_local_cert: bool) -> Result<(), String> {
    let pnputil = platform.system_program("pnputil.exe");
    let output = platform.run(&pnputil, &["/delete-driver".into(), published.into(), "/uninstall".into(), "/force".into()], None)?;
    if !output.ok() {
        return Err(format!("Removing the driver package did not work: {}", output.text()));
    }
    if with_local_cert {
        let certutil = platform.system_program("certutil.exe");
        // Found by its name; there is nothing to remove when option (c) was never used.
        for store in ["TrustedPublisher", "Root"] {
            let _ = platform.run(&certutil, &["-delstore".into(), store.into(), LOCAL_CERT_NAME.into()], None);
        }
    }
    Ok(())
}

/// The published names (`oem12.inf`) of installed packages whose original name is `original`,
/// from `pnputil /enum-drivers`. Labels are localised, so the values are told apart by shape.
pub fn published_names(enum_output: &str, original: &str) -> Vec<String> {
    let mut found = Vec::new();
    for block in enum_output.replace("\r\n", "\n").split("\n\n") {
        let values: Vec<String> = block.lines().filter_map(|line| line.split_once(':')).map(|(_, value)| value.trim().to_string()).collect();
        let published = values.iter().find(|value| is_published_name(value));
        let named = values.iter().any(|value| value.eq_ignore_ascii_case(original));
        if let (Some(published), true) = (published, named) {
            found.push(published.to_ascii_lowercase());
        }
    }
    found
}

/// `oem<digits>.inf`, the only shape of a published name.
pub fn is_published_name(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower
        .strip_prefix("oem")
        .and_then(|rest| rest.strip_suffix(".inf"))
        .is_some_and(|digits| !digits.is_empty() && digits.len() <= 5 && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

// ---------------------------------------------------------------------------------------------
// Elevated tasks
// ---------------------------------------------------------------------------------------------

/// Which driver package an elevated USB task is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbPackage {
    /// The USB filter driver.
    UsbFilter,
    /// The accessory WinUSB package with the catalog that ships with the app.
    AccessorySigned,
    /// The accessory WinUSB package, whichever way it was signed.
    Accessory,
}

impl UsbPackage {
    fn word(self) -> &'static str {
        match self {
            UsbPackage::UsbFilter => "usbFilter",
            UsbPackage::AccessorySigned => "accessorySigned",
            UsbPackage::Accessory => "accessory",
        }
    }
}

/// The USB tasks that may run with administrator rights. Nothing else can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbTask {
    /// `usb-driver-install <usbFilter|accessorySigned>`
    Install(UsbPackage),
    /// `usb-accessory-local-install`: option (c).
    AccessoryLocalInstall,
    /// `usb-driver-remove <usbFilter|accessory> <oemNN.inf>`
    Remove(UsbPackage, String),
}

impl UsbTask {
    pub const NAMES: [&'static str; 3] = ["usb-driver-install", "usb-accessory-local-install", "usb-driver-remove"];

    pub fn name(&self) -> &'static str {
        match self {
            UsbTask::Install(_) => "usb-driver-install",
            UsbTask::AccessoryLocalInstall => "usb-accessory-local-install",
            UsbTask::Remove(..) => "usb-driver-remove",
        }
    }

    /// The arguments after the name, as the helper's command line carries them.
    pub fn args(&self) -> Vec<String> {
        match self {
            UsbTask::Install(package) => vec![package.word().to_string()],
            UsbTask::AccessoryLocalInstall => Vec::new(),
            UsbTask::Remove(package, published) => vec![package.word().to_string(), published.clone()],
        }
    }

    /// What was not done when it fails, to finish "..., so <this>".
    pub fn consequence(&self) -> &'static str {
        match self {
            UsbTask::Install(UsbPackage::UsbFilter) => "so the USB filter driver was not installed",
            UsbTask::Install(_) | UsbTask::AccessoryLocalInstall => "so the accessory WinUSB driver was not installed",
            UsbTask::Remove(UsbPackage::UsbFilter, _) => "so the USB filter driver was not removed",
            UsbTask::Remove(..) => "so the accessory WinUSB driver was not removed",
        }
    }
}

/// Reads a USB task from the helper's command line. `None` when `name` is not a USB task; a
/// USB task with anything but exactly its expected arguments is refused.
pub fn parse_usb_task(name: &str, args: &[String]) -> Option<Result<UsbTask, CommandError>> {
    if !UsbTask::NAMES.contains(&name) {
        return None;
    }
    let refuse = |why: &str| Err(CommandError::new(error_codes::INVALID_VALUE, why.to_string()).with_hint("Only the app starts this, with a task from its fixed list."));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(match (name, args.as_slice()) {
        ("usb-driver-install", ["usbFilter"]) => Ok(UsbTask::Install(UsbPackage::UsbFilter)),
        ("usb-driver-install", ["accessorySigned"]) => Ok(UsbTask::Install(UsbPackage::AccessorySigned)),
        ("usb-accessory-local-install", []) => Ok(UsbTask::AccessoryLocalInstall),
        ("usb-driver-remove", [package, published]) => {
            let package = match *package {
                "usbFilter" => UsbPackage::UsbFilter,
                "accessory" => UsbPackage::Accessory,
                _ => return Some(refuse("That is not a USB driver package of this app.")),
            };
            if !is_published_name(published) {
                return Some(refuse("That is not the name of an installed driver package."));
            }
            Ok(UsbTask::Remove(package, published.to_ascii_lowercase()))
        }
        _ => refuse("A USB task was given the wrong arguments."),
    })
}

/// Does a USB task in this process, which must have administrator rights. The error is a
/// Windows error number.
pub fn perform_usb_task(task: &UsbTask) -> Result<(), u32> {
    perform_with(task, &System, &|package| crate::driver_signing::require_installable(package).err().map(|error| error.message))
}

fn perform_with(task: &UsbTask, platform: &dyn Platform, gate: &dyn Fn(Package) -> Option<String>) -> Result<(), u32> {
    let failed = |why: String| {
        crate::event_log::warning(None, "usb.component.failed", format!("{}: {why}", task.name()));
        ERROR_INSTALL_FAILURE
    };
    match task {
        UsbTask::Install(UsbPackage::UsbFilter) => {
            // Checked again right before: never install a driver Windows would not load.
            if let Some(why) = gate(Package::UsbFilter) {
                crate::event_log::warning(None, "usb.component.refused", why);
                return Err(ERROR_INVALID_IMAGE_HASH);
            }
            let files = crate::driver_signing::locate(Package::UsbFilter).ok_or(ERROR_FILE_NOT_FOUND)?;
            add_driver(platform, &files.inf).map_err(failed)
        }
        UsbTask::Install(_) => {
            let inf = accessory_inf().ok_or(ERROR_FILE_NOT_FOUND)?;
            if signed_catalog(platform, &inf).is_none() {
                return Err(ERROR_INVALID_IMAGE_HASH);
            }
            add_driver(platform, &inf).map_err(failed)
        }
        UsbTask::AccessoryLocalInstall => {
            let inf = accessory_inf().ok_or(ERROR_FILE_NOT_FOUND)?;
            let tools = find_kit_tools(&kits_bin()).map_err(|_| ERROR_FILE_NOT_FOUND)?;
            let work = std::env::temp_dir().join(format!("uberdisplay-winusb-{}", platform.stamp()));
            install_accessory_local(platform, &tools, &inf, &work).map_err(failed)
        }
        UsbTask::Remove(package, published) => {
            if !is_published_name(published) {
                return Err(ERROR_INVALID_PARAMETER);
            }
            remove_package(platform, published, *package == UsbPackage::Accessory).map_err(failed)
        }
    }
}

fn add_driver(platform: &dyn Platform, inf: &Path) -> Result<(), String> {
    let pnputil = platform.system_program("pnputil.exe");
    let output = platform.run(&pnputil, &["/add-driver".into(), inf.display().to_string(), "/install".into()], None)?;
    if output.ok() {
        Ok(())
    } else {
        Err(format!("pnputil: {}", output.text()))
    }
}

/// How the app runs a USB task with administrator rights: set by `main` to the one elevated
/// helper. Without it, a task runs here only when the app already has the rights.
pub type ElevatedRunner = fn(&UsbTask) -> Result<(), CommandError>;

static ELEVATED: OnceLock<ElevatedRunner> = OnceLock::new();

pub fn set_elevated_runner(runner: ElevatedRunner) {
    let _ = ELEVATED.set(runner);
}

/// The explained error for a USB task's Windows error number.
pub fn task_error(task: &UsbTask, code: u32) -> CommandError {
    if code == ERROR_INVALID_IMAGE_HASH {
        return CommandError::new(
            crate::driver_signing::codes::UNSIGNED,
            format!("Windows would not load this driver package as things are now, {}.", task.consequence()),
        )
        .with_hint("The Driver view lists what is needed (signature, test mode, Secure Boot). Nothing was installed.")
        .with_detail(format!("{} {}: Windows error 577", task.name(), task.args().join(" ")));
    }
    driver_errors::explain(Target::DriverSetup, code, task.consequence())
}

fn run_elevated(task: UsbTask) -> Result<(), CommandError> {
    if let Some(runner) = ELEVATED.get() {
        return runner(&task);
    }
    if crate::elevation::status().elevated {
        return perform_usb_task(&task).map_err(|code| task_error(&task, code));
    }
    Err(driver_errors::explain(Target::DriverSetup, ERROR_ACCESS_DENIED, task.consequence()))
}

// ---------------------------------------------------------------------------------------------
// The state of each part
// ---------------------------------------------------------------------------------------------

/// Where the adb in use was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdbSource {
    Path,
    Sdk,
    AppData,
}

/// One read-only look at everything the list shows.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub windows: bool,
    pub elevated: bool,
    pub adb: Option<(PathBuf, AdbSource)>,
    pub adb_version: Option<String>,
    /// The revision of the copy in the data folder, when there is one.
    pub app_copy: Option<String>,
    pub adb_server_running: bool,
    /// `AccessoryDriverView::state` and its sentence, when the USB look worked.
    pub accessory: Option<(String, String)>,
    pub accessory_inf: bool,
    pub accessory_signed_catalog: bool,
    pub accessory_installed: Vec<String>,
    /// Why option (c) cannot run: the Windows Driver Kit programs are missing.
    pub kit_tools_missing: Option<String>,
    /// `FilterDriverView::service`.
    pub filter_service: Option<String>,
    pub filter_installed: Vec<String>,
    pub filter_blocked: Option<String>,
    pub vdd_running: bool,
    pub vdd_headline: Option<String>,
    pub vdd_blocked: Option<String>,
}

impl Default for AdbSource {
    fn default() -> Self {
        AdbSource::Path
    }
}

fn action(id: &'static str, label: &str, needs_admin: bool, blocked: Option<String>, confirm: Option<&str>) -> ActionInfo {
    ActionInfo {
        id,
        label: label.to_string(),
        needs_admin,
        enabled: blocked.is_none(),
        disabled_reason: blocked,
        confirm: confirm.map(str::to_string),
    }
}

const STOP_ADB_CONFIRM: &str = "Stopping the adb server frees attached devices for direct accessory mode. Every device connected through the USB debugging bridge is disconnected now; it reconnects when adb runs again.";
const REMOVE_TOOLS_CONFIRM: &str = "This deletes the platform tools the app downloaded into its data folder. Devices that connect through the USB debugging bridge need adb again afterwards.";

/// The list from one look. Pure: the tests call it with made-up facts.
pub fn status_from(facts: &Facts) -> ComponentsStatus {
    let mut components = Vec::new();
    let not_windows = || Some("Only on Windows.".to_string());

    // ---- Android platform tools ----
    let (state, state_text) = match &facts.adb {
        Some((_, AdbSource::AppData)) => ("installed", "Installed by this app".to_string()),
        Some((_, AdbSource::Sdk)) => ("installed", "Installed (Android SDK)".to_string()),
        Some((_, AdbSource::Path)) => ("installed", "Installed (found on PATH)".to_string()),
        None => ("missing", "Not found".to_string()),
    };
    let mut detail = match &facts.adb {
        Some((path, _)) => format!("{}{}", path.display(), facts.adb_version.as_ref().map(|version| format!(", version {version}")).unwrap_or_default()),
        None => "Needed for devices that connect through the USB debugging bridge. Direct accessory mode and USB tethering work without it.".to_string(),
    };
    detail.push_str(" Downloads come only from Google (dl.google.com) and are used only when Windows confirms Google signed adb.exe.");
    let mut actions = Vec::new();
    if facts.app_copy.is_none() {
        actions.push(action(
            "install",
            "Download and install Android platform tools",
            false,
            if !facts.windows { not_windows() } else if facts.adb.is_some() { Some("adb is already installed.".to_string()) } else { None },
            None,
        ));
    } else {
        actions.push(action("update", "Update (download the latest)", false, if facts.windows { None } else { not_windows() }, None));
        actions.push(action("remove", "Remove the downloaded copy", false, None, Some(REMOVE_TOOLS_CONFIRM)));
    }
    components.push(Component { id: "platformTools", label: "Android platform tools (adb)", state, state_text, detail: Some(detail), actions });

    // ---- adb server ----
    let (state, state_text) = match (&facts.adb, facts.adb_server_running) {
        (_, true) => ("running", "Running: it holds the adb interface of attached devices".to_string()),
        (Some(_), false) => ("stopped", "Not running".to_string()),
        (None, false) => ("notNeeded", "Not running (adb is not installed)".to_string()),
    };
    let no_adb = if facts.adb.is_none() { Some("Install Android platform tools first.".to_string()) } else { None };
    components.push(Component {
        id: "adbServer",
        label: "adb server",
        state,
        state_text,
        detail: Some("While it runs, a device with USB debugging on cannot be switched to direct accessory mode.".to_string()),
        actions: vec![
            action("start", "Start adb server", false, no_adb.clone().or_else(|| facts.adb_server_running.then(|| "It is already running.".to_string())), None),
            action("stop", "Stop adb server", false, no_adb.or_else(|| (!facts.adb_server_running).then(|| "It is not running.".to_string())), Some(STOP_ADB_CONFIRM)),
        ],
    });

    // ---- Accessory WinUSB ----
    let accessory_state = facts.accessory.as_ref().map(|(state, _)| state.as_str());
    let (state, state_text) = match accessory_state {
        _ if !facts.windows => ("notNeeded", "Not needed on this system".to_string()),
        Some("bound") if facts.accessory_installed.is_empty() => (
            "notNeeded",
            "No install needed: Windows bound WinUSB to the attached accessory by itself".to_string(),
        ),
        Some("bound") => ("installed", "Installed and bound to the attached accessory".to_string()),
        Some("installedEarlier") => ("installed", "Installed (an accessory seen earlier is bound to WinUSB; none attached now)".to_string()),
        Some("missing") => ("missing", "Missing for the attached accessory".to_string()),
        _ if !facts.accessory_installed.is_empty() => ("installed", "Installed (no accessory attached now)".to_string()),
        _ => ("unknown", "Not known until a device is attached in accessory mode".to_string()),
    };
    let bound_by_windows = state == "notNeeded" && facts.windows;
    let already = if bound_by_windows {
        Some("No install is needed: WinUSB is already bound.".to_string())
    } else if !facts.accessory_installed.is_empty() {
        Some("The package is already installed. Remove it first to install it another way.".to_string())
    } else {
        None
    };
    let no_package = (!facts.accessory_inf).then(|| "The accessory driver package was not found next to the app.".to_string());
    let signed = action(
        "installSigned",
        "Install signed driver",
        true,
        if !facts.windows {
            not_windows()
        } else {
            no_package.clone().or(already.clone()).or_else(|| {
                (!facts.accessory_signed_catalog).then(|| "No properly signed catalog ships with this build yet, so the package cannot be installed the normal way.".to_string())
            })
        },
        None,
    );
    let local = action(
        "installLocal",
        "Install with a certificate made on this PC",
        true,
        if !facts.windows { not_windows() } else { no_package.or(already).or_else(|| facts.kit_tools_missing.clone()) },
        Some(LOCAL_CERT_CONFIRM),
    );
    let remove = action(
        "remove",
        "Remove",
        true,
        facts.accessory_installed.is_empty().then(|| "The package is not installed.".to_string()),
        Some("This removes the accessory WinUSB driver package and, if this PC made a certificate for it, that certificate. A device in accessory mode then has no driver until one is installed again."),
    );
    components.push(Component {
        id: "accessoryWinusb",
        label: "Accessory WinUSB driver",
        state,
        state_text,
        detail: Some(format!(
            "{}Options: (a) a device that describes itself to Windows (Microsoft OS descriptors) gets WinUSB without any install; (b) the signed package, once a signed catalog ships; (c) a package signed with a certificate made on this PC.",
            facts.accessory.as_ref().map(|(_, sentence)| format!("{sentence} ")).unwrap_or_default()
        )),
        actions: vec![signed, local, remove],
    });

    // ---- USB filter driver ----
    let (state, state_text) = match facts.filter_service.as_deref() {
        _ if !facts.windows => ("notNeeded", "Not needed on this system".to_string()),
        Some("running") => ("running", "Installed and running".to_string()),
        Some("stopped") => ("installed", "Installed, loads when a device is attached".to_string()),
        Some("notInstalled") => ("missing", "Not installed".to_string()),
        _ => ("unknown", "Not known".to_string()),
    };
    let installed = matches!(state, "running" | "installed") || !facts.filter_installed.is_empty();
    components.push(Component {
        id: "usbFilter",
        label: "USB filter driver",
        state,
        state_text,
        detail: Some("Switches a device into accessory mode without USB debugging.".to_string()),
        actions: vec![
            action(
                "install",
                "Install",
                true,
                if !facts.windows { not_windows() } else if installed { Some("It is already installed.".to_string()) } else { facts.filter_blocked.clone() },
                None,
            ),
            action(
                "remove",
                "Remove",
                true,
                facts.filter_installed.is_empty().then(|| "No package of it is installed.".to_string()),
                Some("This removes the USB filter driver. Devices are no longer switched to accessory mode without USB debugging."),
            ),
        ],
    });

    // ---- Virtual display driver ----
    let (state, state_text) = if !facts.windows {
        ("notNeeded", "Not used on this system".to_string())
    } else if facts.vdd_running {
        ("running", "Installed and running".to_string())
    } else {
        ("missing", facts.vdd_headline.clone().unwrap_or_else(|| "Not installed or not running".to_string()))
    };
    components.push(Component {
        id: "vdd",
        label: "Virtual display driver",
        state,
        state_text,
        detail: Some("Gives Windows an extra display to stream. Streaming a real display or the test pattern works without it.".to_string()),
        actions: vec![
            action(
                "install",
                "Install",
                true,
                if !facts.windows { not_windows() } else if facts.vdd_running { Some("It is already installed and running.".to_string()) } else { facts.vdd_blocked.clone() },
                None,
            ),
            action(
                "remove",
                "Remove",
                true,
                if !facts.windows { not_windows() } else if facts.vdd_running { None } else { Some("It is not installed.".to_string()) },
                Some("This removes the virtual display driver. Virtual displays disappear; a stream that shows one stops."),
            ),
        ],
    });

    ComponentsStatus { components, elevated: facts.elevated }
}

fn accessory_inf() -> Option<PathBuf> {
    let relative = [
        PathBuf::from("drivers").join("winusb").join(ACCESSORY_INF),
        PathBuf::from("windows-usb-driver").join("winusb-inf").join(ACCESSORY_INF),
        PathBuf::from("pc").join("windows-usb-driver").join("winusb-inf").join(ACCESSORY_INF),
    ];
    let mut roots = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        roots.extend(dir.ancestors().take(7).map(Path::to_path_buf));
    }
    if let Ok(dir) = std::env::current_dir() {
        roots.extend(dir.ancestors().take(7).map(Path::to_path_buf));
    }
    roots.iter().flat_map(|root| relative.iter().map(move |path| root.join(path))).find(|path| path.is_file())
}

/// The accessory catalog next to its INF, when Windows accepts its signature.
fn signed_catalog(platform: &dyn Platform, inf: &Path) -> Option<PathBuf> {
    let catalog = inf.with_file_name(ACCESSORY_CAT);
    (catalog.is_file() && platform.signer(&catalog).is_ok()).then_some(catalog)
}

fn adb_source(path: &Path, data_dir: Option<&Path>) -> AdbSource {
    if data_dir.is_some_and(|dir| path.starts_with(dir.join(TOOLS_DIR))) {
        AdbSource::AppData
    } else if path.parent().and_then(Path::file_name).is_some_and(|name| name.eq_ignore_ascii_case(TOOLS_DIR)) {
        AdbSource::Sdk
    } else {
        AdbSource::Path
    }
}

/// Takes one look at this PC. Read-only (runs `adb version` and `pnputil /enum-drivers`).
pub fn gather(platform: &dyn Platform, data_dir: &Path) -> Facts {
    let windows = cfg!(windows);
    let adb = crate::adb_bridge::find_adb().ok().map(|path| {
        let source = adb_source(&path, Some(data_dir));
        (path, source)
    });
    let adb_version = adb
        .as_ref()
        .and_then(|(path, _)| platform.run(path, &["version".into()], None).ok())
        .filter(RunOutput::ok)
        .and_then(|output| read_adb_version(&output.stdout));
    let app_copy = data_dir.join(TOOLS_DIR).join("adb.exe").is_file().then(|| {
        std::fs::read_to_string(data_dir.join(TOOLS_DIR).join("source.properties")).ok().and_then(|text| read_revision(&text)).unwrap_or_else(|| "not known".to_string())
    });
    let usb = windows.then(crate::usb_cable::driver_status);
    let drivers = if windows {
        platform.run(&platform.system_program("pnputil.exe"), &["/enum-drivers".into()], None).map(|output| output.stdout).unwrap_or_default()
    } else {
        String::new()
    };
    let inf = accessory_inf();
    let readiness = crate::driver_state::current();
    let blocked = |package: Package| {
        let readiness = crate::driver_signing::current(package);
        if readiness.can_install {
            None
        } else {
            Some(readiness.blocked_reason.unwrap_or_else(|| "Windows would not load this driver as things are now.".to_string()))
        }
    };
    Facts {
        windows,
        elevated: crate::elevation::status().elevated,
        adb_server_running: usb.as_ref().is_some_and(|usb| !usb.adb_server_pids.is_empty()),
        adb,
        adb_version,
        app_copy,
        accessory: usb.as_ref().map(|usb| (usb.accessory_driver.state.to_string(), usb.accessory_driver.message.clone())),
        accessory_inf: inf.is_some(),
        accessory_signed_catalog: inf.as_deref().is_some_and(|inf| signed_catalog(platform, inf).is_some()),
        accessory_installed: published_names(&drivers, ACCESSORY_INF),
        kit_tools_missing: find_kit_tools(&kits_bin()).err(),
        filter_service: usb.as_ref().map(|usb| usb.filter.service.to_string()),
        filter_installed: published_names(&drivers, FILTER_INF),
        filter_blocked: if windows { blocked(Package::UsbFilter) } else { None },
        vdd_running: readiness.driver_pipe,
        vdd_headline: Some(readiness.headline),
        vdd_blocked: if windows { blocked(Package::Vdd) } else { None },
    }
}

pub fn status(data_dir: &Path) -> ComponentsStatus {
    status_from(&gather(&System, data_dir))
}

fn component_label(id: &str) -> &'static str {
    match id {
        "platformTools" => "Android platform tools",
        "adbServer" => "The adb server",
        "accessoryWinusb" => "The accessory WinUSB driver",
        "usbFilter" => "The USB filter driver",
        "vdd" => "The virtual display driver",
        _ => "That part",
    }
}

/// Runs one action the owner pressed, then reads the list again. The action must be offered
/// and enabled in a fresh look, so a list that is out of date cannot start a disabled one.
pub fn run_action(data_dir: &Path, component: &str, action_id: &str) -> Result<ComponentsStatus, CommandError> {
    let facts = gather(&System, data_dir);
    let current = status_from(&facts);
    let offered = current
        .components
        .iter()
        .find(|entry| entry.id == component)
        .and_then(|entry| entry.actions.iter().find(|candidate| candidate.id == action_id))
        .ok_or_else(|| {
            CommandError::new(error_codes::INVALID_VALUE, format!("\"{action_id}\" is not an action of {}.", component_label(component).to_lowercase()))
                .with_hint("This is a fault in the app. Copy the details and report it.")
        })?;
    if let Some(why) = &offered.disabled_reason {
        return Err(CommandError::new(error_codes::INVALID_VALUE, format!("{} cannot do that now: {why}", component_label(component))).with_hint("The list was read again."));
    }
    let what = format!("{component} {action_id}");
    crate::event_log::info(None, "usb.component.start", format!("{what} started"));
    let result = perform_action(&facts, data_dir, component, action_id);
    match &result {
        Ok(note) => crate::event_log::info(None, "usb.component.done", format!("{what} done{}", note.as_deref().map(|note| format!(": {note}")).unwrap_or_default())),
        Err(error) => crate::event_log::warning(None, "usb.component.failed", format!("{what} failed: {} [{}]", error.message, error.detail.as_deref().unwrap_or(""))),
    }
    result?;
    Ok(status(data_dir))
}

fn plain_failure(code: &'static str, message: String, hint: &str) -> CommandError {
    CommandError::new(code, message).with_hint(hint.to_string())
}

fn perform_action(facts: &Facts, data_dir: &Path, component: &str, action_id: &str) -> Result<Option<String>, CommandError> {
    let platform = System;
    match (component, action_id) {
        ("platformTools", "install" | "update") => {
            let revision = install_platform_tools(&platform, data_dir)
                .map_err(|why| plain_failure(error_codes::ADB_MISSING, format!("Android platform tools were not installed. {why}"), "Check the internet connection and try again. Nothing was changed."))?;
            crate::adb_bridge::set_app_platform_tools(Some(data_dir.join(TOOLS_DIR)));
            Ok(Some(format!("revision {revision}")))
        }
        ("platformTools", "remove") => {
            remove_platform_tools(data_dir).map_err(|why| plain_failure(error_codes::STORE_WRITE, why, "Stop the adb server, then try again."))?;
            crate::adb_bridge::set_app_platform_tools(None);
            Ok(None)
        }
        ("adbServer", "start" | "stop") => {
            let (adb, _) = facts.adb.clone().ok_or_else(|| plain_failure(error_codes::ADB_MISSING, "adb is not installed.".to_string(), "Install Android platform tools first."))?;
            let verb = if action_id == "start" { "start-server" } else { "kill-server" };
            let output = platform
                .run(&adb, &[verb.to_string()], None)
                .map_err(|why| plain_failure(error_codes::ADB_SERVER, format!("adb could not be run: {why}"), "Check the adb install, then try again."))?;
            if !output.ok() {
                return Err(plain_failure(error_codes::ADB_SERVER, format!("adb {verb} did not work: {}", output.text()), "Another program may hold the adb server. Close it, then try again."));
            }
            Ok(None)
        }
        ("accessoryWinusb", "installSigned") => run_elevated(UsbTask::Install(UsbPackage::AccessorySigned)).map(|()| None),
        ("accessoryWinusb", "installLocal") => run_elevated(UsbTask::AccessoryLocalInstall).map(|()| None),
        ("accessoryWinusb", "remove") => remove_all(&facts.accessory_installed, UsbPackage::Accessory),
        ("usbFilter", "install") => {
            crate::driver_signing::require_installable(Package::UsbFilter)?;
            run_elevated(UsbTask::Install(UsbPackage::UsbFilter)).map(|()| None)
        }
        ("usbFilter", "remove") => remove_all(&facts.filter_installed, UsbPackage::UsbFilter),
        ("vdd", "install") => {
            crate::driver_signing::require_installable(Package::Vdd)?;
            crate::elevation::run(crate::elevation::Task::DriverInstall).map(|()| None)
        }
        ("vdd", "remove") => crate::elevation::run(crate::elevation::Task::DriverUninstall).map(|()| None),
        _ => Err(CommandError::new(error_codes::INVALID_VALUE, format!("\"{action_id}\" is not an action of {component}."))),
    }
}

/// Removes every installed copy of a package; says which ones were removed when one fails.
fn remove_all(published: &[String], package: UsbPackage) -> Result<Option<String>, CommandError> {
    let mut done = Vec::new();
    for name in published {
        if let Err(error) = run_elevated(UsbTask::Remove(package, name.clone())) {
            if done.is_empty() {
                return Err(error);
            }
            let message = format!("{} Removed before it failed: {}.", error.message, done.join(", "));
            return Err(CommandError { message, ..error });
        }
        done.push(name.clone());
    }
    Ok(Some(format!("removed {}", done.join(", "))))
}

// ---------------------------------------------------------------------------------------------
// The real system
// ---------------------------------------------------------------------------------------------

pub struct System;

impl Platform for System {
    fn run(&self, program: &Path, args: &[String], cwd: Option<&Path>) -> Result<RunOutput, String> {
        let mut command = std::process::Command::new(program);
        command.args(args).stdin(std::process::Stdio::null());
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window flashes up.
            command.creation_flags(0x0800_0000);
        }
        let output = command.output().map_err(|error| format!("{} could not be started: {error}", file_label(program)))?;
        Ok(RunOutput {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn download(&self, url: &str, to: &Path) -> Result<(), String> {
        if !url.starts_with("https://") {
            return Err("Only HTTPS addresses are downloaded.".to_string());
        }
        // Windows' own curl; HTTPS only, also when redirected; a generic client name.
        let args: Vec<String> = [
            "--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https", "--tlsv1.2", "--max-time", "900", "--user-agent", USER_AGENT, "--output",
        ]
        .iter()
        .map(|word| word.to_string())
        .chain([to.display().to_string(), url.to_string()])
        .collect();
        let output = self.run(&self.system_program("curl.exe"), &args, None)?;
        if output.ok() {
            Ok(())
        } else {
            Err(output.text())
        }
    }

    fn unpack(&self, archive: &Path, into: &Path) -> Result<(), String> {
        // Windows' own tar reads zip files and refuses absolute paths and ".." entries.
        let args = vec!["-x".to_string(), "-f".to_string(), archive.display().to_string(), "-C".to_string(), into.display().to_string()];
        let output = self.run(&self.system_program("tar.exe"), &args, None)?;
        if output.ok() {
            Ok(())
        } else {
            Err(output.text())
        }
    }

    fn signer(&self, file: &Path) -> Result<String, SignatureProblem> {
        platform::signer(file)
    }

    fn stamp(&self) -> String {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|time| time.as_millis()).unwrap_or(0);
        format!("{millis}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst))
    }

    fn system_program(&self, name: &str) -> PathBuf {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        Path::new(&root).join("System32").join(name)
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
    use windows::Win32::Security::WinTrust::{
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
        WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };

    use super::SignatureProblem;

    const TRUST_E_NOSIGNATURE: u32 = 0x800B_0100;
    const TRUST_E_SUBJECT_FORM_UNKNOWN: u32 = 0x800B_0003;
    const TRUST_E_PROVIDER_UNKNOWN: u32 = 0x800B_0001;

    /// Checks the file's own (embedded) signature and gives the signer's name.
    pub fn signer(file: &Path) -> Result<String, SignatureProblem> {
        if !file.is_file() {
            return Err(SignatureProblem::Unreadable("the file is not there".to_string()));
        }
        let path: Vec<u16> = file.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let mut info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR::from_raw(path.as_ptr()),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..Default::default()
        };
        let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = unsafe { WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as *mut _) } as u32;
        let name = if status == 0 { unsafe { signer_name(data.hWVTStateData) } } else { None };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        unsafe {
            WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as *mut _);
        }
        match status {
            0 => name.ok_or_else(|| SignatureProblem::Unreadable("the signer's name could not be read".to_string())),
            TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => Err(SignatureProblem::Unsigned),
            other => Err(SignatureProblem::Invalid(other)),
        }
    }

    unsafe fn signer_name(state: HANDLE) -> Option<String> {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let cert = (*(*signer).pasCertChain).pCert;
        if cert.is_null() {
            return None;
        }
        let mut buffer = [0u16; 512];
        let length = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buffer));
        (length > 1).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;

    use super::SignatureProblem;

    pub fn signer(_file: &Path) -> Result<String, SignatureProblem> {
        Err(SignatureProblem::Unreadable("signatures are checked on Windows only".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Records every program it is asked to run and answers from a script; downloads and
    /// unpacks only make files in a test folder.
    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        /// Programs (file names) that fail, with the step text that matches.
        failing: Vec<&'static str>,
        signer: Option<Result<String, SignatureProblem>>,
        /// What `unpack` makes: (relative path, contents).
        unpacked: Vec<(&'static str, &'static str)>,
        thumbprint: &'static str,
    }

    impl Platform for Fake {
        fn run(&self, program: &Path, args: &[String], _cwd: Option<&Path>) -> Result<RunOutput, String> {
            let line = format!("{} {}", file_label(program), args.join(" "));
            self.calls.borrow_mut().push(line.clone());
            if self.failing.iter().any(|fragment| line.contains(fragment)) {
                return Ok(RunOutput { code: Some(1), stdout: String::new(), stderr: format!("{line} failed") });
            }
            let stdout = if line.contains("New-SelfSignedCertificate") { format!("{}\r\n", self.thumbprint) } else { String::new() };
            Ok(RunOutput { code: Some(0), stdout, stderr: String::new() })
        }
        fn download(&self, url: &str, to: &Path) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("download {url}"));
            std::fs::write(to, b"zip").map_err(|error| error.to_string())
        }
        fn unpack(&self, _archive: &Path, into: &Path) -> Result<(), String> {
            for (path, text) in &self.unpacked {
                let file = into.join(path);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            Ok(())
        }
        fn signer(&self, _file: &Path) -> Result<String, SignatureProblem> {
            self.signer.clone().unwrap_or(Err(SignatureProblem::Unsigned))
        }
        fn stamp(&self) -> String {
            "1".to_string()
        }
        fn system_program(&self, name: &str) -> PathBuf {
            PathBuf::from(name.rsplit('\\').next().unwrap())
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("uberdisplay-usb-components-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn google_tools() -> Fake {
        Fake {
            signer: Some(Ok("Google LLC".to_string())),
            unpacked: vec![("platform-tools/adb.exe", "adb"), ("platform-tools/source.properties", "Pkg.Desc=Android\nPkg.Revision=35.0.2\n")],
            ..Fake::default()
        }
    }

    #[test]
    fn platform_tools_come_from_google_and_are_put_in_place() {
        let data = scratch("install");
        let fake = google_tools();
        assert_eq!(install_platform_tools(&fake, &data).unwrap(), "35.0.2");
        assert!(data.join(TOOLS_DIR).join("adb.exe").is_file());
        assert_eq!(fake.calls.borrow()[0], format!("download {PLATFORM_TOOLS_URL}"));
        assert!(PLATFORM_TOOLS_URL.starts_with("https://dl.google.com/"));
        // The download folder is gone afterwards.
        let left: Vec<_> = std::fs::read_dir(&data).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from(TOOLS_DIR)]);
        // An update replaces the copy.
        install_platform_tools(&fake, &data).unwrap();
        assert!(data.join(TOOLS_DIR).join("adb.exe").is_file());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn adb_that_google_did_not_sign_is_not_used() {
        for signer in [Ok("Someone Else Ltd".to_string()), Err(SignatureProblem::Unsigned), Err(SignatureProblem::Invalid(0x800B_0109))] {
            let data = scratch("unsigned");
            let fake = Fake { signer: Some(signer.clone()), ..google_tools() };
            let error = install_platform_tools(&fake, &data).unwrap_err();
            assert!(error.contains("not used"), "{error}");
            assert!(!data.join(TOOLS_DIR).exists(), "nothing is put in place for {signer:?}");
            let _ = std::fs::remove_dir_all(&data);
        }
        assert!(is_google("Google LLC") && is_google("Google Inc") && !is_google("Not Google LLC") && !is_google("Googler"));
    }

    #[test]
    fn a_download_without_adb_or_into_a_used_folder_is_refused() {
        let data = scratch("noadb");
        let fake = Fake { unpacked: vec![("readme.txt", "x")], ..google_tools() };
        assert!(install_platform_tools(&fake, &data).unwrap_err().contains("adb.exe"));
        // The download folder must be new: one that is already there is not reused.
        std::fs::create_dir(data.join(format!("{TOOLS_DIR}-download-1"))).unwrap();
        assert!(install_platform_tools(&google_tools(), &data).unwrap_err().contains("new folder"));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn unpacked_files_must_stay_inside_their_folder() {
        let root = Path::new(r"C:\data\platform-tools-download-1\unpacked");
        assert!(stays_inside(root, &root.join("platform-tools").join("adb.exe")));
        assert!(!stays_inside(root, Path::new(r"C:\data\evil.exe")));
        assert!(!stays_inside(root, &root.join("..").join("..").join("evil.exe")));
        let real = scratch("tree");
        std::fs::create_dir_all(real.join("a").join("b")).unwrap();
        std::fs::write(real.join("a").join("b").join("c.txt"), "c").unwrap();
        assert_eq!(check_unpacked(&real), Ok(()));
        let _ = std::fs::remove_dir_all(&real);
    }

    #[test]
    fn versions_are_read_from_adb_and_the_package() {
        assert_eq!(read_adb_version("Android Debug Bridge version 1.0.41\nVersion 35.0.2-12147458\nInstalled as C:\\x\\adb.exe\n").as_deref(), Some("35.0.2-12147458"));
        assert_eq!(read_adb_version("Android Debug Bridge version 1.0.32\n").as_deref(), Some("Android Debug Bridge version 1.0.32"));
        assert_eq!(read_revision("Pkg.UserSrc=false\r\nPkg.Revision=35.0.2\r\n").as_deref(), Some("35.0.2"));
        assert_eq!(read_revision("Pkg.Revision=35;calc\n"), None);
    }

    #[test]
    fn adb_is_recognised_in_each_place() {
        let data = Path::new(r"C:\Users\x\AppData\Roaming\app");
        assert_eq!(adb_source(&data.join(TOOLS_DIR).join("adb.exe"), Some(data)), AdbSource::AppData);
        assert_eq!(adb_source(Path::new(r"C:\Users\x\AppData\Local\Android\Sdk\platform-tools\adb.exe"), Some(data)), AdbSource::Sdk);
        assert_eq!(adb_source(Path::new(r"C:\tools\adb.exe"), Some(data)), AdbSource::Path);
    }

    fn windows_facts() -> Facts {
        Facts { windows: true, accessory_inf: true, ..Facts::default() }
    }

    fn component<'a>(status: &'a ComponentsStatus, id: &str) -> &'a Component {
        status.components.iter().find(|entry| entry.id == id).unwrap()
    }

    fn act<'a>(component: &'a Component, id: &str) -> &'a ActionInfo {
        component.actions.iter().find(|action| action.id == id).unwrap()
    }

    #[test]
    fn missing_adb_offers_the_download_and_blocks_the_server_buttons() {
        let status = status_from(&windows_facts());
        let tools = component(&status, "platformTools");
        assert_eq!(tools.state, "missing");
        assert!(act(tools, "install").enabled && !act(tools, "install").needs_admin);
        let server = component(&status, "adbServer");
        assert_eq!(server.state, "notNeeded");
        assert!(!act(server, "start").enabled && !act(server, "stop").enabled);
    }

    #[test]
    fn each_adb_place_and_the_server_state_are_shown() {
        for (source, text) in [(AdbSource::Path, "PATH"), (AdbSource::Sdk, "Android SDK"), (AdbSource::AppData, "this app")] {
            let facts = Facts { adb: Some((PathBuf::from("adb.exe"), source)), adb_version: Some("35.0.2".into()), ..windows_facts() };
            let tools = component(&status_from(&facts), "platformTools").clone();
            assert_eq!(tools.state, "installed");
            assert!(tools.state_text.contains(text), "{}", tools.state_text);
            assert!(tools.detail.unwrap().contains("35.0.2"));
        }
        let running = Facts { adb: Some((PathBuf::from("adb.exe"), AdbSource::Path)), adb_server_running: true, ..windows_facts() };
        let status = status_from(&running);
        let server = component(&status, "adbServer");
        assert_eq!(server.state, "running");
        assert!(server.state_text.contains("holds the adb interface"));
        let stop = act(server, "stop");
        assert!(stop.enabled && stop.confirm.as_deref().unwrap().contains("disconnected"), "stopping needs the owner's confirmation");
        assert!(!act(server, "start").enabled);
    }

    #[test]
    fn the_downloaded_copy_can_be_updated_and_removed() {
        let facts = Facts { adb: Some((PathBuf::from("adb.exe"), AdbSource::AppData)), app_copy: Some("35.0.2".into()), ..windows_facts() };
        let status = status_from(&facts);
        let tools = component(&status, "platformTools");
        assert!(act(tools, "update").enabled && act(tools, "remove").confirm.is_some());
        assert!(tools.actions.iter().all(|action| action.id != "install"));
    }

    #[test]
    fn accessory_winusb_states_and_options() {
        let bound = Facts { accessory: Some(("bound".into(), "WinUSB is bound".into())), ..windows_facts() };
        let status = status_from(&bound);
        let accessory = component(&status, "accessoryWinusb");
        assert_eq!(accessory.state, "notNeeded");
        assert!(accessory.state_text.contains("No install needed"));
        assert!(!act(accessory, "installLocal").enabled);

        let earlier = Facts { accessory: Some(("installedEarlier".into(), String::new())), accessory_installed: vec!["oem7.inf".into()], ..windows_facts() };
        let status = status_from(&earlier);
        let accessory = component(&status, "accessoryWinusb");
        assert_eq!(accessory.state_text, "Installed (an accessory seen earlier is bound to WinUSB; none attached now)");
        assert!(act(accessory, "remove").enabled);

        let missing = Facts { accessory: Some(("missing".into(), String::new())), ..windows_facts() };
        let status = status_from(&missing);
        let accessory = component(&status, "accessoryWinusb");
        assert_eq!(accessory.state, "missing");
        // (b) waits for a signed catalog; (c) is offered behind its confirmation.
        assert!(!act(accessory, "installSigned").enabled);
        assert!(act(accessory, "installSigned").disabled_reason.as_deref().unwrap().contains("signed catalog"));
        let local = act(accessory, "installLocal");
        assert!(local.enabled && local.needs_admin);
        let confirm = local.confirm.as_deref().unwrap();
        assert!(confirm.contains("Trusted Root") && confirm.contains("Trusted Publishers") && confirm.contains("deleted"));

        let signed = Facts { accessory_signed_catalog: true, ..missing.clone() };
        assert!(act(component(&status_from(&signed), "accessoryWinusb"), "installSigned").enabled);

        let no_kit = Facts { kit_tools_missing: Some("needs makecat".into()), ..missing };
        assert!(act(component(&status_from(&no_kit), "accessoryWinusb"), "installLocal").disabled_reason.as_deref().unwrap().contains("makecat"));
        assert_eq!(component(&status_from(&windows_facts()), "accessoryWinusb").state, "unknown");
    }

    #[test]
    fn driver_installs_are_gated_by_whether_windows_would_load_them() {
        let blocked = Facts {
            filter_service: Some("notInstalled".into()),
            filter_blocked: Some("Test mode is off.".into()),
            vdd_blocked: Some("The package is not signed.".into()),
            ..windows_facts()
        };
        let status = status_from(&blocked);
        let filter = component(&status, "usbFilter");
        assert_eq!(filter.state, "missing");
        assert_eq!(act(filter, "install").disabled_reason.as_deref(), Some("Test mode is off."));
        let vdd = component(&status, "vdd");
        assert_eq!(act(vdd, "install").disabled_reason.as_deref(), Some("The package is not signed."));
        let open = Facts { filter_service: Some("notInstalled".into()), ..windows_facts() };
        let status = status_from(&open);
        assert!(act(component(&status, "usbFilter"), "install").enabled);
        assert!(act(component(&status, "vdd"), "install").needs_admin);
        let running = Facts { filter_service: Some("running".into()), filter_installed: vec!["oem3.inf".into()], vdd_running: true, ..windows_facts() };
        let status = status_from(&running);
        assert_eq!(component(&status, "usbFilter").state, "running");
        assert!(!act(component(&status, "usbFilter"), "install").enabled && act(component(&status, "usbFilter"), "remove").enabled);
        assert_eq!(component(&status, "vdd").state, "running");
    }

    #[test]
    fn nothing_is_offered_off_windows() {
        let status = status_from(&Facts::default());
        for id in ["accessoryWinusb", "usbFilter", "vdd"] {
            let entry = component(&status, id);
            assert_eq!(entry.state, "notNeeded");
            assert!(entry.actions.iter().all(|action| !action.enabled || action.id == "remove"), "{id}");
        }
    }

    #[test]
    fn usb_tasks_accept_only_their_exact_arguments() {
        let words = |list: &[&str]| list.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        assert!(parse_usb_task("service-start", &[]).is_none());
        assert_eq!(parse_usb_task("usb-driver-install", &words(&["usbFilter"])).unwrap().unwrap(), UsbTask::Install(UsbPackage::UsbFilter));
        assert_eq!(parse_usb_task("usb-accessory-local-install", &[]).unwrap().unwrap(), UsbTask::AccessoryLocalInstall);
        assert_eq!(
            parse_usb_task("usb-driver-remove", &words(&["accessory", "OEM12.inf"])).unwrap().unwrap(),
            UsbTask::Remove(UsbPackage::Accessory, "oem12.inf".into())
        );
        for (name, args) in [
            ("usb-driver-install", words(&[])),
            ("usb-driver-install", words(&["accessory"])),
            ("usb-driver-install", words(&["usbFilter", "extra"])),
            ("usb-driver-install", words(&["C:\\evil.inf"])),
            ("usb-accessory-local-install", words(&["x"])),
            ("usb-driver-remove", words(&["usbFilter"])),
            ("usb-driver-remove", words(&["usbFilter", "uberdisplay_usbflt.inf"])),
            ("usb-driver-remove", words(&["usbFilter", "oem.inf"])),
            ("usb-driver-remove", words(&["usbFilter", "oem1.inf /force"])),
            ("usb-driver-remove", words(&["usbFilter", "..\\oem1.inf"])),
            ("usb-driver-remove", words(&["display", "oem1.inf"])),
            ("usb-driver-remove", words(&["usbFilter", "oem123456.inf"])),
        ] {
            assert!(parse_usb_task(name, &args).unwrap().is_err(), "{name} {args:?} was accepted");
        }
        // What the parent puts on the command line reads back as the same task.
        for task in [UsbTask::Install(UsbPackage::AccessorySigned), UsbTask::AccessoryLocalInstall, UsbTask::Remove(UsbPackage::UsbFilter, "oem4.inf".into())] {
            assert_eq!(parse_usb_task(task.name(), &task.args()).unwrap().unwrap(), task);
        }
    }

    #[test]
    fn a_filter_install_that_would_not_load_is_refused_by_the_task_itself() {
        let fake = Fake::default();
        let refused = perform_with(&UsbTask::Install(UsbPackage::UsbFilter), &fake, &|_| Some("Test mode is off.".to_string()));
        assert_eq!(refused, Err(ERROR_INVALID_IMAGE_HASH));
        assert!(fake.calls.borrow().is_empty(), "pnputil was not run");
        assert!(task_error(&UsbTask::Install(UsbPackage::UsbFilter), ERROR_INVALID_IMAGE_HASH).message.contains("would not load"));
    }

    #[test]
    fn installed_packages_are_found_by_their_original_name() {
        let output = "Microsoft PnP Utility\r\n\r\nPublished Name:     oem12.inf\r\nOriginal Name:      uberdisplay_accessory.inf\r\nProvider Name:      UberDisplay\r\n\r\nNom publié :     oem3.inf\r\nNom d'origine :  uberdisplay_usbflt.inf\r\n\r\nPublished Name: oem4.inf\r\nOriginal Name: other.inf\r\n";
        assert_eq!(published_names(output, ACCESSORY_INF), vec!["oem12.inf"]);
        assert_eq!(published_names(output, FILTER_INF), vec!["oem3.inf"]);
        assert!(published_names(output, "missing.inf").is_empty());
        assert!(is_published_name("oem0.inf") && !is_published_name("oem.inf") && !is_published_name("xoem1.inf"));
    }

    fn kit() -> KitTools {
        KitTools { makecat: PathBuf::from("makecat.exe"), signtool: PathBuf::from("signtool.exe") }
    }

    fn accessory_inf_in(dir: &Path) -> PathBuf {
        let inf = dir.join(ACCESSORY_INF);
        std::fs::write(&inf, "[Version]\r\nCatalogFile = uberdisplay_accessory.cat\r\n").unwrap();
        inf
    }

    #[test]
    fn option_c_signs_trusts_installs_and_deletes_the_private_key() {
        let dir = scratch("local");
        let fake = Fake { thumbprint: "0123456789ABCDEF0123456789ABCDEF01234567", ..Fake::default() };
        install_accessory_local(&fake, &kit(), &accessory_inf_in(&dir), &dir.join("work")).unwrap();
        let calls = fake.calls.borrow().join("\n");
        let order = ["makecat.exe -v catalog.cdf", "New-SelfSignedCertificate", "signtool.exe sign", "-DeleteKey", "-addstore Root", "-addstore TrustedPublisher", "pnputil.exe /add-driver"];
        let mut at = 0;
        for step in order {
            let found = calls[at..].find(step).unwrap_or_else(|| panic!("{step} missing or out of order in\n{calls}"));
            at += found;
        }
        assert!(!dir.join("work").exists(), "the working folder is removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn option_c_deletes_the_key_when_signing_fails_and_untrusts_when_the_install_fails() {
        let dir = scratch("localfail");
        let fake = Fake { thumbprint: "0123456789ABCDEF0123456789ABCDEF01234567", failing: vec!["signtool.exe"], ..Fake::default() };
        assert!(install_accessory_local(&fake, &kit(), &accessory_inf_in(&dir), &dir.join("w1")).is_err());
        let calls = fake.calls.borrow().join("\n");
        assert!(calls.contains("-DeleteKey") && !calls.contains("-addstore"), "{calls}");

        let fake = Fake { thumbprint: "0123456789ABCDEF0123456789ABCDEF01234567", failing: vec!["pnputil.exe"], ..Fake::default() };
        assert!(install_accessory_local(&fake, &kit(), &accessory_inf_in(&dir), &dir.join("w2")).is_err());
        let calls = fake.calls.borrow().join("\n");
        assert!(calls.contains("-delstore Root 0123456789ABCDEF0123456789ABCDEF01234567") && calls.contains("-delstore TrustedPublisher"), "{calls}");

        // No thumbprint reported: stop before anything is signed or trusted.
        let fake = Fake { thumbprint: "not-a-thumbprint", ..Fake::default() };
        assert!(install_accessory_local(&fake, &kit(), &accessory_inf_in(&dir), &dir.join("w3")).is_err());
        assert!(!fake.calls.borrow().join("\n").contains("signtool"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_the_accessory_package_also_removes_the_local_certificate() {
        let fake = Fake::default();
        remove_package(&fake, "oem12.inf", true).unwrap();
        let calls = fake.calls.borrow().join("\n");
        assert!(calls.contains("pnputil.exe /delete-driver oem12.inf /uninstall"));
        assert!(calls.contains(&format!("-delstore Root {LOCAL_CERT_NAME}")) && calls.contains("-delstore TrustedPublisher"));
        let fake = Fake::default();
        remove_package(&fake, "oem3.inf", false).unwrap();
        assert!(!fake.calls.borrow().join("\n").contains("certutil"));
    }

    #[test]
    fn the_catalog_definition_names_the_package() {
        let text = catalog_definition(ACCESSORY_CAT, ACCESSORY_INF);
        assert!(text.contains("Name=uberdisplay_accessory.cat") && text.contains("<hash>uberdisplay_accessory.inf=uberdisplay_accessory.inf"));
    }

    #[test]
    fn kit_tools_are_found_or_explained() {
        let none = scratch("nokit");
        assert!(find_kit_tools(&none).unwrap_err().contains("makecat"));
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let bin = none.join("10.0.26100.0").join(arch);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("makecat.exe"), "").unwrap();
        std::fs::write(bin.join("signtool.exe"), "").unwrap();
        assert_eq!(find_kit_tools(&none).unwrap().makecat, bin.join("makecat.exe"));
        let _ = std::fs::remove_dir_all(&none);
    }
}
