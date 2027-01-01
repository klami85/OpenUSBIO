use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod catalog;
mod driver;
mod elevation;
mod gui;
mod i18n;
mod instrument;
mod proxy;
mod release;
mod report;
mod service;
mod windows_app;
pub const PRODUCT_NAME: &str = "OpenUSBIO Manager";
pub use gui::run as run_gui;

const SDK_NAMES: [&str; 4] = ["i1Pro.dll", "i1Pro64.dll", "EyeOne.dll", "EyeOne64.dll"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Architecture {
    X86,
    X64,
}

impl fmt::Display for Architecture {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::X86 => "x86",
            Self::X64 => "x64",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum App {
    PatchTool,
    Cta,
    I1Profiler,
    I1Diagnostics,
    Fiery,
    EfiColorVerifier,
    VersaWorks,
    VersaWorksDual,
    Onyx,
    Pantone,
    Flexi,
    Curve4,
    ColorThink4,
    ProfileMaker,
    Generic,
}

impl App {
    fn from_executable(path: &Path) -> Option<Self> {
        catalog::current().rule(path).map(|rule| rule.app)
    }

    fn uses_shared_xrite_sdk(self) -> bool {
        matches!(self, Self::I1Profiler | Self::I1Diagnostics | Self::Pantone)
    }

    fn requires_xrite_guid(self) -> bool {
        self.uses_shared_xrite_sdk() || self == Self::ProfileMaker
    }
}

struct Candidate {
    executable: PathBuf,
    version: String,
}

struct Installation {
    name: String,
    candidate: Candidate,
    architecture: Architecture,
    libraries: Vec<PathBuf>,
    proxies: Vec<proxy::InstalledProxy>,
    launches: Vec<PathBuf>,
    shared: Option<SharedSdk>,
}

impl Installation {
    fn uses_xrite_detection(&self) -> bool {
        self.shared == Some(SharedSdk::XRite)
            || App::from_executable(&self.candidate.executable).is_some_and(App::requires_xrite_guid)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SharedSdk {
    Efi,
    EfiLegacy,
    XRite,
}

impl SharedSdk {
    fn name(self) -> &'static str {
        match self {
            Self::Efi => "Common files for EFI applications",
            Self::EfiLegacy => "Common files for legacy EFI applications",
            Self::XRite => "Common files for X-Rite applications",
        }
    }

    fn relative_directory(self) -> &'static str {
        match self {
            Self::Efi => r"Common Files\EFI\EFI Measurement Service\i1ProSDK",
            Self::EfiLegacy => r"Common Files\EFI\EFI ES-1000 Service",
            Self::XRite => r"X-Rite\Devices\i1pro",
        }
    }

    fn service_name(self) -> &'static str {
        match self {
            Self::Efi => "EFI Measurement Service",
            Self::EfiLegacy => "EFI ES-1000 Service",
            Self::XRite => "xrdd.exe",
        }
    }

    fn service_sdk(self, executable: &Path) -> Option<PathBuf> {
        let directory = executable.parent()?;
        Some(match self {
            Self::Efi => directory.join("i1ProSDK"),
            Self::EfiLegacy => directory.to_owned(),
            Self::XRite => directory.parent()?.join("i1pro"),
        })
    }

    fn service_hint(self) -> &'static str {
        match self {
            Self::Efi => "The Manager will temporarily stop EFI Measurement Service if it is running.",
            Self::EfiLegacy => "The Manager will close ES1000Server.exe and ES1000Service.exe before changing the SDK.",
            Self::XRite => "The Manager will end the XRDD process before changing this SDK. Windows handles its automatic restart.",
        }
    }

    fn library(self, root: &Path) -> Vec<PathBuf> {
        match self {
            Self::Efi => matching_libraries(root, Architecture::X64, &["i1Pro64.dll"]),
            Self::EfiLegacy => matching_libraries(root, Architecture::X86, &["i1Pro.dll", "EyeOne.dll"]),
            Self::XRite => matching_libraries(root, Architecture::X86, &["i1Pro.dll"]),
        }
    }
}

#[derive(Default)]
struct Discovery {
    candidates: BTreeMap<PathBuf, Candidate>,
    xrd_sdk: Option<PathBuf>,
    efi_sdk: Option<PathBuf>,
    efi_legacy_sdk: Option<PathBuf>,
    shortcuts: BTreeMap<PathBuf, PathBuf>,
    program_files: Vec<PathBuf>,
    resolved: std::collections::BTreeSet<String>,
}

impl Discovery {
    fn shared_libraries(&self, sdk: SharedSdk) -> Vec<PathBuf> {
        let service = match sdk {
            SharedSdk::Efi => &self.efi_sdk,
            SharedSdk::EfiLegacy => &self.efi_legacy_sdk,
            SharedSdk::XRite => &self.xrd_sdk,
        };
        service
            .iter()
            .cloned()
            .chain(self.program_files.iter().map(|root| root.join(sdk.relative_directory())))
            .map(|path| sdk.library(&path))
            .find(|libraries| !libraries.is_empty())
            .unwrap_or_default()
    }
}

fn onyx_root(path: &Path) -> Option<&Path> {
    let parent = path.parent()?;
    let group = parent.file_name()?.to_str()?.to_ascii_lowercase();
    match group.as_str() {
        "server" | "preflight" => parent.parent(),
        "bin"
            if parent
                .parent()?
                .file_name()?
                .eq_ignore_ascii_case("MediaManager") =>
        {
            parent.parent()?.parent()
        }
        _ => Some(parent),
    }
}

