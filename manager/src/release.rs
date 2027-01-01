use crate::{driver, manager_data, proxy, Architecture};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

pub const BUNDLED_CHANNEL: &str = match option_env!("OPENUSBIO_BUNDLE_CHANNEL") {
    Some(channel) => channel,
    None => "Pre-release",
};

const REPO: &str = "klami85/OpenUSBIO";
pub const RELEASES_PAGE: &str = "https://github.com/klami85/OpenUSBIO/releases";

#[derive(Clone)]
pub struct ReleaseChoice {
    pub tag: String,
    pub name: String,
    url: String,
    digest: String,
    preview: bool,
    imported: bool,
}

impl ReleaseChoice {
    pub fn imported(&self) -> bool { self.imported }
}

pub struct Catalog(Vec<Value>);

#[derive(Clone)]
pub struct Version {
    pub local: bool,
    pub tag: String,
    pub name: String,
    pub prerelease: bool,
    pub packages: Vec<ReleaseChoice>,
}

impl Catalog {
    pub fn has_proxy_update(&self, targets: &[PathBuf], installed: &[[u32; 4]]) -> bool {
        self.0.iter().any(|release| {
            release["tag_name"].as_str().is_some_and(|tag| {
                release["prerelease"].as_bool() != Some(true)
                    && is_proxy_update(version_key(tag), installed)
                    && targets.iter().all(|target| {
                        variant(target).is_ok() && choice(release).is_some()
                    })
            })
        })
    }

    pub fn choices(&self, targets: &[PathBuf]) -> Vec<Version> {
        if targets.is_empty() {
            return Vec::new();
        }
        let mut versions: Vec<_> = self
            .0
            .iter()
            .filter_map(|release| {
                let packages: Vec<_> = targets
                    .iter()
                    .map(|target| variant(target).ok().and_then(|_| choice(release)))
                    .collect::<Option<_>>()?;
                let first = packages.first()?;
                Some(Version {
                    local: false,
                    tag: first.tag.clone(),
                    name: first.name.clone(),
                    prerelease: release["prerelease"].as_bool().unwrap_or(false),
                    packages,
                })
            })
            .collect();
        versions.sort_by_key(|version| {
            (
                version.prerelease,
                std::cmp::Reverse(version_key(&version.tag)),
            )
        });
        versions
    }
}

fn gh(args: &[&str]) -> io::Result<Vec<u8>> {
    use std::os::windows::process::CommandExt;
    let response = std::process::Command::new("gh.exe")
        .env("GH_PROMPT_DISABLED", "1")
        .creation_flags(0x0800_0000)
        .args(args)
        .output()?;
    if response.status.success() {
        Ok(response.stdout)
    } else {
        Err(io::Error::other("GitHub CLI could not access the release."))
    }
}

pub fn catalog() -> io::Result<Catalog> {
    let path = format!("repos/{REPO}/releases?per_page=30");
    let cache = manager_data()?.join("proxy-versions").join("stable-catalog.json");
    let online = || -> io::Result<Vec<Value>> {
        let bytes = fetch(&format!("https://api.github.com/{path}")).or_else(|_| gh(&["api", &path]))?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    };
    let mut releases = match online() {
        Ok(releases) => releases,
        Err(error) => {
            let bytes = fs::read(&cache).map_err(|_| error)?;
            return serde_json::from_slice(&bytes).map(Catalog).map_err(io::Error::other);
        }
    };
    releases.retain(|release| release["draft"].as_bool() != Some(true));
    // Cache the newest stable release on startup, never install it automatically.
    if let Some((item, package)) = releases.iter()
        .filter(|item| item["prerelease"].as_bool() != Some(true))
        .filter_map(|item| choice(item).map(|package| (item, package)))
        .max_by_key(|(_, package)| version_key(&package.tag))
    {
        if ["EyeOne.dll", "EyeOne64.dll", "i1Pro.dll", "i1Pro64.dll"].iter()
            .all(|name| load_version(Path::new(name), &package).is_ok())
        {
            if let Ok(bytes) = serde_json::to_vec(&[item]) {
                let _ = proxy::write_staged(&cache, &bytes);
            }
        }
    }
    Ok(Catalog(releases))
}

