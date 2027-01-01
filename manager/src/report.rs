use crate::{instrument::Instrument, proxy, Installation};
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::null_mut;
use winapi::um::winnt::OSVERSIONINFOW;
use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(version: *mut OSVERSIONINFOW) -> i32;
}

pub struct Report {
    pub works: bool,
    pub description: String,
    name: String,
    version: String,
    proxy_version: String,
    windows: String,
    devices: String,
}

impl Report {
    pub fn new(app: &Installation, target: Option<&Path>, instruments: &[Instrument]) -> Self {
        Self {
            works: true,
            description: String::new(),
            name: app.name.clone(),
            version: if app.candidate.version.is_empty() {
                proxy::file_version(&app.candidate.executable)
                    .unwrap_or_else(|| "Unknown".to_owned())
            } else {
                app.candidate.version.clone()
            },
            proxy_version: target
                .and_then(proxy::installed)
                .map_or_else(|| "Not detected".to_owned(), |proxy| proxy.version),
            windows: windows_version(),
            devices: instruments
                .iter()
                .map(|instrument| {
                    format!(
                        "{} · {} {}",
                        instrument.name, instrument.service, instrument.driver_version
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    pub fn url(&self) -> String {
        let label = if self.works { "compatibility" } else { "bug" };
        let title = format!(
            "[{}] {}",
            if self.works { "Works" } else { "Problem" },
            self.name
        );
        let notes = self
            .description
            .lines()
            .filter(|line| {
                let lower = line.to_ascii_lowercase();
                !lower.contains(":\\")
                    && !lower.contains("\\\\")
                    && !lower.contains("/users/")
                    && !lower.contains("serial number")
                    && !lower.contains("activation key")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!(
            "Application: {} {}\nOpenUSBIO Proxy: {}\nWindows: {}\nInstrument and active driver: {}\n\nResult:\n{}",
            self.name, self.version, self.proxy_version, self.windows,
            if self.devices.is_empty() { "Not verified" } else { &self.devices },
            notes.chars().take(1000).collect::<String>()
        );
        format!(
            "https://github.com/klami85/OpenUSBIO/issues/new?labels={label}&title={}&body={}",
            encode(&title),
            encode(&body)
        )
    }
}

fn encode(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn windows_version() -> String {
    let registry: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"
        .encode_utf16()
        .chain([0])
        .collect();
    let update: Vec<u16> = "UBR".encode_utf16().chain([0]).collect();
    let mut revision = 0u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        let mut version: OSVERSIONINFOW = zeroed();
        version.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        if RtlGetVersion(&mut version) < 0 {
            return "Unknown".to_owned();
        }
        let build = format!(
            "{}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        );
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            registry.as_ptr(),
            update.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut revision as *mut u32).cast(),
            &mut size,
        ) == 0
        {
            format!("{build}.{revision}")
        } else {
            build
        }
    }
}
