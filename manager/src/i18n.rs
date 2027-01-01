use crate::{manager_data, proxy};
use std::collections::BTreeMap;
use std::io;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    OnceLock,
};

static POLISH: AtomicBool = AtomicBool::new(false);
static TRANSLATIONS: OnceLock<(BTreeMap<String, String>, BTreeMap<String, String>)> =
    OnceLock::new();

fn load(name: &str, built_in: &str) -> BTreeMap<String, String> {
    let read = std::env::current_exe().ok().and_then(|path| {
        std::fs::read_to_string(path.with_file_name("translations").join(name)).ok()
    });
    read.as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_else(|| serde_json::from_str(built_in).unwrap_or_default())
}

pub fn initialize() {
    let polish = manager_data()
        .ok()
        .and_then(|path| std::fs::read_to_string(path.join("language.txt")).ok())
        .is_some_and(|language| language.trim() == "pl");
    POLISH.store(polish, Ordering::Relaxed);
}

pub fn is_polish() -> bool {
    POLISH.load(Ordering::Relaxed)
}

pub fn set_polish(polish: bool) -> io::Result<()> {
    proxy::write_staged(
        &manager_data()?.join("language.txt"),
        if polish { b"pl\n" } else { b"en\n" },
    )?;
    POLISH.store(polish, Ordering::Relaxed);
    Ok(())
}

pub fn t(key: &str) -> &str {
    let (english, polish) = TRANSLATIONS.get_or_init(|| {
        (
            load("en.json", include_str!("../translations/en.json")),
            load("pl.json", include_str!("../translations/pl.json")),
        )
    });
    if is_polish() {
        if let Some(value) = polish.get(key) {
            return value;
        }
    }
    english.get(key).map_or(key, String::as_str)
}