// PathBuf::join preserves separators embedded in catalog and cache strings.
// The Windows shell expects backslashes, including for icon lookup.
fn windows_path(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
    for unit in &mut units {
        if *unit == b'/' as u16 { *unit = b'\\' as u16; }
    }
    std::ffi::OsString::from_wide(&units).into()
}

fn onyx_launches(root: &Path) -> Vec<PathBuf> {
    [
        "Server/postershop.exe",
        "MediaManager/bin/MediaManager.exe",
        "Preflight/preflightLauncher.exe",
        "ripqueue.exe",
    ]
    .iter()
    .map(|name| windows_path(&root.join(name)))
    .filter(|path| pe_architecture(path, false).is_ok())
    .collect()
}

fn profilemaker_launches(root: &Path) -> Vec<PathBuf> {
    ["ProfileMaker.exe", "ProfileEditor.exe", "MeasureTool.exe", "ColorPicker.exe", "CalibrationLoader.exe"]
        .iter().map(|name| windows_path(&root.join(name))).filter(|path| pe_architecture(path, false).is_ok()).collect()
}

fn inspect_children(discovery: &mut Discovery, parent: &Path, prefixes: &[String]) {
    if let Ok(entries) = parent.read_dir() {
        for item in entries.flatten() {
            let name = item.file_name().to_string_lossy().to_ascii_lowercase();
            if prefixes.iter().any(|prefix| name.starts_with(&prefix.to_ascii_lowercase()))
                && item.file_type().is_ok_and(|kind| kind.is_dir())
            {
                inspect_root(discovery, &item.path(), "");
            }
        }
    }
}

fn pe_architecture(path: &Path, expect_dll: bool) -> io::Result<Architecture> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Unsupported PE file");
    let mut file = File::open(path)?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(invalid());
    }
    let offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut header = [0; 26];
    file.read_exact(&mut header)?;
    let flags = u16::from_le_bytes([header[22], header[23]]);
    let optional_size = u16::from_le_bytes([header[20], header[21]]);
    if &header[..4] != b"PE\0\0"
        || flags & 0x0002 == 0
        || (flags & 0x2000 != 0) != expect_dll
        || optional_size < 2
    {
        return Err(invalid());
    }
    match (
        u16::from_le_bytes([header[4], header[5]]),
        u16::from_le_bytes([header[24], header[25]]),
    ) {
        (0x014c, 0x010b) => Ok(Architecture::X86),
        (0x8664, 0x020b) => Ok(Architecture::X64),
        _ => Err(invalid()),
    }
}

fn add_candidate(discovery: &mut Discovery, path: &Path, version: &str) {
    let Some((app, id)) = catalog::current().rule(path).map(|rule| (rule.app, rule.id.clone())) else {
        return;
    };
    if discovery.resolved.contains(&id) {
        return;
    }
    if let Ok(key) = fs::canonicalize(path) {
        let (key, executable) = if app == App::Onyx {
            let Some(root) = onyx_root(path) else { return };
            let Some(executable) = onyx_launches(root).into_iter().next() else {
                return;
            };
            (fs::canonicalize(&executable).unwrap_or(key), executable)
        } else if app == App::ProfileMaker {
            let Some(root) = path.parent() else { return };
            let Some(executable) = profilemaker_launches(root).into_iter().next() else { return };
            (fs::canonicalize(&executable).unwrap_or(key), executable)
        } else {
            (key, path.to_owned())
        };
        let candidate = discovery
            .candidates
            .entry(key)
            .or_insert_with(|| Candidate {
                executable: windows_path(&executable),
                version: String::new(),
            });
        if candidate.version.is_empty() {
            candidate.version = version.to_owned();
        }
    }
}

fn known_installation(root: &Path) -> Option<PathBuf> {
    let mut discovery = Discovery::default();
    if root.is_file() {
        add_candidate(&mut discovery, root, "");
    } else {
        inspect_root(&mut discovery, root, "");
    }
    let mut candidates = discovery.candidates.into_values()
        .filter(|candidate| pe_architecture(&candidate.executable, false).is_ok());
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first.executable)
}

fn local_sdk(exe: &Path, arch: Architecture) -> Vec<PathBuf> {
    exe.parent().map_or_else(Vec::new, |dir| matching_libraries(dir, arch, &SDK_NAMES))
}

fn needs_library_picker(exe: &Path) -> io::Result<bool> {
    let arch = pe_architecture(exe, false)?;
    let Some(app) = App::from_executable(exe) else {
        return Ok(local_sdk(exe, arch).is_empty());
    };
    // Service paths are resolved by the full scan, not by inspecting the EXE folder.
    if app.uses_shared_xrite_sdk() || matches!(app, App::Fiery | App::EfiColorVerifier) {
        return Ok(false);
    }
    let candidate = Candidate { executable: exe.to_owned(), version: String::new() };
    Ok(automatic_libraries(app, &candidate, arch, &Discovery::default()).is_empty())
}

fn inspect_root(discovery: &mut Discovery, path: &Path, version: &str) {
    let root = if path.is_file() {
        add_candidate(discovery, path, version);
        path.parent()
    } else {
        Some(path)
    };
    if let Some(root) = root {
        let directories = catalog::current().scan_directories.clone();
        for directory in directories.iter().map(|directory| root.join(directory)) {
            if let Ok(entries) = directory.read_dir() {
                for entry in entries.flatten() {
                    add_candidate(discovery, &entry.path(), version);
                }
            }
        }
    }
}

