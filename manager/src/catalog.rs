use crate::{driver, manager_data, proxy, App};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs, io,
    path::Path,
    sync::{OnceLock, RwLock, RwLockReadGuard},
};

const BUNDLED: &[u8] = include_bytes!("../assets/applications.json");
const FILE: &str = "applications.json";
const URL: &str =
    "https://raw.githubusercontent.com/klami85/OpenUSBIO/main/manager/assets/applications.json";
const LIMIT: usize = 256 * 1024;

#[derive(Debug)]
pub(crate) struct Rule {
    pub id: String,
    pub name: String,
    pub app: App,
    pub default_paths: Vec<DefaultPath>,
    pub multiple_installations: bool,
    pub executables: Vec<String>,
    pub products: Vec<String>,
    pub parents: Vec<String>,
    pub sdk_dirs: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct DefaultPath {
    pub root: String,
    pub path: String,
}

pub(crate) struct ScanRoot {
    pub applications: Vec<String>,
    pub root: String,
    pub directory: String,
    pub prefixes: Vec<String>,
}

pub(crate) struct Catalog {
    revision: u64,
    pub rules: Vec<Rule>,
    pub scan_directories: Vec<String>,
    pub scan_roots: Vec<ScanRoot>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid application catalog")
}

fn string(value: &Value) -> io::Result<String> {
    let value = value.as_str().ok_or_else(invalid)?;
    if value.len() > 240 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(value.to_owned())
}

fn list(value: &Value) -> io::Result<Vec<String>> {
    let values = value.as_array().ok_or_else(invalid)?;
    if values.len() > 128 {
        return Err(invalid());
    }
    values.iter().map(string).collect()
}

fn directory(value: &str) -> bool {
    value.is_empty()
        || value.split(['/', '\\']).all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with(['.', ' '])
                && !part.contains([':', '*', '?', '"', '<', '>', '|'])
        })
}

fn executable(value: &str) -> bool {
    let Some(stem) = value.strip_suffix(".exe") else {
        return false;
    };
    let stem = stem.strip_suffix('*').unwrap_or(stem);
    !stem.is_empty() && !stem.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '[', ']'])
}

fn behavior(id: &str, kind: &str) -> io::Result<App> {
    Ok(match (id, kind) {
        ("PatchTool", "local") => App::PatchTool,
        ("Cta", "local") => App::Cta,
        ("I1Profiler", "xrite") => App::I1Profiler,
        ("I1Diagnostics", "xrite") => App::I1Diagnostics,
        ("Pantone", "xrite") => App::Pantone,
        ("EfiColorVerifier", "efi-verifier") => App::EfiColorVerifier,
        ("Fiery", "fiery") => App::Fiery,
        ("VersaWorks", "local") => App::VersaWorks,
        ("VersaWorksDual", "local") => App::VersaWorksDual,
        ("Onyx", "onyx") => App::Onyx,
        ("Flexi", "manual") => App::Flexi,
        ("Curve4", "local") => App::Curve4,
        ("ColorThink4", "local") => App::ColorThink4,
        ("ProfileMaker", "profilemaker") => App::ProfileMaker,
        (_, "local") => App::Generic,
        (_, "manual") => App::Flexi,
        (_, "xrite") => App::I1Profiler,
        (_, "fiery") => App::Fiery,
        (_, "efi-verifier") => App::EfiColorVerifier,
        _ => return Err(invalid()),
    })
}