fn variant(target: &Path) -> io::Result<(&'static str, &'static str)> {
    match (proxy::sdk_architecture(target), proxy::is_legacy(target)) {
        (Some(Architecture::X86), false) => Ok((
            "XRGA-x86/i1Pro.dll",
            "OpenUSBIO-proxy-x86.dll",
        )),
        (Some(Architecture::X86), true) => Ok((
            "Legacy-x86/EyeOne.dll",
            "OpenUSBIO-proxy-legacy-x86.dll",
        )),
        (Some(Architecture::X64), false) => Ok((
            "XRGA-x64/i1Pro64.dll",
            "OpenUSBIO-proxy-x64.dll",
        )),
        (Some(Architecture::X64), true) => Ok((
            "Legacy-x64/EyeOne64.dll",
            "OpenUSBIO-proxy-legacy-x64.dll",
        )),
        _ => Err(io::Error::other("Unsupported SDK library.")),
    }
}

fn choice(release: &Value) -> Option<ReleaseChoice> {
    let assets = release["assets"].as_array()?;
    let tag = release["tag_name"].as_str()?;
    let version = tag.strip_prefix("proxy-v")?;
    let version = match version.split_once('-') {
        Some((base, suffix)) if release["prerelease"] == true && !suffix.is_empty()
            && suffix.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-')) => base,
        Some(_) => return None,
        None => version,
    };
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|part| part.parse::<u32>().is_err()) {
        return None;
    }
    let prefix = format!("https://github.com/{REPO}/releases/download/{tag}/");
    let candidate = |name| {
        assets.iter().find_map(|asset| {
            let url = asset["browser_download_url"].as_str()?;
            let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?;
            (asset["name"].as_str() == Some(name)
                && asset["state"].as_str() == Some("uploaded")
                && url == format!("{prefix}{name}")
                && digest.len() == 64
                && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| (url.to_owned(), digest.to_owned()))
        })
    };
    let tag = tag.to_owned();
    let (url, digest) = candidate("OpenUSBIO-Manual-Windows.zip")?;
    let name = release["name"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or(&tag)
        .to_owned();
    Some(ReleaseChoice {
        imported: false,
        preview: release["prerelease"].as_bool().unwrap_or(false),
        tag,
        name,
        url,
        digest,
    })
}


fn extract_entry(archive: &Path, entry: &str) -> io::Result<Option<Vec<u8>>> {
    let result = driver::windows_tool("tar.exe").arg("-xOf").arg(archive).arg(entry).output()?;
    Ok((result.status.success() && !result.stdout.is_empty()).then_some(result.stdout))
}

fn extract_proxy(archive: &Path, manual_entry: &str) -> io::Result<(Vec<u8>, String)> {
    for entry in [
        manual_entry.to_owned(),
        format!("proxy/{manual_entry}"),
    ] {
        if let Some(bytes) = extract_entry(archive, &entry)? {
            return Ok((bytes, entry));
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidData,
        "The archive does not contain a compatible proxy.",
    ))
}

fn validated_payload(target: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let (relative, _) = variant(target)?;
    let hash = proxy::hash(bytes)?;
    let path = manager_data()?
        .join("proxy-versions")
        .join(hash)
        .join(relative);
    if fs::read(&path).ok().as_deref() != Some(bytes) {
        proxy::write_staged(&path, bytes)?;
    }
    if crate::pe_architecture(&path, true).ok() != proxy::sdk_architecture(target)
        || proxy::installed(&path).is_none()
    {
        return Err(io::Error::other(
            "The selected file is not a compatible OpenUSBIO proxy.",
        ));
    }
    Ok(path)
}