// Check only explicitly recorded EXE paths first. A valid PE and matching SDK
// are required before suppressing the ordinary discovery of a single-installation product.
fn discover_defaults(discovery: &mut Discovery, system_drive: Option<&Path>) {
    let rules = catalog::current().rules.iter()
        .map(|r| (r.id.clone(), r.app, r.default_paths.clone(), r.multiple_installations))
        .collect::<Vec<_>>();
    let program_files = discovery.program_files.clone();
    for (id, app, paths, multiple) in rules {
        'paths: for entry in paths {
            let roots = match entry.root.as_str() {
                "program-files" => program_files.clone(),
                "system-drive" => system_drive.into_iter().map(Path::to_owned).collect(),
                _ => continue,
            };
            for root in roots {
                let executable = windows_path(&root.join(&entry.path));
                if !catalog::current().rule(&executable).is_some_and(|rule| rule.id == id) {
                    continue;
                }
                let Ok(architecture) = pe_architecture(&executable, false) else { continue };
                let candidate = Candidate { executable: executable.clone(), version: String::new() };
                if automatic_libraries(app, &candidate, architecture, discovery).is_empty() {
                    continue;
                }
                let version = proxy::file_version(&executable).unwrap_or_default();
                if !multiple {
                    // Drop stale automatic cache entries for this product. Manual additions
                    // are processed separately after discovery, and never suppressed.
                    discovery.candidates.retain(|_, candidate| {
                        !catalog::current().rule(&candidate.executable).is_some_and(|r| r.id == id)
                    });
                }
                add_candidate(discovery, &executable, &version);
                if !multiple && discovery.candidates.values().any(|candidate| {
                    catalog::current().rule(&candidate.executable).is_some_and(|rule| rule.id == id)
                }) {
                    discovery.resolved.insert(id.clone());
                    break 'paths;
                }
            }
        }
    }
}

fn discover(mut discovery: Discovery) -> io::Result<Discovery> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    for variable in ["ProgramW6432", "ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(path) = env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()) {
            if !discovery.program_files.iter().any(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str())) {
                discovery.program_files.push(path);
            }
        }
    }
    let system_drive = env::var_os("SystemDrive")
        .map(|drive| PathBuf::from(format!("{}\\", drive.to_string_lossy())))
        .filter(|path| path.is_absolute());
    discover_defaults(&mut discovery, system_drive.as_deref());
    let result = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .env("OPENUSBIO_DISCOVERY_HINTS", catalog::current().hints_excluding(&discovery.resolved))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("windows-discovery.ps1"),
        ])
        .output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).trim(),
        ));
    }
    for line in String::from_utf8_lossy(&result.stdout).lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(kind), Some(path)) = (fields.next(), fields.next()) else {
            continue;
        };
        let path = Path::new(path.trim());
        if !path.is_absolute() {
            continue;
        }
        let version = fields.next().unwrap_or_default().trim();
        match kind {
            "app" => inspect_root(&mut discovery, path, version),
            "shortcut" => add_candidate(&mut discovery, path, version),
            "launch-link" => {
                add_candidate(&mut discovery, path, "");
                if let Ok(key) = fs::canonicalize(path) {
                    let link = Path::new(version);
                    if link.is_absolute() && link.is_file() {
                        discovery.shortcuts.insert(key, link.to_owned());
                    }
                }
            }
            "fixed-drive" | "app-data" | "program-files" => {
                if kind == "program-files" && !discovery.program_files.iter().any(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str())) {
                    discovery.program_files.push(path.to_owned());
                }
                let roots = catalog::current().scan_roots.iter()
                    .filter(|root| root.root == kind && (root.applications.is_empty()
                        || root.applications.iter().any(|id| !discovery.resolved.contains(id))))
                    .map(|root| (root.directory.clone(), root.prefixes.clone()))
                    .collect::<Vec<_>>();
                for (directory, prefixes) in roots {
                    let directory = path.join(directory);
                    if prefixes.is_empty() {
                        inspect_root(&mut discovery, &directory, "");
                    } else {
                        inspect_children(&mut discovery, &directory, &prefixes);
                    }
                }
                if kind == "app-data" {
                    if let Ok(entries) = path.read_dir() {
                        for entry in entries.flatten().filter(|entry| {
                            entry.file_name().to_string_lossy().to_ascii_lowercase().starts_with("apps")
                        }) {
                            inspect_children(&mut discovery, &entry.path(), &["sai production suite".to_owned(), "flexi".to_owned()]);
                        }
                    }
                }
            }
            "xrdd.exe" => {
                discovery.xrd_sdk = SharedSdk::XRite.service_sdk(path);
            }
            "EFI Measurement Service" => {
                discovery.efi_sdk = SharedSdk::Efi.service_sdk(path);
            }
            "EFI ES-1000 Service" => {
                discovery.efi_legacy_sdk = SharedSdk::EfiLegacy.service_sdk(path);
            }
            _ => {}
        }
    }
    Ok(discovery)
}

fn matching_libraries(root: &Path, architecture: Architecture, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| windows_path(&root.join(name)))
        .filter(|path| {
            proxy::sdk_architecture(path) == Some(architecture)
                && (pe_architecture(path, true).ok() == Some(architecture) || proxy::repairable(path))
        })
        .collect()
}

