use crate::{pe_architecture, Architecture};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use winapi::shared::bcrypt::{
    BCryptCloseAlgorithmProvider, BCryptHash, BCryptOpenAlgorithmProvider,
};
use winapi::um::winver::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

pub struct InstalledProxy {
    pub path: PathBuf,
    pub version: String,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn version_fields(path: &Path) -> Option<(String, String)> {
    let path = wide(path.as_os_str());
    // The Windows API fills this owned buffer and returns pointers into it.
    unsafe {
        let length = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if length == 0 {
            return None;
        }
        let mut buffer = vec![0u32; (length as usize).div_ceil(4)];
        let data = buffer.as_mut_ptr().cast();
        if GetFileVersionInfoW(path.as_ptr(), 0, length, data) == 0 {
            return None;
        }
        let query = |key: &str| {
            let key = wide(std::ffi::OsStr::new(key));
            let mut value = std::ptr::null_mut();
            let mut size = 0;
            (VerQueryValueW(data, key.as_ptr(), &mut value, &mut size) != 0 && !value.is_null())
                .then_some((value, size as usize))
        };
        let (table, size) = query("\\VarFileInfo\\Translation")?;
        for pair in std::slice::from_raw_parts(table.cast::<u16>(), size / 2)
            .as_chunks::<2>()
            .0
        {
            let field = |key| {
                let (value, size) = query(&format!(
                    "\\StringFileInfo\\{:04x}{:04x}\\{key}",
                    pair[0], pair[1]
                ))?;
                let value = std::slice::from_raw_parts(value.cast::<u16>(), size);
                Some(
                    String::from_utf16_lossy(value)
                        .trim_end_matches('\0')
                        .trim()
                        .to_owned(),
                )
            };
            if let (Some(product), Some(version)) = (field("ProductName"), field("FileVersion")) {
                return Some((product, version));
            }
        }
        None
    }
}

pub fn file_version(path: &Path) -> Option<String> {
    version_fields(path).map(|(_, version)| version)
}

pub fn installed(path: &Path) -> Option<InstalledProxy> {
    let (product, version) = version_fields(path)?;
    product
        .eq_ignore_ascii_case("OpenUSBIO")
        .then(|| InstalledProxy {
            path: path.to_owned(),
            version,
        })
}

pub fn hash(bytes: &[u8]) -> io::Result<String> {
    let length = u32::try_from(bytes.len())
        .map_err(|_| invalid("Plik przekracza limit rozmiaru SHA-256."))?;
    let algorithm = wide(std::ffi::OsStr::new("SHA256"));
    let mut handle = std::ptr::null_mut();
    let mut digest = [0u8; 32];
    // CNG reads the input buffer and writes only the 32-byte digest.
    unsafe {
        let opened =
            BCryptOpenAlgorithmProvider(&mut handle, algorithm.as_ptr(), std::ptr::null(), 0);
        if opened < 0 {
            return Err(io::Error::other(format!(
                "BCryptOpenAlgorithmProvider: {opened:#x}"
            )));
        }
        let status = BCryptHash(
            handle,
            std::ptr::null_mut(),
            0,
            bytes.as_ptr().cast_mut(),
            length,
            digest.as_mut_ptr(),
            digest.len() as u32,
        );
        BCryptCloseAlgorithmProvider(handle, 0);
        if status < 0 {
            return Err(io::Error::other(format!("BCryptHash: {status:#x}")));
        }
    }
    Ok(digest.iter().map(|byte| format!("{byte:02X}")).collect())
}

fn requires_confirmation(bytes: &[u8], arch: Architecture, legacy: bool) -> bool {
    bytes.len() < 1024 * 1024 || !known_original(bytes, arch, legacy)
}

const UNKNOWN_SDK_WARNING: &str = "Unrecognized SDK version. OpenUSBIO is expected to work with this SDK, but it has not yet been officially tested. Please let us know how it works by submitting a compatibility report.";
const INVALID_SDK_EXPORTS: &str = "The DLL does not contain recognizable measurement and device detection exports for this SDK family. Installation has been blocked.";
const BACKUP_CONFLICT: &str = "The application replaced the SDK. The previous backup will be archived as a separate .bak file. Uninstall will restore the current SDK. This version may be untested. Continue only if you trust this DLL.";

fn archive_backup(backup: &Path, previous: &[u8]) -> io::Result<()> {
    let archive = backup.with_extension(format!("dll.{}.bak", hash(previous)?));
    write_new_or_same(&archive, previous)?;
    if fs::read(&archive)? != previous || fs::read(backup)? != previous {
        return Err(invalid("SDK backup changed during archival."));
    }
    Ok(())
}

fn save_original(tx: &mut Changes, backup: &Path, current: &[u8], confirmed: bool) -> io::Result<()> {
    match read_optional(backup)? {
        Some(old) if old != current => {
            if !confirmed { return Err(invalid(crate::i18n::t(BACKUP_CONFLICT))); }
            archive_backup(backup, &old)?;
            tx.write(backup, current)
        }
        _ => tx.create(backup, current),
    }
}

// The two SDK families share measurement function names, but differ in
// instrument discovery. Accept a small set of distinctive exports, not an
// exact list, hash or ordinal layout for an unknown SDK. x86 names may be
// decorated with a leading underscore and a stdcall stack-size suffix.
fn recognizable_sdk(exports: &BTreeMap<&str, usize>, legacy: bool) -> bool {
    let has = |expected: &str| exports.keys().any(|name| {
        let name = name.strip_prefix('_').unwrap_or(name);
        let name = name.split_once('@').filter(|(_, suffix)| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        }).map_or(name, |(name, _)| name);
        name == expected
    });
    let measurement = ["I1_Calibrate", "I1_TriggerMeasurement", "I1_GetSpectrum", "I1_GetTriStimulus"]
        .into_iter().filter(|name| has(name)).count();
    let discovery = if legacy {
        ["I1_IsConnected", "I1_GetDeviceInfo", "I1_KeyPressed"]
    } else {
        ["I1_GetDevices", "I1_OpenDevice", "I1_GetConnectionStatus"]
    };
    let detection = discovery.into_iter().filter(|name| has(name)).count();
    // Older SDKs can have a smaller measurement API. Still require three
    // independent signals, including at least one family-specific export.
    measurement > 0 && detection > 0 && measurement + detection >= 3
}