const NAMES: [&str; 4] = ["EyeOne.dll", "EyeOne64.dll", "i1Pro.dll", "i1Pro64.dll"];

#[derive(Default)]
pub struct Library(Vec<(ReleaseChoice, Vec<String>, bool)>);

fn root() -> io::Result<PathBuf> {
    Ok(manager_data()?.join("proxy-versions"))
}

impl Version {
    pub fn id(&self) -> &str { &self.packages[0].digest }

    // Availability and release channel are independent, including offline.
    pub fn channel(&self) -> &'static str {
        if self.packages[0].imported() { "Dev" }
        else if self.prerelease { "Pre-release" }
        else { "Stable" }
    }

    pub fn label(&self, versions: &[Version], bundled: Option<&str>) -> String {
        let kind = crate::i18n::t(if self.local { "Local" } else { "Download" });
        let collision = bundled.is_some_and(|b| version_key(b) == version_key(&self.tag))
            || versions.iter().any(|v| v.id() != self.id() && version_key(&v.tag) == version_key(&self.tag));
        let suffix = if collision { format!(" · {}", &self.id()[..8]) } else { String::new() };
        format!("{} · {} ({kind}{suffix})", self.tag.trim_start_matches("proxy-v").trim_start_matches('v'), self.channel())
    }
}

impl Library {
    pub fn read() -> Self {
        let Ok(entries) = root().and_then(fs::read_dir) else { return Self::default() };
        Self(entries.flatten().filter_map(|entry| {
            let digest = entry.file_name().to_str()?.to_ascii_lowercase();
            if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
            let dir = entry.path();
            let index = dir.join("package.json");
            let mut info: Value = serde_json::from_slice(&fs::read(&index).ok()?).ok()?;
            // Recheck old indexes against the current ZIP layout before listing them.
            if info["layout"] != 1 {
                let tag = info["version"].as_str()?;
                let expected = (info["imported"] == false).then_some((tag, info["preview"].as_bool().unwrap_or(true)));
                let archive = dir.join("release.zip");
                verify(&fs::read(&archive).ok()?, Some(&digest)).ok()?;
                index_package(&archive, &digest, expected).ok()?;
                info = serde_json::from_slice(&fs::read(&index).ok()?).ok()?;
            }
            let tag = info["version"].as_str()?.to_owned();
            let files: Vec<String> = serde_json::from_value(info["files"].clone()).ok()?;
            if !files.iter().all(|f| NAMES.contains(&f.as_str())) || files.is_empty()
                || verify(&fs::read(dir.join("release.zip")).ok()?, Some(&digest)).is_err() { return None; }
            let prerelease = info["preview"].as_bool().unwrap_or(true);
            let imported = info["imported"].as_bool().unwrap_or(true);
            Some((ReleaseChoice { name: tag.clone(), tag, digest, preview: prerelease, imported, url: String::new() }, files, prerelease))
        }).collect())
    }

    pub fn choices(&self, catalog: Option<&Catalog>, targets: &[PathBuf]) -> Vec<Version> {
        if targets.is_empty() { return Vec::new(); }
        let mut versions = catalog.map_or_else(Vec::new, |c| c.choices(targets));
        for (package, files, preview) in &self.0 {
            if !targets.iter().all(|p| p.file_name().is_some_and(|n| files.iter().any(|f| n.to_string_lossy().eq_ignore_ascii_case(f)))) {
                continue;
            }
            if let Some(v) = versions.iter_mut().find(|v| v.id().eq_ignore_ascii_case(&package.digest)) {
                v.local = true;
                if package.imported() {
                    v.packages = vec![package.clone(); targets.len()];
                }
            } else {
                versions.push(Version { local: true, tag: package.tag.clone(), name: package.name.clone(),
                    prerelease: *preview, packages: vec![package.clone(); targets.len()] });
            }
        }
        versions.sort_by_key(|v| (v.prerelease, std::cmp::Reverse(version_key(&v.tag)), !v.local));
        versions
    }
}

