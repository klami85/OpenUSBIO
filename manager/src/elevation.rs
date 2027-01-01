use crate::manager_data;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winapi::um::handleapi::CloseHandle;
use winapi::um::processthreadsapi::GetExitCodeProcess;
use winapi::um::shellapi::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use winapi::um::synchapi::WaitForSingleObject;
use winapi::um::winbase::{INFINITE, WAIT_OBJECT_0};
use winapi::um::winuser::{SW_HIDE, SW_SHOWNORMAL};

pub fn configure_xrite_interface() -> io::Result<u32> {
    let exe: Vec<u16> = std::env::current_exe()?.as_os_str().encode_wide().chain([0]).collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain([0]).collect();
    let args: Vec<u16> = "--configure-xrite-interface".encode_utf16().chain([0]).collect();
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.hProcess.is_null() {
            return Err(io::Error::other("Windows did not return the administrator process."));
        }
        let mut code = 0;
        let result = if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code) != 0
        {
            Ok(code)
        } else {
            Err(io::Error::last_os_error())
        };
        CloseHandle(info.hProcess);
        result
    }
}

pub fn handoff(key: &str, confirmed: bool, reset_settings: bool, entries: &[(PathBuf, Option<PathBuf>)], hide: Option<&std::path::Path>) -> io::Result<()> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let directory = manager_data()?.join("handoff");
    std::fs::create_dir_all(&directory)?;
    let acknowledgement = directory.join(format!(
        "{}-{}.ack",
        std::process::id(),
        timestamp.as_nanos()
    ));
    let exe = std::env::current_exe()?;
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain([0]).collect();
    let args = [
        "--elevated-operation",
        key,
        if confirmed { "sdk-confirmed" } else { "verified" },
        if reset_settings { "reset" } else { "keep" },
    ]
    .join(" ");
    let mut args: Vec<u16> = args.encode_utf16().collect();
    let files = [Some(acknowledgement.as_path()), hide].into_iter().chain(
        entries
            .iter()
            .flat_map(|(target, payload)| [Some(target.as_path()), payload.as_deref()]),
    );
    for path in files {
        args.extend([b' ' as u16, b'"' as u16]);
        if let Some(path) = path {
            // These are Windows file paths: quotes are invalid and none names a directory.
            args.extend(path.as_os_str().encode_wide());
        }
        args.push(b'"' as u16);
    }
    args.push(0);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(12) {
            if acknowledgement.is_file() {
                let _ = std::fs::remove_file(&acknowledgement);
                if !info.hProcess.is_null() {
                    CloseHandle(info.hProcess);
                }
                return Ok(());
            }
            if !info.hProcess.is_null() && WaitForSingleObject(info.hProcess, 100) == WAIT_OBJECT_0
            {
                break;
            }
            if info.hProcess.is_null() {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if !info.hProcess.is_null() {
            CloseHandle(info.hProcess);
        }
    }
    Err(io::Error::other(
        "The administrator instance did not acknowledge the operation.",
    ))
}