fn automatic_libraries(
    app: App,
    candidate: &Candidate,
    architecture: Architecture,
    discovery: &Discovery,
) -> Vec<PathBuf> {
    let local = candidate.executable.parent().unwrap_or(Path::new("."));
    match app {
        App::I1Profiler | App::I1Diagnostics | App::Pantone => {
            discovery.shared_libraries(SharedSdk::XRite)
        }
        App::EfiColorVerifier => {
            let shared = discovery.shared_libraries(SharedSdk::EfiLegacy);
            if shared.is_empty() {
                matching_libraries(local, architecture, &SDK_NAMES)
            } else {
                shared
            }
        }
        App::Fiery if architecture == Architecture::X86 => discovery.shared_libraries(SharedSdk::EfiLegacy),
        App::ProfileMaker => matching_libraries(local, Architecture::X86, &["EyeOne.dll"]),
        App::Fiery => {
            let local_sdk = matching_libraries(local, architecture, &SDK_NAMES);
            if local_sdk.is_empty() {
                discovery.shared_libraries(if architecture == Architecture::X86 { SharedSdk::EfiLegacy } else { SharedSdk::Efi })
            } else {
                local_sdk
            }
        }
        App::Flexi => local_sdk(&candidate.executable, architecture),
        App::Onyx => {
            let Some(root) = onyx_root(&candidate.executable) else {
                return Vec::new();
            };
            let mut preferred = matching_libraries(&root.join("CDevs"), Architecture::X64, &SDK_NAMES);
            preferred.extend(matching_libraries(&root.join("CDevs"), Architecture::X86, &SDK_NAMES));
            if !preferred.is_empty() {
                return preferred;
            }
            let mut candidates = Vec::new();
            collect_sdk(&mut candidates, root, Architecture::X64, 3);
            if candidates.is_empty() {
                collect_sdk(&mut candidates, root, Architecture::X86, 3);
            }
            candidates
        }
        _ => {
            let dirs = catalog::current().rule(&candidate.executable)
                .map(|rule| rule.sdk_dirs.clone()).unwrap_or_default();
            dirs.iter().flat_map(|dir| matching_libraries(&local.join(dir), architecture, &SDK_NAMES)).collect()
        }
    }
}

fn collect_sdk(found: &mut Vec<PathBuf>, directory: &Path, arch: Architecture, depth: u8) {
    found.extend(matching_libraries(directory, arch, &SDK_NAMES));
    if depth > 0 {
        if let Ok(entries) = directory.read_dir() {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    collect_sdk(found, &entry.path(), arch, depth - 1);
                }
            }
        }
    }
}
fn manager_data() -> io::Result<PathBuf> {
    let directory = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("LOCALAPPDATA directory is missing"))?;
    Ok(directory.join("OpenUSBIO-Manager"))
}

fn manual_list_path() -> io::Result<PathBuf> {
    Ok(manager_data()?.join("applications.tsv"))
}

fn read_manual_list() -> io::Result<String> {
    match fs::read_to_string(manual_list_path()?) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result.map(|s| s.replace('/', "\\")),
    }
}

struct ScanResults {
    invalid_hidden: bool,
    installations: Vec<Installation>,
    missing: Vec<PathBuf>,
    unavailable_manual_entries: Vec<String>,
}

impl ScanResults {
    fn applications(&self) -> impl Iterator<Item = &Installation> {
        self.installations.iter().filter(|app| app.shared.is_none())
    }

    fn shared_for_installation(&self, installation: &Installation) -> Option<SharedSdk> {
        installation.shared.or_else(|| {
            installation.libraries.iter().find_map(|path| self.shared_for_library(path))
        })
    }

    fn shared_for_library(&self, library: &Path) -> Option<SharedSdk> {
        self.installations.iter().find_map(|installation| {
            installation.shared.filter(|_| {
                installation.libraries.iter().any(|path| path.as_os_str().eq_ignore_ascii_case(library.as_os_str()))
            })
        })
    }
}

// A suite may be opened through different modules. Match the installation,
// not just the first executable found by the scanner.
fn installation_key(exe: &Path) -> String {
    let path = windows_path(exe);
    let id = match App::from_executable(&path) {
        Some(App::ProfileMaker) => path.parent().map(|p| p.join("ProfileMaker.exe")),
        Some(App::Onyx) => onyx_root(&path).map(|p| p.join("ripqueue.exe")),
        _ => None,
    }.unwrap_or(path);
    id.to_string_lossy().to_lowercase()
}

fn hidden_entries(file: &Path) -> io::Result<std::collections::BTreeSet<String>> {
    match fs::read(file) {
        Ok(data) => serde_json::from_slice(&data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("hidden.json: {e}"))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(e),
    }
}

const INVALID_HIDDEN: &str = "Invalid JSON in hidden.json. The file is ignored until corrected. Run Rescan after fixing it.";

fn scan_hidden(file: &Path) -> io::Result<(std::collections::BTreeSet<String>, bool)> {
    match hidden_entries(file) {
        Ok(entries) => Ok((entries, false)),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Ok((Default::default(), true)),
        Err(error) => Err(error),
    }
}

fn set_hidden(folder: &Path, exe: &Path, hide: bool) -> io::Result<()> {
    let file = folder.join("hidden.json");
    let mut hidden = hidden_entries(&file)?;
    let key = installation_key(exe);
    let changed = if hide { hidden.insert(key.clone()) } else { hidden.remove(&key) };
    if changed {
        proxy::write_staged(&file, &serde_json::to_vec_pretty(&hidden).map_err(io::Error::other)?)?;
    }
    if hide {
        // Forget stale manual DLL assignments so a corrected pair can be added.
        let manual = folder.join("applications.tsv");
        let text = match fs::read_to_string(&manual) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let filtered: String = text.split_inclusive('\n').filter(|row| {
            row.split_once('\t').is_none_or(|(path, _)| installation_key(Path::new(path)) != key)
        }).collect();
        if filtered != text {
            if let Err(e) = proxy::write_staged(&manual, filtered.as_bytes()) {
                if changed {
                    hidden.remove(&key);
                    proxy::write_staged(&file, &serde_json::to_vec_pretty(&hidden).map_err(io::Error::other)?)?;
                }
                return Err(e);
            }
        }
    }
    Ok(())
}