fn check_sdk_exports(exports: Option<&BTreeMap<&str, usize>>, legacy: bool) -> io::Result<()> {
    if !exports.is_some_and(|exports| recognizable_sdk(exports, legacy)) {
        return Err(invalid(crate::i18n::t(INVALID_SDK_EXPORTS)));
    }
    Ok(())
}

pub fn sdk_warning(target: &Path) -> io::Result<Option<&'static str>> {
    let arch = sdk_architecture(target).ok_or_else(|| invalid("Unsupported library."))?;
    let backup = original_path(target, arch);
    let original = if installed(target).is_some() || !target.exists() { &backup } else { target };
    let bytes = fs::read(original)?;
    if pe_architecture(original, true)? != arch || installed(original).is_some() {
        return Err(invalid(crate::i18n::t("Original SDK does not match the proxy architecture.")));
    }
    check_sdk_exports(Pe(&bytes).exports().as_ref(), is_legacy(target))?;
    if original == target && read_optional(&backup)?.is_some_and(|old| old != bytes) {
        return Ok(Some(BACKUP_CONFLICT));
    }
    Ok(if bytes.len() < 1024 * 1024 {
        Some("This DLL is smaller than 1 MiB. It is probably not the expected SDK and the application may fail to start.")
    } else if requires_confirmation(&bytes, arch, is_legacy(target)) {
        Some(UNKNOWN_SDK_WARNING)
    } else {
        None
    })
}

fn known_original(bytes: &[u8], architecture: Architecture, legacy: bool) -> bool {
    let expected = match (architecture, legacy) {
        (Architecture::X86, false) => "3C9F24632A09D1B0FB0F6550C2CECDEA93E4CFACEA3C745DA7EB868923A89F70",
        (Architecture::X64, false) => "E7A27F51CA3F6BAF8ED925D37C390AA426F6D9D5AE494415247F7C85ED89A48F",
        (Architecture::X86, true) => "95A7E63FD4663EAA361D6A78242AD000F8BB44D1C1B62E46453C84A0D69469B4",
        (Architecture::X64, true) => "CE535569400464D9D64222FF1AC49CACDD6BB06703DCA1F1E749F6DAED520A9F",
    };
    hash(bytes).is_ok_and(|hash| hash == expected)
}

struct Pe<'a>(&'a [u8]);