fn index_package(archive: &Path, digest: &str, expected: Option<(&str, bool)>) -> io::Result<()> {
    let mut files = Vec::new();
    let mut version = None;
    for name in NAMES {
        let target = Path::new(name);
        let (manual, _) = variant(target)?;
        let (bytes, _) = match extract_proxy(archive, manual) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => continue,
            Err(e) => return Err(e),
        };
        let path = validated_payload(target, &bytes)?;
        let found = proxy::installed(&path).ok_or_else(|| io::Error::other("Invalid proxy"))?.version;
        if version.as_ref().is_some_and(|v| v != &found) ||
            expected.is_some_and(|(tag, _)| version_key(tag) != version_key(&found)) {
            return Err(io::Error::other("Inconsistent proxy versions in package."));
        }
        version = Some(found);
        files.push(name);
    }
    let version = version.ok_or_else(|| io::Error::other("The archive does not contain a compatible proxy."))?;
    let preview = expected.map_or_else(|| version.contains('-'), |(_, pre)| pre);
    let meta = serde_json::json!({"layout":1,"version":version,"files":files,"preview":preview,"imported":expected.is_none()});
    let dir = root()?.join(digest);
    let data = fs::read(archive)?;
    verify(&data, Some(digest))?;
    if archive != dir.join("release.zip") {
        proxy::write_staged(&dir.join("release.zip"), &data)?;
    }
    proxy::write_staged(&dir.join("package.json"), &serde_json::to_vec(&meta)?)
}

pub fn import_zip(archive: &Path) -> io::Result<String> {
    // Accept a normal package or the outer ZIP produced by GitHub Actions.
    for entry in [
        "out/windows/OpenUSBIO-Manual-Windows.zip", "OpenUSBIO-Manual-Windows.zip",
        "OpenUSBIO-Manager-Offline-Windows.zip", "out/windows/OpenUSBIO-Manager-Offline-Windows.zip",
    ] {
        if let Some(bytes) = extract_entry(archive, entry)? {
            let digest = proxy::hash(&bytes)?.to_ascii_lowercase();
            let inner = root()?.join(&digest).join("imported.zip");
            proxy::write_staged(&inner, &bytes)?;
            let result = index_package(&inner, &digest, None);
            let _ = fs::remove_file(inner);
            result?;
            return Ok(digest);
        }
    }
    let digest = proxy::hash(&fs::read(archive)?)?.to_ascii_lowercase();
    index_package(archive, &digest, None)?;
    Ok(digest)
}

pub fn load_version(target: &Path, release: &ReleaseChoice) -> io::Result<PathBuf> {
    let download = || -> io::Result<Vec<u8>> {
        let name = release.url.rsplit('/').next().unwrap_or_default();
        if release.url.is_empty() { return Err(io::Error::other("Local proxy package missing or damaged.")); }
        let bytes = fetch(&release.url).or_else(|_| {
            gh(&[
                "release",
                "download",
                &release.tag,
                "--repo",
                REPO,
                "--pattern",
                name,
                "--output",
                "-",
            ])
        })?;
        verify(&bytes, Some(&release.digest))?;
        Ok(bytes)
    };
    let archive = manager_data()?
        .join("proxy-versions")
        .join(&release.digest)
        .join("release.zip");
    if !fs::read(&archive).is_ok_and(|bytes| verify(&bytes, Some(&release.digest)).is_ok()) {
        proxy::write_staged(&archive, &download()?)?;
    }
    let index = archive.with_file_name("package.json");
    // Refresh older indexes when GitHub confirms the exact ZIP digest.
    if !index.is_file() || (!release.url.is_empty() && fs::read(&index).ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_none_or(|meta| meta["imported"].is_null() || (meta["imported"] == false && meta["preview"] != release.preview))) {
        index_package(&archive, &release.digest, Some((&release.tag, release.preview)))?;
    }
    let (manual, _) = variant(target)?;
    let (bytes, entry) = extract_proxy(&archive, manual)?;
    let path = validated_payload(target, &bytes)?;
    if proxy::installed(&path).is_none_or(|p| version_key(&p.version) != version_key(&release.tag)) {
        return Err(io::Error::other("The proxy version does not match the release tag."));
    }
    let folder = entry.rsplit_once('/').unwrap().0;
    let Some(settings) = extract_entry(&archive, &format!("{folder}/OpenUSBIO.ini"))? else {
        return Ok(path);
    };
    // Isolate packages with identical DLLs and different optional settings.
    let staged = root()?.join(&release.digest).join("configured")
        .join(proxy::hash(&settings)?).join(manual);
    proxy::write_staged(&staged, &bytes)?;
    proxy::write_staged(&staged.with_file_name("OpenUSBIO.ini"), &settings)?;
    Ok(staged)
}