fn scan() -> io::Result<ScanResults> {
    let (hidden, invalid_hidden) = scan_hidden(&manager_data()?.join("hidden.json"))?;
    let cache_path = manager_data()?.join("discovered.tsv");
    let mut previous = Discovery::default();
    if let Ok(cache) = fs::read_to_string(&cache_path) {
        for (path, version) in cache.lines().filter_map(|line| line.split_once('\t')) {
            let normalized = windows_path(Path::new(path));
            let path = normalized.as_path();
            if path.is_absolute() && pe_architecture(path, false).is_ok() {
                add_candidate(&mut previous, path, "");
                if let Ok(key) = fs::canonicalize(path) {
                    if let Some(candidate) = previous.candidates.get_mut(&key) {
                        // Keep the cached version only if current metadata still identifies it.
                        if proxy::file_version(path).as_deref() == Some(version) {
                            candidate.version = version.to_owned();
                        }
                    }
                }
            }
        }
    }
    let mut discovery = discover(previous)?;
    let mut unavailable_manual_entries = Vec::new();
    let mut manual_libraries = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for (executable, library) in read_manual_list()?
        .lines()
        .filter_map(|line| line.split_once('\t'))
    {
        let executable = Path::new(executable);
        if hidden.contains(&installation_key(executable)) { continue; }
        let library = Path::new(library);
        let validation = if library.as_os_str().is_empty() || proxy::repairable(library) {
            pe_architecture(executable, false)
        } else {
            validate_manual(executable, library)
        };
        match (fs::canonicalize(executable), validation) {
            (Ok(key), Ok(_)) => {
                discovery
                    .candidates
                    .entry(key.clone())
                    .or_insert_with(|| Candidate {
                        executable: executable.to_owned(),
                        version: String::new(),
                    });
                let paths = manual_libraries.entry(key).or_default();
                if !library.as_os_str().is_empty() {
                    paths.push(library.to_owned());
                }
            }
            _ => unavailable_manual_entries.push(format!(
                "Cannot read the manually added pair: {executable} + {}",
                library.display(),
                executable = executable.display()
            )),
        }
    }
    let mut installations = Vec::new();
    let mut missing = Vec::new();
    for (key, candidate) in &discovery.candidates {
        if hidden.contains(&installation_key(&candidate.executable)) { continue; }
        let app = App::from_executable(&candidate.executable);
        let Ok(architecture) = pe_architecture(&candidate.executable, false) else {
            continue;
        };
        let mut libraries = app.map_or_else(Vec::new, |app| {
            automatic_libraries(app, candidate, architecture, &discovery)
        });
        if let Some(mut paths) = manual_libraries.remove(key) {
            if app.is_none() && paths.is_empty() {
                libraries = local_sdk(&candidate.executable, architecture);
            }
            if libraries.is_empty() || !app.is_some_and(App::uses_shared_xrite_sdk) {
                paths.extend(libraries);
                libraries = paths;
            }
        }
        let mut unique = std::collections::BTreeSet::new();
        libraries.retain_mut(|path| {
            *path = windows_path(path);
            let key = fs::canonicalize(path.as_path()).unwrap_or_else(|_| path.clone());
            unique.insert(key)
        });
        if libraries.is_empty() && app.is_some() {
            missing.push(candidate.executable.clone());
        }
        installations.push(Installation {
            name: application_name(app, &candidate.executable).to_owned(),
            candidate: Candidate {
                executable: candidate.executable.clone(),
                version: candidate.version.clone(),
            },
            architecture,
            proxies: libraries
                .iter()
                .filter_map(|path| proxy::installed(path))
                .collect(),
            launches: if app == Some(App::Onyx) {
                onyx_root(&candidate.executable).map_or_else(Vec::new, onyx_launches)
            } else if app == Some(App::ProfileMaker) {
                candidate.executable.parent().map_or_else(Vec::new, profilemaker_launches)
            } else {
                vec![discovery
                    .shortcuts
                    .get(key)
                    .unwrap_or(&candidate.executable)
                    .clone()]
            },
            libraries,
            shared: None,
        });
    }
    for shared in [SharedSdk::Efi, SharedSdk::EfiLegacy, SharedSdk::XRite] {
        let libraries = discovery.shared_libraries(shared);
        if let Some(library) = libraries.first() {
            installations.push(Installation {
                name: shared.name().to_owned(),
                candidate: Candidate { executable: library.clone(), version: String::new() },
                architecture: proxy::sdk_architecture(library).expect("known shared SDK"),
                proxies: libraries.iter().filter_map(|path| proxy::installed(path)).collect(),
                libraries,
                launches: Vec::new(),
                shared: Some(shared),
            });
        }
    }
    let cache = installations
        .iter()
        .filter(|app| App::from_executable(&app.candidate.executable).is_some())
        .map(|app| {
            format!(
                "{}\t{}\n",
                app.candidate.executable.display(),
                app.candidate.version
            )
        })
        .collect::<String>();
    let _ = proxy::write_staged(&cache_path, cache.as_bytes());
    Ok(ScanResults {
        invalid_hidden,
        installations,
        missing,
        unavailable_manual_entries,
    })
}

fn print_discovery(results: ScanResults) {
    if results.invalid_hidden { eprintln!("{}", i18n::t(INVALID_HIDDEN)); }
    if results.installations.is_empty() {
        println!("Nie znaleziono aplikacji z dopasowaną biblioteką.");
    }
    for installation in &results.installations {
        println!("{}", results.title(installation));
        if installation.shared.is_none() {
            println!("  EXE  {}", installation.candidate.executable.display());
        }
        for library in &installation.libraries {
            println!("  DLL  {}", library.display());
        }
    }
    for executable in results.missing {
        println!("Brak dopasowanej biblioteki: {}", executable.display());
    }
    for message in results.unavailable_manual_entries {
        eprintln!("{message}");
    }
}