impl<'a> Pe<'a> {
    fn word(&self, offset: usize) -> Option<u16> {
        Some(u16::from_le_bytes(
            self.0.get(offset..offset + 2)?.try_into().ok()?,
        ))
    }

    fn dword(&self, offset: usize) -> Option<usize> {
        Some(u32::from_le_bytes(self.0.get(offset..offset + 4)?.try_into().ok()?) as usize)
    }

    fn exports(&self) -> Option<BTreeMap<&'a str, usize>> {
        let pe = self.dword(60)?;
        let optional = pe + 24;
        let sections = optional + self.word(pe + 20)? as usize;
        let map_rva = |rva: usize| {
            for index in 0..self.word(pe + 6)? as usize {
                let start = sections + index * 40;
                let base = self.dword(start + 12)?;
                let length = self.dword(start + 16)?;
                if rva >= base && rva - base < length {
                    return Some(self.dword(start + 20)? + rva - base);
                }
            }
            None
        };
        let directory_entry = match self.word(optional)? {
            0x10b => optional + 96,
            0x20b => optional + 112,
            _ => return None,
        };
        let directory = map_rva(self.dword(directory_entry)?)?;
        let base = self.dword(directory + 16)?;
        let functions = self.dword(directory + 20)?;
        let count = self.dword(directory + 24)?;
        if count == 0 || count > 4096 {
            return None;
        }
        let addresses = map_rva(self.dword(directory + 28)?)?;
        let names = map_rva(self.dword(directory + 32)?)?;
        let ordinals = map_rva(self.dword(directory + 36)?)?;
        let mut exports = BTreeMap::new();
        for index in 0..count {
            let name = self.0.get(map_rva(self.dword(names + 4 * index)?)?..)?;
            let end = name.iter().position(|byte| *byte == 0)?;
            let ordinal = self.word(ordinals + 2 * index)? as usize;
            if ordinal >= functions || self.dword(addresses + 4 * ordinal)? == 0 {
                return None;
            }
            exports.insert(std::str::from_utf8(&name[..end]).ok()?, base + ordinal);
        }
        Some(exports)
    }
}

pub fn selected_target(libraries: &[PathBuf]) -> Option<PathBuf> {
    libraries
        .iter()
        .find(|path| sdk_architecture(path).is_some())
        .cloned()
}

pub fn sdk_architecture(path: &Path) -> Option<Architecture> {
    match path.file_name()?.to_str()?.to_ascii_lowercase().as_str() {
        "i1pro.dll" | "eyeone.dll" => Some(Architecture::X86),
        "i1pro64.dll" | "eyeone64.dll" => Some(Architecture::X64),
        _ => None,
    }
}

pub fn is_legacy(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("EyeOne.dll") || name.eq_ignore_ascii_case("EyeOne64.dll"))
}

pub(crate) fn original_path(target: &Path, arch: Architecture) -> PathBuf {
    if is_legacy(target) {
        return target.with_file_name(match arch {
            Architecture::X86 => "OpenUSBIO_legacy_original32.dll",
            Architecture::X64 => "OpenUSBIO_legacy_original64.dll",
        });
    }
    target.with_file_name(match arch {
        Architecture::X86 => "OpenUSBIO_original32.dll",
        Architecture::X64 => "OpenUSBIO_original64.dll",
    })
}

pub fn saved_proxy(target: &Path) -> PathBuf {
    target.with_extension("dll.openusbio-known")
}

pub fn repairable(target: &Path) -> bool {
    sdk_architecture(target).is_some_and(|arch| original_path(target, arch).is_file())
}

pub fn has_proxy_files(target: &Path) -> bool {
    repairable(target) || saved_proxy(target).is_file()
}

// Both the sidebar and details must evaluate the same effective SDK targets.
pub fn installation_state(targets: &[PathBuf]) -> (Vec<InstalledProxy>, bool) {
    let mut proxies = Vec::new();
    let mut repair = false;
    for target in targets {
        if let Some(item) = installed(target) {
            repair |= !repairable(target);
            proxies.push(item);
        } else {
            repair |= has_proxy_files(target);
        }
    }
    repair |= !proxies.is_empty() && proxies.len() != targets.len();
    (proxies, repair)
}

pub(crate) fn runtime_snapshot(target: &Path) -> PathBuf {
    let name = runtime_path(target)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    target.with_file_name(if name == "libusbK.dll" {
        "OpenUSBIO.manager.libusbk".to_owned()
    } else {
        format!("OpenUSBIO.manager.{name}")
    })
}