impl Catalog {
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > LIMIT {
            return Err(invalid());
        }
        let value: Value = serde_json::from_slice(bytes).map_err(io::Error::other)?;
        if value["schema_version"].as_u64() != Some(1) {
            return Err(invalid());
        }
        let revision = value["revision"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or_else(invalid)?;
        let entries = value["applications"].as_array().ok_or_else(invalid)?;
        if entries.is_empty() || entries.len() > 128 {
            return Err(invalid());
        }
        let mut ids = BTreeSet::new();
        let mut rules = Vec::new();
        for entry in entries {
            let id = string(&entry["id"])?;
            let name = string(&entry["name"])?;
            let kind = string(&entry["kind"])?;
            let app = behavior(&id, &kind)?;
            let executables = list(&entry["executables"])?;
            let products = list(&entry["products"])?;
            let parents = list(&entry["parents"])?;
            let sdk_dirs = list(&entry["sdk_dirs"])?;
            let multiple_installations = match entry.get("multiple_installations") {
                Some(value) => value.as_bool().ok_or_else(invalid)?,
                None => false,
            };
            let mut default_paths = Vec::new();
            if let Some(paths) = entry.get("default_paths") {
                let paths = paths.as_array().ok_or_else(invalid)?;
                if paths.len() > 128 {
                    return Err(invalid());
                }
                for item in paths {
                    let root = string(&item["root"])?;
                    let path = string(&item["path"])?;
                    if !matches!(root.as_str(), "program-files" | "system-drive")
                        || !directory(&path)
                        || !path.to_ascii_lowercase().ends_with(".exe")
                    {
                        return Err(invalid());
                    }
                    default_paths.push(DefaultPath { root, path });
                }
            }
            if id.is_empty()
                || name.is_empty()
                || !ids.insert(id.clone())
                || executables.is_empty()
                || executables.iter().any(|s| !executable(s))
                || products.iter().any(String::is_empty)
                || parents
                    .iter()
                    .any(|s| s.is_empty() || !directory(s) || s.contains(['/', '\\']))
                || sdk_dirs.iter().any(|s| !directory(s))
                || (kind == "local" && sdk_dirs.is_empty())
            {
                return Err(invalid());
            }
            rules.push(Rule {
                id,
                name,
                default_paths,
                multiple_installations,
                app,
                executables,
                products,
                parents,
                sdk_dirs,
            });
        }
        let scan_directories = list(&value["scan_directories"])?;
        if scan_directories.is_empty() || scan_directories.iter().any(|s| !directory(s)) {
            return Err(invalid());
        }
        let mut scan_roots = Vec::new();
        let roots = value["scan_roots"].as_array().ok_or_else(invalid)?;
        if roots.len() > 128 {
            return Err(invalid());
        }
        for entry in roots {
            let root = string(&entry["root"])?;
            let dir = string(&entry["directory"])?;
            let prefixes = list(&entry["prefixes"])?;
            let applications = match entry.get("applications") {
                Some(value) => list(value)?,
                None => Vec::new(),
            };
            if applications.iter().any(|id| !ids.contains(id)) {
                return Err(invalid());
            }
            if !matches!(root.as_str(), "fixed-drive" | "app-data" | "program-files")
                || !directory(&dir)
                || (dir.is_empty() && prefixes.is_empty())
                || prefixes
                    .iter()
                    .any(|s| s.is_empty() || !directory(s) || s.contains(['/', '\\']))
            {
                return Err(invalid());
            }
            scan_roots.push(ScanRoot {
                applications,
                root,
                directory: dir,
                prefixes,
            });
        }
        let catalog = Self {
            revision,
            rules,
            scan_directories,
            scan_roots,
        };
        if catalog.hints().encode_utf16().count() > 24_000 {
            return Err(invalid());
        }
        Ok(catalog)
    }

    pub fn rule(&self, path: &Path) -> Option<&Rule> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        let stem = name.strip_suffix(".exe")?;
        self.rules.iter().find(|rule| {
            rule.executables.iter().any(|pattern| {
                if let Some(prefix) = pattern.strip_suffix("*.exe") {
                    stem.starts_with(prefix)
                } else {
                    name == *pattern
                }
            }) && (rule.parents.is_empty()
                || path.parent().is_some_and(|parent| {
                    parent.components().any(|part| {
                        let part = part.as_os_str().to_string_lossy().to_ascii_lowercase();
                        rule.parents
                            .iter()
                            .any(|prefix| part.starts_with(&prefix.to_ascii_lowercase()))
                    })
                }))
        })
    }

    pub fn hints(&self) -> String {
        self.hints_excluding(&BTreeSet::new())
    }

    pub fn hints_excluding(&self, resolved: &BTreeSet<String>) -> String {
        let rules = self.rules.iter().filter(|rule| !resolved.contains(&rule.id));
        serde_json::json!({
            "products": rules.clone().flat_map(|r| &r.products).collect::<Vec<_>>(),
            "executables": rules.flat_map(|r| &r.executables).collect::<Vec<_>>()
        })
        .to_string()
    }
}