pub(crate) fn package_settings(payload: &Path) -> io::Result<Option<Vec<u8>>> {
    if !payload.is_absolute() { return Ok(None); }
    let base = root()?;
    let Ok(relative) = payload.strip_prefix(&base) else { return Ok(None) };
    let parts: Vec<_> = relative.iter().collect();
    if parts.len() != 5 || parts[1] != "configured" { return Ok(None); }
    let bytes = fs::read(payload.with_file_name("OpenUSBIO.ini"))?;
    verify(&bytes, parts[2].to_str())?;
    Ok(Some(bytes))
}

fn fetch(url: &str) -> io::Result<Vec<u8>> {
    let response = driver::windows_tool("curl.exe")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "25",
            "--max-filesize",
            "16777216",
            "--user-agent",
            "OpenUSBIO-Manager",
            url,
        ])
        .output()?;
    if response.status.success() {
        Ok(response.stdout)
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&response.stderr).trim().to_owned(),
        ))
    }
}

fn read_local(root: &Path, relative: &str) -> io::Result<Option<PathBuf>> {
    let payload = root.join(relative);
    if !payload.is_file() {
        return Ok(None);
    }
    let sums = fs::read_to_string(root.join("SHA256SUMS.txt"))?;
    let expected = sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*').replace('\\', "/") == relative).then_some(hash)
    });
    verify(&fs::read(&payload)?, expected)?;
    Ok(Some(payload))
}

pub fn bundled_runtime(arch: Architecture) -> io::Result<Option<Vec<u8>>> {
    let relative = match arch {
        Architecture::X86 => "x86/libusbK-x86.dll",
        Architecture::X64 => "x64/libusbK-x64.dll",
    };
    let root = std::env::current_exe()?.with_file_name("proxy");
    let modern = format!("XRGA-{relative}");
    let Some(path) = read_local(&root, &modern)? else {
        return driver::cached_runtime(arch);
    };
    if crate::pe_architecture(&path, true)? != arch {
        return Err(io::Error::other(
            "The bundled libusbK.dll does not match the proxy architecture.",
        ));
    }
    fs::read(path).map(Some)
}

fn verify(bytes: &[u8], expected: Option<&str>) -> io::Result<()> {
    if expected.is_some_and(|expected| {
        proxy::hash(bytes).is_ok_and(|hash| hash.eq_ignore_ascii_case(expected))
    }) {
        Ok(())
    } else {
        Err(io::Error::other(
            "The proxy package SHA-256 does not match.",
        ))
    }
}