pub fn runtime_path(target: &Path) -> PathBuf {
    let old_snapshot = target.with_file_name("OpenUSBIO.manager.libusbk");
    let arch = sdk_architecture(target).unwrap_or(Architecture::X64);
    if pe_architecture(&old_snapshot, true).ok() == Some(arch) {
        return target.with_file_name("libusbK.dll");
    }
    target.with_file_name(match arch {
        Architecture::X86 => "libusbK-x86.dll",
        Architecture::X64 => "libusbK-x64.dll",
    })
}

fn add_runtime(tx: &mut Changes, target: &Path, bytes: &[u8]) -> io::Result<()> {
    let runtime = runtime_path(target);
    if repairable(target) && !runtime.is_file() {
        tx.create(&runtime_snapshot(target), bytes)?;
    }
    tx.create(&runtime, bytes)
}

fn ensure_runtime(tx: &mut Changes, target: &Path, arch: Architecture, path: &Path) -> io::Result<bool> {
    if path.is_file() {
        return if compatible_runtime(path, arch) {
            Ok(false)
        } else {
            Err(invalid(
                "Choose a libusbK DLL matching the architecture of the proxy.",
            ))
        };
    }
    let bytes = crate::release::bundled_runtime(arch)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "libusbK.dll is missing. Download missing libraries in Configuration, then reinstall the proxy.",
        )
    })?;
    add_runtime(tx, target, &bytes)?;
    Ok(true)
}

pub(crate) fn configured_runtime(target: &Path) -> PathBuf {
    let preferred = runtime_path(target);
    let fallback = target.with_file_name("libusbK.dll");
    if !preferred.exists() && fallback.exists() {
        fallback
    } else {
        preferred
    }
}

pub fn runtime_missing(target: &Path) -> bool {
    sdk_architecture(target)
        .is_some_and(|arch| !compatible_runtime(&configured_runtime(target), arch))
}

pub fn compatible_runtime(path: &Path, arch: Architecture) -> bool {
    pe_architecture(path, true).ok() == Some(arch)
        && version_fields(path)
            .is_some_and(|(product, _)| product.eq_ignore_ascii_case("libusbK.dll"))
}
fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

struct StagedFile(PathBuf);

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn stage(path: &Path, bytes: &[u8]) -> io::Result<StagedFile> {
    let mut name = path.as_os_str().to_owned();
    name.push(".openusbio-pending");
    let temp = PathBuf::from(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let staged = StagedFile(temp);
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(staged)
}

pub fn write_staged(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let temporary = stage(path, bytes)?;
    fs::rename(&temporary.0, path)
}

pub fn write_new_or_same(path: &Path, bytes: &[u8]) -> io::Result<()> {
    create_if_absent(path, bytes).map(|_| ())
}

fn create_if_absent(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                drop(file);
                let _ = fs::remove_file(path);
                return Err(error);
            }
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if fs::read(path)? == bytes {
                Ok(false)
            } else {
                Err(invalid(
                    "The destination file exists and differs from the prepared library.",
                ))
            }
        }
        Err(error) => Err(error),
    }
}

pub fn install(target: &Path, payload: &Path) -> io::Result<bool> {
    with_rollback(&[(target.to_owned(), Some(payload.to_owned()))], |tx| install_proxy(tx, target, payload, false))
}

pub(crate) const SETTINGS_FILE: &str = "OpenUSBIO.ini";

const SETTINGS_MARKER: &str = "OpenUSBIO.manager.ini.sha256";

fn install_settings(tx: &mut Changes, target: &Path, bytes: &[u8]) -> io::Result<()> {
    let ini = target.with_file_name(SETTINGS_FILE);
    if !ini.try_exists()? {
        tx.create(&ini, bytes)?;
    }
    Ok(())
}

pub(crate) const RUNTIME_FILES: [(&str, &str); 3] = [
    ("libusbK.dll", "OpenUSBIO.manager.libusbk"),
    ("libusbK-x86.dll", "OpenUSBIO.manager.libusbK-x86.dll"),
    ("libusbK-x64.dll", "OpenUSBIO.manager.libusbK-x64.dll"),
];