fn read(path: &Path) -> io::Result<Catalog> {
    if fs::metadata(path)?.len() > LIMIT as u64 {
        return Err(invalid());
    }
    Catalog::parse(&fs::read(path)?)
}

fn cache() -> io::Result<std::path::PathBuf> {
    Ok(manager_data()?.join(FILE))
}

fn load() -> Catalog {
    let mut current = Catalog::parse(BUNDLED).expect("valid embedded application catalog");
    let paths = [
        std::env::current_exe().ok().map(|p| p.with_file_name(FILE)),
        cache().ok(),
    ];
    for path in paths.into_iter().flatten() {
        if let Ok(candidate) = read(&path) {
            if candidate.revision > current.revision {
                current = candidate;
            }
        }
    }
    current
}

fn state() -> &'static RwLock<Catalog> {
    static STATE: OnceLock<RwLock<Catalog>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(load()))
}

pub fn current() -> RwLockReadGuard<'static, Catalog> {
    state().read().expect("application catalog lock")
}

// Only called before a user-requested scan, never during an installation.
pub fn refresh() {
    let response = driver::windows_tool("curl.exe")
        .args([
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "3",
            "--max-time",
            "6",
            "--max-filesize",
            "262144",
            "--user-agent",
            "OpenUSBIO-Manager",
            URL,
        ])
        .output();
    let Ok(response) = response else { return };
    if !response.status.success() {
        return;
    }
    let Ok(candidate) = Catalog::parse(&response.stdout) else {
        return;
    };
    let mut current = state().write().expect("application catalog lock");
    if candidate.revision > current.revision {
        if let Ok(path) = cache() {
            if proxy::write_staged(&path, &response.stdout).is_ok() {
                *current = candidate;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_catalog_and_new_application() {
        let mut value: Value = serde_json::from_slice(BUNDLED).unwrap();
        value["applications"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id":"NewApp", "name":"New application", "kind":"local",
                "executables":["newapp.exe"], "products":["New application"],
                "parents":[], "sdk_dirs":["SDK/subfolder"]
            }));
        let catalog = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        let rule = catalog
            .rule(Path::new("C:/Program Files/NewApp/NewApp.exe"))
            .unwrap();
        assert_eq!(rule.app, App::Generic);
        assert_eq!(rule.sdk_dirs, ["SDK/subfolder"]);
        value["applications"][0]["sdk_dirs"] = serde_json::json!(["../other"]);
        assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    #[test]
    fn invalid_formats_rejected() {
        let mut value: Value = serde_json::from_slice(BUNDLED).unwrap();
        value["schema_version"] = 2.into();
        assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
        assert!(Catalog::parse(b"not json").is_err());
        assert!(!directory("C:/outside"));
        assert!(!directory("SDK/../outside"));
        let mut value: Value = serde_json::from_slice(BUNDLED).unwrap();
        value["applications"][0]["default_paths"] = serde_json::json!([
            {"root":"program-files","path":"../outside.exe"}
        ]);
        assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[test]
    fn resolved_rules_are_excluded_from_fallback_hints() {
        let catalog = Catalog::parse(BUNDLED).unwrap();
        let hints: Value = serde_json::from_str(&catalog.hints_excluding(
            &BTreeSet::from(["ProfileMaker".to_owned()])
        )).unwrap();
        assert!(!hints["executables"].as_array().unwrap().iter().any(|v| v == "measuretool.exe"));
        assert!(hints["executables"].as_array().unwrap().iter().any(|v| v == "cta.exe"));
    }
}