impl ScanResults {
    fn display_name(&self, installation: &Installation) -> String {
        let duplicate = self
            .installations
            .iter()
            .any(|other| !std::ptr::eq(other, installation) && other.name == installation.name);
        if duplicate && !installation.candidate.version.is_empty() {
            format!("{} {}", installation.name, installation.candidate.version)
        } else {
            i18n::t(&installation.name).to_owned()
        }
    }

    fn title(&self, installation: &Installation) -> String {
        let title = format!(
            "{} [{}]",
            self.display_name(installation),
            installation.architecture
        );
        if installation.proxies.is_empty() {
            title
        } else {
            format!("● {title}")
        }
    }
}

fn application_name(app: Option<App>, executable: &Path) -> String {
    if app == Some(App::Onyx) {
        let edition = onyx_root(executable)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if edition.contains("thrive") {
            return "ONYX Thrive".to_owned();
        }
        if edition.contains("postershop") {
            return "ONYX PosterShop".to_owned();
        }
        if edition.contains("ripcenter") {
            return "ONYX RIPCenter".to_owned();
        }
    }
    catalog::current().rule(executable).map(|rule| rule.name.clone()).unwrap_or_else(|| {
        executable
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Application").to_owned()
    })
}

fn validate_manual(executable: &Path, library: &Path) -> io::Result<Architecture> {
    let expected_library_architecture = proxy::sdk_architecture(library).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} {}", i18n::t("Choose one of these SDK libraries:"), SDK_NAMES.join(", ")),
        )
    })?;
    let architecture = pe_architecture(executable, false)?;
    let sdk_architecture = pe_architecture(library, true)?;
    let app = App::from_executable(executable);
    let expected_sdk_architecture = match app {
        Some(app) if app.uses_shared_xrite_sdk() => Architecture::X86,
        _ => architecture,
    };
    if sdk_architecture != expected_sdk_architecture || sdk_architecture != expected_library_architecture {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            i18n::t("The DLL architecture must match its SDK filename and the application."),
        ));
    }
    Ok(architecture)
}

fn add_manually(executable: &Path, library: &Path) -> io::Result<()> {
    save_manual(executable, Some(library))
}

fn save_manual(executable: &Path, library: Option<&Path>) -> io::Result<()> {
    let executable = windows_path(&std::path::absolute(executable)?);
    let library = library.map(std::path::absolute).transpose()?.map(|p| windows_path(&p));
    if let Some(library) = &library {
        validate_manual(&executable, library)?;
        proxy::sdk_warning(library)?;
    } else {
        pe_architecture(&executable, false)?;
    }
    let to_utf8 = |path: PathBuf| {
        path.into_os_string()
            .into_string()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Paths must be valid Unicode"))
    };
    let row = format!(
        "{}\t{}",
        to_utf8(executable.clone())?,
        library.map(to_utf8).transpose()?.unwrap_or_default()
    );
    if !read_manual_list()?.lines().any(|line| line == row) {
        let path = manual_list_path()?;
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        file.write_all(format!("{row}\n").as_bytes())?;
    }
    let folder = manager_data()?;
    if scan_hidden(&folder.join("hidden.json"))?.1 { return Ok(()); }
    set_hidden(&folder, &executable, false)
}

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => gui::run()?,
        [arg] if arg == "--gui" => gui::run()?,
        [arg] if arg == "--help" || arg == "-h" => {
            println!("openusbio-manager [--gui | --scan | --add <EXE> <DLL> | --install-proxy <DLL> [PROXY] | --uninstall-proxy <DLL> | --verify-package <zadig|libusbk> <PLIK>]");
        }
        [arg] if arg == "--scan" => print_discovery(scan()?),
        [arg] if arg == "--usb-status" => {
            let devices = instrument::connected()?;
            if devices.is_empty() {
                println!("Connect instrument to verify");
            }
            for device in devices {
                println!(
                    "{} · {} · {}",
                    device.name, device.service, device.driver_version
                );
            }
        }
        [arg, executable, library] if arg == "--add" => {
            add_manually(Path::new(executable), Path::new(library))?;
            println!("Zapisano ręcznie wskazaną aplikację.");
        }
        [arg, target, payload] if arg == "--install-proxy" => {
            if proxy::install(Path::new(target), Path::new(payload))? {
                println!("Proxy OpenUSBIO zapisane.");
            } else {
                println!("Wybrany plik proxy jest już zainstalowany.");
            }
        }
        [arg, target] if arg == "--install-proxy" => {
            let target = Path::new(target);
            let (payload, _) = release::payload(target, false)?;
            proxy::install(target, &payload)?;
            println!("Proxy OpenUSBIO gotowe.");
        }

        [arg, target] if arg == "--uninstall-proxy" => {
            proxy::uninstall(Path::new(target))?;
            println!("Usunięto OpenUSBIO.");
        }
        [arg, package, source] if arg == "--verify-package" => {
            let package = match package.to_str() {
                Some("zadig") => driver::Package::Zadig,
                Some("libusbk") => driver::Package::LibusbK,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Wybierz zadig albo libusbk",
                    ))
                }
            };
            let prepared = driver::prepare(package, Some(Path::new(source)))?;
            println!(
                "{}: SHA-256 zgodna, pakiet gotowy.",
                prepared.package.name()
            );
        }
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "Użyj --help")),
    }
    Ok(())
}