pub(crate) fn apply_with_settings(
    confirmed: bool,
    entries: &[(PathBuf, Option<PathBuf>)],
    reset_settings: bool,
) -> io::Result<()> {
    with_rollback(entries, |tx| {
        for (target, payload) in entries {
            if let Some(payload) = payload {
                install_proxy(tx, target, payload, confirmed)?;
            } else {
                uninstall_target(tx, target)?;
            }
        }
        if reset_settings {
            reset_batch_settings(tx, entries)?;
        }
        Ok(())
    })
}

// Only remove shared settings once both SDK families have completed successfully.
fn reset_batch_settings(tx: &mut Changes, entries: &[(PathBuf, Option<PathBuf>)]) -> io::Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for (target, payload) in entries {
        let ini = target.with_file_name(SETTINGS_FILE);
        if !seen.insert(ini.clone()) || (payload.is_none() && other_proxy_present(target)) {
            continue;
        }
        tx.remove(&ini)?;
        tx.remove(&target.with_file_name(SETTINGS_MARKER))?;
    }
    Ok(())
}

fn other_proxy_present(target: &Path) -> bool {
    crate::SDK_NAMES.iter().any(|name| {
        let other = target.with_file_name(name);
        installed(&other).is_some() || has_proxy_files(&other)
    })
}

fn with_rollback<T>(
    entries: &[(PathBuf, Option<PathBuf>)],
    apply: impl FnOnce(&mut Changes) -> io::Result<T>,
) -> io::Result<T> {
    crate::service::with_sdk_access(entries.iter().map(|(target, _)| target.as_path()), || {
        transaction(apply)
    })
}

// Journal only completed mutations, even when two SDKs share a runtime.
// Compare the last value we wrote before undoing each change in reverse order.
#[derive(Default)]
struct Changes(Vec<(PathBuf, Option<Vec<u8>>, Option<Vec<u8>>)>);

impl Changes {
    fn replace(&mut self, path: &Path, staged: &StagedFile, before: Option<Vec<u8>>, bytes: &[u8]) -> io::Result<()> {
        if read_optional(path)? != before {
            return Err(invalid("File changed before replacement."));
        }
        fs::rename(&staged.0, path)?;
        self.0.push((path.to_owned(), before, Some(bytes.to_vec())));
        Ok(())
    }

    fn write(&mut self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let before = read_optional(path)?;
        if before.as_deref() == Some(bytes) { return Ok(()); }
        self.replace(path, &stage(path, bytes)?, before, bytes)
    }

    fn create(&mut self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if create_if_absent(path, bytes)? {
            self.0.push((path.to_owned(), None, Some(bytes.to_vec())));
        }
        Ok(())
    }

    fn remove(&mut self, path: &Path) -> io::Result<()> {
        if let Some(before) = read_optional(path)? {
            fs::remove_file(path)?;
            self.0.push((path.to_owned(), Some(before), None));
        }
        Ok(())
    }
}