fn remote(target: &Path, cache: &Path, relative: &str) -> io::Result<PathBuf> {
    let latest = catalog()?.choices(&[target.to_owned()])
        .into_iter()
        .find(|version| !version.prerelease)
        .and_then(|version| version.packages.into_iter().next())
        .ok_or_else(|| io::Error::other("No compatible verified release is available."))?;
    let download = load_version(target, &latest)?;
    let bytes = fs::read(&download)?;
    let sum = proxy::hash(&bytes)?;
    let downloaded_version = proxy::installed(&download)
        .ok_or_else(|| {
            io::Error::other("The release does not provide valid OpenUSBIO Proxy metadata.")
        })?
        .version;
    if let Some(existing) = read_local(cache, relative).ok().flatten() {
        if let Some(previous) = proxy::installed(&existing) {
            if version_key(&previous.version) > version_key(&downloaded_version) {
                return Err(io::Error::other(
                    "The online release is older than the cached package.",
                ));
            }
        }
    }
    let payload = cache.join(relative);
    proxy::write_staged(&payload, &bytes)?;
    proxy::write_staged(
        &cache.join("SHA256SUMS.txt"),
        format!("{sum}  {relative}\n").as_bytes(),
    )?;
    Ok(payload)
}

pub fn version_key(version: &str) -> [u32; 4] {
    let mut key = [0; 4];
    for (number, component) in key.iter_mut().zip(
        version
            .trim_start_matches("proxy-v")
            .trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or("")
            .split('.'),
    ) {
        *number = component.trim().parse().unwrap_or_default();
    }
    key
}

pub fn is_proxy_update(candidate: [u32; 4], installed: &[[u32; 4]]) -> bool {
    candidate > [0; 4]
        && installed.iter().all(|version| *version <= candidate)
        && installed.iter().any(|version| *version > [0; 4] && *version < candidate)
}

pub fn bundled_versions() -> BTreeMap<String, String> {
    crate::SDK_NAMES
        .iter()
        .filter_map(|name| {
            let path = bundled_payload(Path::new(name)).ok()?;
            let version = proxy::installed(&path)?.version;
            Some((name.to_ascii_lowercase(), version))
        })
        .collect()
}

pub fn bundled_payload(target: &Path) -> io::Result<PathBuf> {
    let (relative, _) = variant(target)?;
    let bundle = std::env::current_exe()?.with_file_name("proxy");
    read_local(&bundle, relative)?
        .ok_or_else(|| io::Error::other("The bundled package does not contain this proxy."))
}