pub fn run_cli() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn invalid_hidden_is_ignored_until_fixed_and_never_overwritten() -> io::Result<()> {
        let root = env::temp_dir().join(format!("openusbio-bad-hidden-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let path = root.join("hidden.json");
        for bad in ["[", "{}", "[42]"] {
            fs::write(&path, bad)?;
            let (entries, invalid) = scan_hidden(&path)?;
            assert!(invalid && entries.is_empty());
            assert!(set_hidden(&root, Path::new("CTA.exe"), true).is_err());
            assert_eq!(fs::read_to_string(&path)?, bad);
        }
        fs::write(&path, r#"["example"]"#)?;
        let (entries, invalid) = scan_hidden(&path)?;
        assert!(!invalid && entries.contains("example"));
        fs::remove_dir_all(root)
    }

    #[test]
    fn hidden_installations_are_local_reversible_and_separate() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-hidden-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let manual = root.join("applications.tsv");
        let file = root.join("hidden.json");
        let exe = std::path::Path::new(r"C:\Apps\CTA.exe");
        let keep = "C:\\Apps32\\CTA.exe\tC:\\Apps32\\EyeOne.dll\n";
        std::fs::write(&manual, format!("c:/apps/CTA.exe\twrong.dll\n{keep}"))?;
        super::set_hidden(&root, exe, true)?;
        let hidden = super::hidden_entries(&file)?;
        assert!(hidden.contains(&super::installation_key(exe)));
        assert!(!hidden.contains(&super::installation_key(std::path::Path::new(r"C:\Apps32\CTA.exe"))));
        assert_eq!(std::fs::read_to_string(&manual)?, keep);
        super::set_hidden(&root, exe, false)?;
        assert!(super::hidden_entries(&file)?.is_empty());
        std::fs::remove_file(manual)?;
        std::fs::remove_file(file)?;
        std::fs::remove_dir(root)
    }

    #[test]
    fn native_paths_for_shell_and_cache() {
        for (input, expected) in [
            (r"C:\Program Files\BabelColor/CT&A_V6/CTA.exe", r"C:\Program Files\BabelColor\CT&A_V6\CTA.exe"),
            (r"C:\Thrive19\Server/postershop.exe", r"C:\Thrive19\Server\postershop.exe"),
            (r"\\host\share/Łódź/app.exe", r"\\host\share\Łódź\app.exe"),
        ] {
            let path = super::windows_path(std::path::Path::new(input));
            assert_eq!(path.as_os_str(), std::ffi::OsStr::new(expected));
            assert_eq!(super::windows_path(&path).as_os_str(), path.as_os_str());
        }
    }

    use super::*;

    #[test]
    fn xrite_applications_use_one_shared_sdk() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-xrite-{}", std::process::id()));
        let directory = root.join(SharedSdk::XRite.relative_directory());
        fs::create_dir_all(&directory)?;
        let backup = directory.join("OpenUSBIO_original32.dll");
        fs::write(&backup, [])?;
        let discovery = Discovery {
            program_files: vec![root.clone()],
            ..Discovery::default()
        };
        let expected = [directory.join("i1Pro.dll")];
        assert_eq!(discovery.shared_libraries(SharedSdk::XRite), expected);
        for name in ["i1Profiler.exe", "i1Diagnostics.exe", "PantoneColorManager.exe"] {
            let candidate = Candidate { executable: root.join(name), version: String::new() };
            let app = App::from_executable(&candidate.executable).expect("known X-Rite application");
            assert!(app.uses_shared_xrite_sdk());
            assert_eq!(automatic_libraries(app, &candidate, Architecture::X86, &discovery), expected);
        }
        fs::remove_file(backup)?;
        Ok(())
    }

    #[test]
    fn profilemaker_tools_share_the_local_legacy_sdk() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-profilemaker-{}", std::process::id())).join("ProfileMaker Professional 5.0.10");
        fs::create_dir_all(&root)?;
        let backup = root.join("OpenUSBIO_legacy_original32.dll");
        fs::write(&backup, [])?;
        for name in ["ProfileMaker.exe", "ProfileEditor.exe", "MeasureTool.exe", "ColorPicker.exe", "CalibrationLoader.exe"] {
            let candidate = Candidate { executable: root.join(name), version: "5.0.10".to_owned() };
            let app = App::from_executable(&candidate.executable).expect("known ProfileMaker tool");
            assert!(app == App::ProfileMaker);
            assert!(app.requires_xrite_guid());
            assert!(!app.uses_shared_xrite_sdk());
            assert_eq!(automatic_libraries(app, &candidate, Architecture::X86, &Discovery::default()), [root.join("EyeOne.dll")]);
        }
        fs::remove_file(backup)?;
        Ok(())
    }

    #[test]
    fn folder_add_detects_both_cta_libraries_and_rejects_ambiguous_folders() -> io::Result<()> {
        let root = env::temp_dir().join(format!("openusbio-folder-{}", std::process::id())).join("CT&A_V6");
        fs::create_dir_all(&root)?;
        let exe = root.join("CTA.exe");
        fs::copy(env::current_exe()?, &exe)?;
        let arch = pe_architecture(&exe, false)?;
        let bits = if arch == Architecture::X64 { "64" } else { "32" };
        for family in ["", "legacy_"] {
            fs::write(root.join(format!("OpenUSBIO_{family}original{bits}.dll")), [])?;
        }
        let executable = known_installation(&root).expect("one known application");
        assert_eq!(executable, exe);
        let candidate = Candidate { executable, version: String::new() };
        assert_eq!(automatic_libraries(App::Cta, &candidate, arch, &Discovery::default()).len(), 2);
        fs::copy(&exe, root.join("PTool.exe"))?;
        assert!(known_installation(&root).is_none());
        for name in ["CTA.exe", "PTool.exe"] {
            let path = root.join(name);
            assert_eq!(known_installation(&path), Some(path.clone()));
            assert!(!needs_library_picker(&path)?);
        }
        let other = root.join("Other.exe");
        fs::copy(&exe, &other)?;
        assert!(!needs_library_picker(&other)?);
        assert_eq!(local_sdk(&other, arch).len(), 2);
        for family in ["", "legacy_"] {
            fs::remove_file(root.join(format!("OpenUSBIO_{family}original{bits}.dll")))?;
        }
        assert!(needs_library_picker(&other)?);
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn default_paths_skip_only_single_installations_with_sdk() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-defaults-{}", std::process::id()));
        let default = root.join("CHROMiX/ColorThink 4");
        let babel = root.join("BabelColor/CT&A_V6");
        let single = root.join("X-Rite/ProfileMaker Professional 5.0.10");
        for (dir, exe) in [(&default, "ColorThink 4.exe"), (&babel, "CTA.exe"), (&single, "ProfileMaker.exe")] {
            fs::create_dir_all(dir)?;
            fs::copy(env::current_exe()?, dir.join(exe))?;
        }
        fs::write(default.join("OpenUSBIO_original64.dll"), [])?;
        fs::write(babel.join("OpenUSBIO_original64.dll"), [])?;
        let mut discovery = Discovery { program_files: vec![root.clone()], ..Discovery::default() };
        discover_defaults(&mut discovery, None);
        assert_eq!(discovery.candidates.len(), 2);
        // ColorThink supports side-by-side releases, so no suppression.
        assert!(!discovery.resolved.contains("ColorThink4"));
        assert!(!discovery.resolved.contains("Cta"));
        assert!(!discovery.resolved.contains("ProfileMaker")); // no SDK
        fs::write(single.join("OpenUSBIO_legacy_original32.dll"), [])?;
        discover_defaults(&mut discovery, None);
        assert!(discovery.resolved.contains("ProfileMaker"));
        assert_eq!(discovery.candidates.len(), 3);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn fiery_uses_known_sdk_paths_without_an_application_version_allowlist() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-fiery-{}", std::process::id()));
        let local = root.join("Fiery/Fiery Color Profiler Suite");
        let shared = root.join(SharedSdk::Efi.relative_directory());
        fs::create_dir_all(&local)?;
        fs::create_dir_all(&shared)?;
        let executable = local.join("Fiery Color Profiler Suite.exe");
        let legacy = root.join(SharedSdk::EfiLegacy.relative_directory());
        fs::create_dir_all(&legacy)?;
        fs::write(legacy.join("OpenUSBIO_original32.dll"), [])?;
        let local_backup = local.join("OpenUSBIO_original64.dll");
        let shared_backup = shared.join("OpenUSBIO_original64.dll");
        fs::write(&shared_backup, [])?;
        let discovery = Discovery {
            program_files: vec![root.clone()],
            ..Discovery::default()
        };
        assert_eq!(
            discovery.shared_libraries(SharedSdk::Efi),
            [shared.join("i1Pro64.dll")]
        );
        for name in ["EFIColorVerifier.exe", "EFI Color Profiler Suite 3.exe"] {
            let candidate = Candidate { executable: local.join(name), version: "3".to_owned() };
            let app = App::from_executable(&candidate.executable).unwrap();
            assert_eq!(automatic_libraries(app, &candidate, Architecture::X86, &discovery),
                       [legacy.join("i1Pro.dll")]);
        }
        for version in ["5.4.3.12", "5.6", "5.8.1.14", "5.9.1.41", ""] {
            let candidate = Candidate { executable: executable.clone(), version: version.to_owned() };
            assert_eq!(
                automatic_libraries(App::Fiery, &candidate, Architecture::X64, &discovery),
                [shared.join("i1Pro64.dll")]
            );
        }
        fs::write(&local_backup, [])?;
        let local_x86 = local.join("OpenUSBIO_original32.dll");
        fs::write(&local_x86, [])?;
        let legacy_candidate = Candidate { executable: executable.clone(), version: "3.0".to_owned() };
        assert_eq!(automatic_libraries(App::Fiery, &legacy_candidate, Architecture::X86, &discovery), [legacy.join("i1Pro.dll")]);
        fs::remove_file(local_x86)?;
        let candidate = Candidate { executable, version: "3.0".to_owned() };
        assert_eq!(
            automatic_libraries(App::Fiery, &candidate, Architecture::X64, &discovery),
            [local.join("i1Pro64.dll")]
        );
        fs::remove_file(local_backup)?;
        fs::remove_file(shared_backup)?;
        Ok(())
    }

    #[test]
    fn groups_onyx_executables_and_prefers_cdevs() -> io::Result<()> {
        let parent =
            std::env::temp_dir().join(format!("openusbio-discovery-{}", std::process::id()));
        let root = parent.join("Thrive19");
        let current = std::env::current_exe()?;
        for name in [
            "Server/postershop.exe",
            "MediaManager/bin/MediaManager.exe",
            "Preflight/preflightLauncher.exe",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::copy(&current, path)?;
        }
        let path = root.join("CDevs/i1Pro64.dll");
        fs::create_dir_all(path.parent().unwrap())?;
        File::create(path.with_file_name("OpenUSBIO_original64.dll"))?;
        let mut discovery = Discovery::default();
        inspect_children(&mut discovery, &parent, &["thrive".to_owned(), "onyx".to_owned()]);
        assert_eq!(discovery.candidates.len(), 1);
        let candidate = discovery.candidates.values().next().unwrap();
        assert_eq!(candidate.executable, root.join("Server/postershop.exe"));
        assert_eq!(onyx_launches(&root).len(), 3);
        assert_eq!(
            automatic_libraries(App::Onyx, candidate, Architecture::X64, &discovery),
            vec![path]
        );
        Ok(())
    }
}