fn transaction<T>(apply: impl FnOnce(&mut Changes) -> io::Result<T>) -> io::Result<T> {
    let mut changes = Changes::default();
    let error = match apply(&mut changes) {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let mut failures = Vec::new();
    let mut skipped = std::collections::BTreeSet::new();
    for (path, before, expected) in changes.0.into_iter().rev() {
        if skipped.contains(&path) { continue; }
        let restore = read_optional(&path).and_then(|current| {
            if current != expected {
                return Err(invalid("Externally changed file left untouched."));
            }
            match (before, expected) {
                (Some(bytes), None) => write_new_or_same(&path, &bytes),
                (Some(bytes), Some(_)) => write_staged(&path, &bytes),
                (None, _) => remove_if_present(&path),
            }
        });
        if let Err(reason) = restore {
            failures.push(format!("{} · {reason}", path.display()));
            skipped.insert(path);
        }
    }
    if failures.is_empty() { Err(error) } else {
        Err(io::Error::other(format!("{error}\nRollback incomplete: {}", failures.join("\n"))))
    }
}

fn install_proxy(tx: &mut Changes, target: &Path, payload: &Path, confirmed: bool) -> io::Result<bool> {
    let arch =
        sdk_architecture(target).ok_or_else(|| invalid("This SDK library is not supported."))?;
    let previous = read_optional(target)?;
    if pe_architecture(payload, true)? != arch {
        return Err(invalid(
            "The proxy and destination DLL must have the same architecture.",
        ));
    }
    let payload_info = installed(payload)
        .ok_or_else(|| invalid("The selected DLL does not identify itself as OpenUSBIO."))?;
    let backup = original_path(target, arch);
    let original = if previous.is_none() || installed(target).is_some() {
        backup.as_path()
    } else {
        target
    };
    let original_bytes = if original == target {
        previous.as_ref().expect("existing original DLL").clone()
    } else {
        fs::read(original)?
    };
    if pe_architecture(original, true)? != arch || installed(original).is_some() {
        return Err(invalid(
            "Original SDK does not match the proxy architecture.",
        ));
    }
    let payload_bytes = fs::read(payload)?;
    let expected = Pe(&original_bytes).exports();
    check_sdk_exports(expected.as_ref(), is_legacy(target))?;
    let actual = Pe(&payload_bytes).exports().ok_or_else(|| invalid("The proxy export table is missing."))?;
    if !confirmed && (expected.as_ref() != Some(&actual) || requires_confirmation(&original_bytes, arch, is_legacy(target))) {
        return Err(invalid("Review this SDK and confirm installation in the Manager."));
    }
    if payload_info.version.is_empty() {
        return Err(invalid("The selected OpenUSBIO library has no version."));
    }
    let temporary = stage(target, &payload_bytes)?;
    if read_optional(target)? != previous {
        return Err(invalid(
            "The destination DLL changed while preparing the installation.",
        ));
    }
    crate::service::terminate_xrdd_for(target)?;
    if original == target {
        save_original(tx, &backup, &original_bytes, confirmed)?;
    }
    let mut repaired_runtime = false;
    let selected_runtime = configured_runtime(target);
    if selected_runtime == runtime_path(target)
        && !compatible_runtime(&runtime_path(target), arch)
        && runtime_snapshot(target).is_file()
    {
        let expected = fs::read(runtime_snapshot(target))?;
        let runtime = runtime_path(target);
        let current = read_optional(&runtime)?;
        if current.as_deref() != Some(&expected) {
            if let Some(current) = &current {
                tx.create(&runtime.with_extension("dll.openusbio-replaced"), current)?;
            }
            tx.write(&runtime, &expected)?;
            repaired_runtime = true;
        }
    } else if crate::instrument::connected().is_ok_and(|devices| {
        devices.iter().any(|device| crate::instrument::service_matches(&device.service, Backend::LibUsb))
    }) {
        repaired_runtime = ensure_runtime(tx, target, arch, &selected_runtime)?;
    } else if !selected_runtime.exists() {
        if let Some(bytes) = crate::release::bundled_runtime(arch)? {
            add_runtime(tx, target, &bytes)?;
            repaired_runtime = true;
        }
    }
    if let Some(settings) = crate::release::package_settings(payload)? {
        install_settings(tx, target, &settings)?;
    }
    let changed = previous.as_deref() != Some(&payload_bytes) || repaired_runtime;
    tx.write(&saved_proxy(target), &payload_bytes)?;
    if previous.as_deref() != Some(&payload_bytes) {
        tx.replace(target, &temporary, previous, &payload_bytes)?;
    }
    Ok(changed)
}

pub fn uninstall(target: &Path) -> io::Result<()> {
    apply_with_settings(false, &[(target.to_owned(), None)], false)
}

fn uninstall_target(tx: &mut Changes, target: &Path) -> io::Result<()> {
    let arch = sdk_architecture(target).ok_or_else(|| invalid("Unsupported library."))?;
    let backup = original_path(target, arch);
    let current = read_optional(target)?;
    let original = read_optional(&backup)?;
    let is_proxy = installed(target).is_some();
    if is_proxy || current.is_none() {
        if let Some(bytes) = &original {
            if pe_architecture(&backup, true)? != arch || installed(&backup).is_some() {
                return Err(invalid("The backup is not an original SDK DLL for this architecture."));
            }
            let replacement = stage(target, bytes)?;
            crate::service::terminate_xrdd_for(target)?;
            if read_optional(target)? != current || read_optional(&backup)? != original {
                return Err(invalid("The SDK changed while preparing the uninstallation."));
            }
            tx.replace(target, &replacement, current.clone(), bytes)?;
        } else if is_proxy || saved_proxy(target).is_file() {
            return Err(io::Error::new(io::ErrorKind::NotFound,
                format!("The original SDK backup is missing: {}", backup.display())));
        }
    } else if let Some(old) = &original {
        // Leave the application's new SDK in place and preserve its previous version.
        if current.as_ref() != Some(old) {
            archive_backup(&backup, old)?;
        }
    }
    tx.remove(&saved_proxy(target))?;
    tx.remove(&target.with_extension("dll.openusbio-replaced"))?;
    if original.is_some() {
        if read_optional(&backup)? != original { return Err(invalid("SDK backup changed.")); }
        tx.remove(&backup)?;
    }
    // Shared runtime and settings are needed until the last proxy is gone.
    if other_proxy_present(target) {
        return Ok(());
    }
    for (name, snapshot) in RUNTIME_FILES {
        let runtime = target.with_file_name(name);
        let snapshot = target.with_file_name(snapshot);
        let replaced = runtime.with_extension("dll.openusbio-replaced");
        if let Some(expected) = read_optional(&snapshot)? {
            if read_optional(&runtime)?.as_ref() == Some(&expected) {
                if let Some(previous) = read_optional(&replaced)? {
                    tx.write(&runtime, &previous)?;
                } else {
                    tx.remove(&runtime)?;
                }
            }
        }
        tx.remove(&replaced)?;
        tx.remove(&snapshot)?;
    }

    let ini = target.with_file_name(SETTINGS_FILE);
    tx.remove(&target.with_file_name(SETTINGS_MARKER))?;
    tx.remove(&ini.with_extension("manager.ini-before"))?;
    tx.remove(&ini.with_extension("manager.ini-current"))?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Auto,
    WinUsb,
    LibUsb,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_preserves_external_updates_and_reverts_only_our_changes() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-rollback-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let sdk = root.join("i1Pro.dll");
        let runtime = root.join("runtime.dll");
        let sibling = root.join("EyeOne.dll");
        let new_file = root.join("snapshot");
        fs::write(&sdk, b"old")?;
        fs::write(&runtime, b"existing")?;
        fs::write(&sibling, b"original")?;
        let result: io::Result<()> = transaction(|tx| {
            tx.write(&sdk, b"proxy")?;
            tx.remove(&runtime)?;
            tx.create(&new_file, b"temp")?;
            tx.create(&sibling, b"original")?;
            fs::write(&sdk, b"vendor update")?;
            fs::write(&sibling, b"external")?;
            Err(invalid("simulated failure"))
        });
        assert!(result.unwrap_err().to_string().contains("left untouched"));
        assert_eq!(fs::read(&sdk)?, b"vendor update");
        assert_eq!(fs::read(&sibling)?, b"external");
        assert_eq!(fs::read(&runtime)?, b"existing");
        assert!(!new_file.exists());
        fs::remove_dir_all(root)
    }

    #[test]
    fn confirmation_depends_on_sdk_family_and_size() {
        let bytes = vec![0; 1024 * 1024];
        assert!(requires_confirmation(&bytes, Architecture::X86, false));
        assert!(requires_confirmation(&bytes[1..], Architecture::X86, false));
        assert!(requires_confirmation(&bytes, Architecture::X64, true));
    }

    #[test]
    fn recognizable_exports_accept_sdk_variants_but_not_unrelated_dlls() {
        let legacy = BTreeMap::from([("I1_Calibrate", 4), ("I1_GetSpectrum", 7), ("I1_IsConnected", 14)]);
        let xrga = BTreeMap::from([("_I1_Calibrate@4", 81), ("I1_TriggerMeasurement", 44), ("_I1_GetDevices@8", 27)]);
        let unrelated = BTreeMap::from([("DllRegisterServer", 1), ("DllGetClassObject", 2)]);
        let old = BTreeMap::from([("I1_Calibrate", 1), ("I1_KeyPressed", 2), ("I1_IsConnected", 3)]);
        assert!(recognizable_sdk(&old, true));
        assert!(!recognizable_sdk(&old, false));
        assert!(!recognizable_sdk(&BTreeMap::from([("I1_Calibrate", 1), ("I1_IsConnected", 2)]), true));
        assert!(recognizable_sdk(&legacy, true));
        assert!(recognizable_sdk(&xrga, false));
        assert!(!recognizable_sdk(&legacy, false));
        assert!(!recognizable_sdk(&xrga, true));
        assert!(!recognizable_sdk(&unrelated, false));
        assert!(!recognizable_sdk(&unrelated, true));
        assert!(check_sdk_exports(Pe(&[0; 64]).exports().as_ref(), false).is_err());
        assert!(check_sdk_exports(None, false).is_err());
        assert!(check_sdk_exports(Some(&unrelated), true).is_err());
    }

    #[test]
    fn confirmed_update_archives_previous_sdk_and_uninstall_preserves_siblings() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-backup-conflict-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let target = root.join("i1Pro.dll");
        let backup = original_path(&target, Architecture::X86);
        fs::write(&backup, b"old SDK")?;
        fs::write(&target, b"replacement")?;
        assert!(sdk_warning(&target).is_err());
        assert!(save_original(&mut Changes::default(), &backup, b"replacement", false).is_err());
        assert_eq!(fs::read(&backup)?, b"old SDK");
        save_original(&mut Changes::default(), &backup, b"replacement", true)?;
        assert_eq!(fs::read(&backup)?, b"replacement");
        let archive = backup.with_extension(format!("dll.{}.bak", hash(b"old SDK")?));
        assert_eq!(fs::read(&archive)?, b"old SDK");
        let sibling = target.with_file_name("EyeOne64.dll.openusbio-known");
        fs::write(&sibling, b"other")?;
        uninstall_target(&mut Changes::default(), &target)?;
        assert_eq!(fs::read(&sibling)?, b"other");
        assert!(!backup.exists());
        fs::remove_file(sibling)?;
        fs::remove_file(archive)?;
        fs::remove_file(target)?;
        fs::remove_dir(root)?;
        Ok(())
    }

    #[test]
    fn conflicting_archive_stops_rotation_without_data_loss() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-archive-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let backup = root.join("original.dll");
        let archive = backup.with_extension(format!("dll.{}.bak", hash(b"old")?));
        fs::write(&backup, b"old")?;
        fs::write(&archive, b"different")?;
        assert!(save_original(&mut Changes::default(), &backup, b"new", true).is_err());
        assert_eq!(fs::read(&backup)?, b"old");
        assert_eq!(fs::read(&archive)?, b"different");
        fs::remove_file(backup)?;
        fs::remove_file(archive)?;
        fs::remove_dir(root)
    }

    #[test]
    fn four_sdk_variants_have_distinct_backup_paths() {
        for (dll, arch, legacy, backup) in [
            ("i1Pro.dll", Architecture::X86, false, "OpenUSBIO_original32.dll"),
            ("i1Pro64.dll", Architecture::X64, false, "OpenUSBIO_original64.dll"),
            ("EyeOne.dll", Architecture::X86, true, "OpenUSBIO_legacy_original32.dll"),
            ("EyeOne64.dll", Architecture::X64, true, "OpenUSBIO_legacy_original64.dll"),
        ] {
            let path = Path::new(dll);
            assert!(sdk_architecture(path) == Some(arch));
            assert_eq!(is_legacy(path), legacy);
            assert_eq!(original_path(path, arch), PathBuf::from(backup));
        }
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn settings_choice_is_transactional_and_shared_between_sdks() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("openusbio-settings-{}-{}",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root)?;
        let ini = root.join(SETTINGS_FILE);
        let target = root.join("i1Pro64.dll");
        let sibling = root.join("EyeOne64.dll");
        let entries = [(target.clone(), None)];
        transaction(|tx| install_settings(tx, &target, b"; initial"))?;
        fs::write(&ini, b"; edited")?;
        transaction(|tx| install_settings(tx, &target, b"; updated"))?;
        apply_with_settings(false, &entries, false)?;
        assert_eq!(fs::read(&ini)?, b"; edited");
        fs::write(saved_proxy(&sibling), b"other")?;
        apply_with_settings(false, &entries, true)?;
        assert_eq!(fs::read(&ini)?, b"; edited");
        fs::remove_file(saved_proxy(&sibling))?;
        let reinstall = [(target.clone(), Some(target.clone())), (sibling.clone(), Some(sibling))];
        let result: io::Result<()> = transaction(|tx| {
            reset_batch_settings(tx, &reinstall)?;
            assert!(!ini.exists());
            Err(invalid("simulated failure"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&ini)?, b"; edited");
        transaction(|tx| reset_batch_settings(tx, &reinstall))?;
        assert!(!ini.exists());
        fs::write(&ini, b"; edited")?;
        apply_with_settings(false, &entries, true)?;
        assert!(!ini.exists());
        fs::remove_dir(root)
    }
}