pub fn payload(target: &Path, check_online: bool) -> io::Result<(PathBuf, bool)> {
    let arch =
        proxy::sdk_architecture(target).ok_or_else(|| io::Error::other("Unsupported SDK."))?;
    let (relative, asset_name) = variant(target)?;
    let executable = std::env::current_exe()?;
    let bundle = executable.with_file_name("proxy");
    let cache = manager_data()?.join("proxy-cache").join(asset_name);
    let mut candidates = Vec::new();
    let mut failure = None;
    for folder in [&cache, &bundle] {
        match read_local(folder, relative) {
            Ok(Some(path)) => candidates.push((path, false)),
            Ok(None) => {}
            Err(error) => failure = Some(error),
        }
    }
    if check_online || candidates.is_empty() {
        match remote(target, &cache, relative) {
            Ok(path) => {
                candidates.retain(|(existing, _)| existing != &path);
                candidates.push((path, true));
            }
            Err(error) => failure = Some(error),
        }
    }
    candidates.into_iter().filter_map(|(path, online)| {
        let version = proxy::installed(&path)?.version;
        (crate::pe_architecture(&path, true).ok() == Some(arch))
            .then_some((version_key(&version), online, path))
    }).max_by_key(|(version, online, _)| (*version, *online))
        .map(|(_, online, path)| (path, online))
        .ok_or_else(|| io::Error::other(format!(
            "No verified {arch} proxy is available. Place the portable package proxy directory beside the manager. {}",
            failure.map(|error| error.to_string()).unwrap_or_default()
        )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, name: &str) -> Value {
        json!({
            "tag_name": tag,
            "assets": [{
                "name": name, "state": "uploaded",
                "browser_download_url": format!("https://github.com/{REPO}/releases/download/{tag}/{name}"),
                "digest": format!("sha256:{}", "a".repeat(64))
            }]
        })
    }

    #[test]
    fn catalog_accepts_only_dedicated_proxy_releases() {
        let targets = NAMES.map(PathBuf::from);
        let catalog = Catalog(vec![
            release("v0.6.3", "OpenUSBIO-Manual-Windows.zip"),
            release("v0.6.3", "OpenUSBIO-Manager-Offline-Windows.zip"),
            release("proxy-v0.7.0", "OpenUSBIO-Manual-Windows.zip"),
        ]);
        let choices = catalog.choices(&targets);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].tag, "proxy-v0.7.0");
        assert_eq!(choices[0].packages.len(), 4);
    }

    #[test]
    fn offline_choices_filter_partial_packages_and_merge_by_hash() {
        let item = release("proxy-v0.6.5", "OpenUSBIO-Manual-Windows.zip");
        let p = choice(&item).unwrap();
        let mut other = p.clone();
        other.digest = "b".repeat(64);
        if other.digest == p.digest { other.digest = "c".repeat(64); }
        let targets = ["EyeOne.dll", "i1Pro.dll"].map(PathBuf::from);
        let catalog = Catalog(vec![item]);
        let library = Library(vec![
            (p.clone(), vec!["EyeOne.dll".into(), "i1Pro.dll".into()], false),
            (other, vec!["EyeOne.dll".into()], false),
        ]);
        assert_eq!(library.choices(None, &targets).len(), 1);
        let versions = library.choices(Some(&catalog), &targets[..1]);
        assert_eq!(versions.len(), 2);
        assert!(versions.iter().all(|v| v.local));
        assert_ne!(versions[0].label(&versions, None), versions[1].label(&versions, None));
        assert!(!Library::default().choices(Some(&catalog), &targets)[0].local);
    }

    #[test]
    fn channels_survive_caching_and_manual_imports() {
        let mut item = release("proxy-v0.7.0", "OpenUSBIO-Manual-Windows.zip");
        let targets = [PathBuf::from("EyeOne.dll")];
        for (preview, channel) in [(true, "Pre-release"), (false, "Stable")] {
            item["prerelease"] = json!(preview);
            let catalog = Catalog(vec![item.clone()]);
            let mut package = choice(&item).unwrap();
            assert_eq!(catalog.choices(&targets)[0].channel(), channel);
            package.url.clear();
            for imported in [false, true] {
                package.imported = imported;
                let local = Library(vec![(package.clone(), vec!["EyeOne.dll".into()], preview)]);
                for online in [None, Some(&catalog)] {
                    let versions = local.choices(online, &targets);
                    assert_eq!(versions.len(), 1);
                    assert!(versions[0].local);
                    assert_eq!(versions[0].channel(), if imported { "Dev" } else { channel });
                }
            }
        }
    }

    #[test]
    fn updates_compare_numeric_components() {
        let targets = [PathBuf::from("EyeOne.dll")];
        let catalog = Catalog(vec![release("proxy-v0.6.11", "OpenUSBIO-Manual-Windows.zip")]);
        assert!(catalog.has_proxy_update(&targets, &[version_key("0.6.1")]));
        assert!(!catalog.has_proxy_update(&targets, &[version_key("0.6.11")]));
        assert!(!catalog.has_proxy_update(&targets, &[version_key("0.7.0")]));
        assert!(version_key("v0.6.11") > version_key("v0.6.9"));
    }

    #[test]
    fn separate_release_tags_ignore_manager_and_compare_proxy_versions() {
        let proxy = release("proxy-v0.6.5", "OpenUSBIO-Manual-Windows.zip");
        let manager = release("manager-v0.7.0", "OpenUSBIO-Manager-Offline-Windows.zip");
        assert!(choice(&manager).is_none());
        assert!(choice(&proxy).is_some());
        assert_eq!(version_key("proxy-v0.6.5"), version_key("0.6.5"));
        let mut preview = release("proxy-v9.0.0-beta.1", "OpenUSBIO-Manual-Windows.zip");
        preview["prerelease"] = json!(true);
        assert!(choice(&preview).is_some());
        let catalog = Catalog(vec![manager, proxy, preview]);
        assert!(!catalog.has_proxy_update(&[PathBuf::from("EyeOne.dll")], &[version_key("0.6.5")]));
    }

    #[test]
    fn import_and_reopen_offline_packages() {
        let Some(raw) = std::env::var_os("OPENUSBIO_TEST_PROXY_ZIP")
            else { return; };
        let archives = std::iter::once(PathBuf::from(raw))
            .chain(std::env::var_os("OPENUSBIO_TEST_MANAGER_ZIP").map(PathBuf::from))
            .chain(std::env::var_os("OPENUSBIO_TEST_CONFIGURED_ZIP").map(PathBuf::from))
            .chain(std::env::var_os("OPENUSBIO_TEST_WRAPPED_ZIP").map(PathBuf::from));
        let targets = NAMES.map(PathBuf::from);
        let mut ids = std::collections::BTreeSet::new();
        if let Some(old) = std::env::var_os("OPENUSBIO_TEST_OLD_LAYOUT") {
            assert!(import_zip(Path::new(&old)).is_err());
        }
        let mut checked_pair = false;
        for archive in archives {
            let id = import_zip(&archive).unwrap();
            ids.insert(id.clone());
            let choices = Library::read().choices(None, &targets);
            assert_eq!(choices.iter().filter(|v| v.id() == id).count(), 1);
            let selected = choices.iter().find(|v| v.id() == id).unwrap();
            if !checked_pair {
                let folder = root().unwrap().join("test-paired-sdk");
                fs::create_dir_all(&folder).unwrap();
                let mut pair = Vec::new();
                for i in [1, 3] {
                    let file = folder.join(&targets[i]);
                    let payload = load_version(&targets[i], &selected.packages[i]).unwrap();
                    fs::copy(payload, &file).unwrap();
                    fs::write(proxy::original_path(&file, Architecture::X64), b"backup").unwrap();
                    pair.push(file);
                }
                let (installed, repair) = proxy::installation_state(&pair);
                assert_eq!(installed.len(), 2);
                assert!(!repair);
                fs::write(&pair[0], b"replacement SDK").unwrap();
                let (installed, repair) = proxy::installation_state(&pair);
                assert_eq!(installed.len(), 1);
                assert!(repair);
                fs::remove_file(proxy::original_path(&pair[0], Architecture::X64)).unwrap();
                assert!(proxy::installation_state(&pair).1);
                for file in &pair {
                    fs::remove_file(file).unwrap();
                }
                fs::remove_file(proxy::original_path(&pair[1], Architecture::X64)).unwrap();
                fs::remove_dir(folder).unwrap();
                checked_pair = true;
            }
            for (target, package) in targets.iter().zip(&selected.packages) {
                assert!(package.url.is_empty());
                assert_eq!(selected.channel(), "Dev");
                let payload = load_version(target, package).unwrap();
                assert!(proxy::installed(&payload).is_some());
                if std::env::var_os("OPENUSBIO_TEST_CONFIGURED_ZIP").map(PathBuf::from).as_ref() == Some(&archive) {
                    assert_eq!(package_settings(&payload).unwrap().unwrap(), b"; sample");
                } else {
                    assert!(package_settings(&payload).unwrap().is_none());
                }
            }
        }
        let choices = Library::read().choices(None, &targets);
        assert!(ids.iter().all(|id| choices.iter().any(|v| v.id() == id)));
    }

    #[test]
    fn reject_unverified_packages() {
        let mut item = release("proxy-v0.6.0", "OpenUSBIO-Manual-Windows.zip");
        item["assets"][0]["digest"] = Value::Null;
        assert!(choice(&item).is_none());
    }
}
