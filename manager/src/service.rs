use crate::SharedSdk;
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use winapi::shared::winerror::{ERROR_ACCESS_DENIED, WAIT_TIMEOUT};
use winapi::um::handleapi::CloseHandle;
use winapi::um::processthreadsapi::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, TerminateProcess,
};
use winapi::um::securitybaseapi::AdjustTokenPrivileges;
use winapi::um::synchapi::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use winapi::um::winbase::{LookupPrivilegeValueW, WAIT_ABANDONED, WAIT_OBJECT_0};
use winapi::um::winnt::{
    HANDLE, PROCESS_TERMINATE, SERVICE_WIN32_OWN_PROCESS, SE_PRIVILEGE_ENABLED, SYNCHRONIZE,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
use winapi::um::winsvc::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
    QueryServiceStatusEx, StartServiceW, SC_HANDLE, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO,
    SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED,
    SERVICE_STOP_PENDING,
};

const WAIT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct RestartRequired(String);

impl std::fmt::Display for RestartRequired {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}\n{}", crate::i18n::t("Proxy changes were saved. Restart the measurement service manually or restart Windows."), self.0)
    }
}

impl std::error::Error for RestartRequired {}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn configured_sdk(sdk: SharedSdk) -> io::Result<Option<PathBuf>> {
    let key = wide(&format!(
        r"SYSTEM\CurrentControlSet\Services\{}",
        sdk.service_name()
    ));
    let value = wide("ImagePath");
    let mut buffer = vec![0u16; 32_768];
    let mut bytes = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match result {
        0 => {
            buffer.truncate((bytes as usize / 2).saturating_sub(1));
            let command = String::from_utf16_lossy(&buffer);
            Ok(configured_sdk_from_command(sdk, &command))
        }
        2 | 3 => Ok(None),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

fn configured_sdk_from_command(sdk: SharedSdk, command: &str) -> Option<PathBuf> {
    let command = command.trim_start();
    let executable = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split_once('"')?.0
    } else {
        let lower = command.to_ascii_lowercase();
        let end = lower.match_indices(".exe").find_map(|(start, extension)| {
            let end = start + extension.len();
            let rest = &lower[end..];
            (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(end)
        })?;
        &command[..end]
    };
    let path = Path::new(executable);
    path.is_absolute().then(|| sdk.service_sdk(path)).flatten()
}

fn directory_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

struct OperationLock(HANDLE);

impl OperationLock {
    fn acquire() -> io::Result<Self> {
        let name = wide(r"Local\OpenUSBIO-MeasurementServices");
        let handle = unsafe { CreateMutexW(null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = unsafe { WaitForSingleObject(handle, WAIT.as_millis() as u32) };
        if matches!(result, WAIT_OBJECT_0 | WAIT_ABANDONED) {
            Ok(Self(handle))
        } else {
            unsafe { CloseHandle(handle) };
            Err(io::Error::other(
                "Another OpenUSBIO operation is using the measurement services.",
            ))
        }
    }
}

impl Drop for OperationLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

struct ServiceHandle(SC_HANDLE);

impl ServiceHandle {
    fn open(sdk: SharedSdk, access: u32) -> io::Result<Self> {
        let manager = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) };
        if manager.is_null() {
            return Err(io::Error::last_os_error());
        }
        let manager = Self(manager);
        let name = wide(sdk.service_name());
        let service = unsafe { OpenServiceW(manager.0, name.as_ptr(), access) };
        if service.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(service))
    }

    fn state(&self) -> io::Result<u32> {
        let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { QueryServiceStatus(self.0, &mut status) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(status.dwCurrentState)
    }

    fn own_process_id(&self) -> io::Result<Option<u32>> {
        let mut status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
        let mut bytes = 0;
        if unsafe {
            QueryServiceStatusEx(
                self.0,
                SC_STATUS_PROCESS_INFO,
                (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
                std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut bytes,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if status.dwCurrentState == SERVICE_STOPPED || status.dwProcessId == 0 {
            return Ok(None);
        }
        if status.dwServiceType & SERVICE_WIN32_OWN_PROCESS == 0 {
            return Err(io::Error::other(
                "XRDD does not have a dedicated service process.",
            ));
        }
        Ok(Some(status.dwProcessId))
    }

    fn settled_state(&self) -> io::Result<u32> {
        let start = Instant::now();
        loop {
            let state = self.state()?;
            if !matches!(state, SERVICE_START_PENDING | SERVICE_STOP_PENDING) {
                return Ok(state);
            }
            if start.elapsed() >= WAIT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The service did not finish starting or stopping.",
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn stop(&self) -> io::Result<()> {
        let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { ControlService(self.0, SERVICE_CONTROL_STOP, &mut status) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn restart(&self) -> io::Result<()> {
        if self.settled_state()? == SERVICE_RUNNING {
            return Ok(());
        }
        if unsafe { StartServiceW(self.0, 0, null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if self.settled_state()? != SERVICE_RUNNING {
            return Err(io::Error::other(
                "The service did not reach the running state.",
            ));
        }
        Ok(())
    }
}

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn open_for_termination(pid: u32) -> io::Result<Handle> {
    let process = unsafe { OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(Handle(process))
}

fn open_xrdd_process(pid: u32) -> io::Result<Handle> {
    let error = match open_for_termination(pid) {
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => error,
        result => return result,
    };

    // Administrator tokens can hold SeDebugPrivilege with the privilege disabled.
    // Enable it only while opening the SCM-identified XRDD process handle.
    let mut token = null_mut();
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    } == 0
    {
        return Err(error);
    }
    let token = Handle(token);
    let mut requested: TOKEN_PRIVILEGES = unsafe { std::mem::zeroed() };
    let debug = wide("SeDebugPrivilege");
    if unsafe { LookupPrivilegeValueW(null(), debug.as_ptr(), &mut requested.Privileges[0].Luid) }
        == 0
    {
        return Err(error);
    }
    requested.PrivilegeCount = 1;
    requested.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    let mut previous: TOKEN_PRIVILEGES = unsafe { std::mem::zeroed() };
    let mut bytes = 0;
    if unsafe {
        AdjustTokenPrivileges(
            token.0,
            0,
            &mut requested,
            std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
            &mut previous,
            &mut bytes,
        )
    } == 0
        || io::Error::last_os_error().raw_os_error() != Some(0)
    {
        return Err(error);
    }
    let process = open_for_termination(pid);
    if unsafe { AdjustTokenPrivileges(token.0, 0, &mut previous, 0, null_mut(), null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    process
}

fn terminate_and_wait(process: &Handle) -> io::Result<()> {
    if unsafe { TerminateProcess(process.0, 1) } == 0 {
        let error = io::Error::last_os_error();
        if unsafe { WaitForSingleObject(process.0, 0) } != WAIT_OBJECT_0 {
            return Err(error);
        }
    }
    match unsafe { WaitForSingleObject(process.0, WAIT.as_millis() as u32) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "The measurement process did not exit.",
        )),
        _ => Err(io::Error::last_os_error()),
    }
}

pub fn terminate_xrdd_for(target: &Path) -> io::Result<()> {
    let Some(directory) = configured_sdk(SharedSdk::XRite)? else {
        return Ok(());
    };
    let Some(parent) = target.parent() else {
        return Ok(());
    };
    if !directory_key(parent)
        .as_os_str()
        .eq_ignore_ascii_case(directory_key(&directory).as_os_str())
    {
        return Ok(());
    }
    let service = ServiceHandle::open(SharedSdk::XRite, SERVICE_QUERY_STATUS)?;
    let Some(pid) = service.own_process_id()? else {
        return Ok(());
    };
    let process = open_xrdd_process(pid)?;
    if service.own_process_id()? != Some(pid) {
        return Err(io::Error::other(
            "XRDD changed processes. Retry the proxy operation.",
        ));
    }
    terminate_and_wait(&process)
}

fn legacy_process(path: &Path, directory: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case("ES1000Server.exe") || name.eq_ignore_ascii_case("ES1000Service.exe")
    }) && path.parent().is_some_and(|parent| {
        directory_key(parent).as_os_str().eq_ignore_ascii_case(directory.as_os_str())
    })
}

fn close_legacy_processes(directory: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStringExt;
    use winapi::um::tlhelp32::*;
    use winapi::um::winbase::QueryFullProcessImageNameW;
    use winapi::um::winnt::PROCESS_QUERY_LIMITED_INFORMATION;
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == winapi::um::handleapi::INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = std::ffi::OsString::from_wide(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case("ES1000Server.exe") || name.eq_ignore_ascii_case("ES1000Service.exe") {
                let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE, 0, entry.th32ProcessID);
                if raw.is_null() {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(87) { return Err(err); }
                } else {
                    let process = Handle(raw);
                    let mut image = vec![0u16; 32768];
                    let mut size = image.len() as u32;
                    if QueryFullProcessImageNameW(process.0, 0, image.as_mut_ptr(), &mut size) == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    let path = PathBuf::from(std::ffi::OsString::from_wide(&image[..size as usize]));
                    if legacy_process(&path, directory) {
                        terminate_and_wait(&process)?;
                    }
                }
            }
            more = Process32NextW(snapshot.0, &mut entry);
        }
    }
    Ok(())
}

pub fn with_sdk_access<'a, T>(
    targets: impl Iterator<Item = &'a Path>,
    apply: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let directories: Vec<_> = targets
        .filter_map(Path::parent)
        .map(directory_key)
        .collect();
    let mut affected = Vec::new();
    for sdk in [SharedSdk::XRite, SharedSdk::Efi] {
        if let Some(path) = configured_sdk(sdk)? {
            let directory = directory_key(&path);
            if directories.iter().any(|target| {
                target
                    .as_os_str()
                    .eq_ignore_ascii_case(directory.as_os_str())
            }) {
                affected.push((sdk, directory));
            }
        }
    }
    let configured = configured_sdk(SharedSdk::EfiLegacy)?.map(|p| directory_key(&p));
    for dir in &directories {
        if dir.ends_with(SharedSdk::EfiLegacy.relative_directory())
            || configured.as_ref().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(dir.as_os_str()))
        {
            affected.push((SharedSdk::EfiLegacy, dir.clone()));
            break;
        }
    }
    if affected.is_empty() {
        return apply();
    }

    let _lock = OperationLock::acquire()?;
    let mut stopped = Vec::new();
    let result = (|| {
        for (sdk, directory) in &affected {
            let sdk = *sdk;
            if sdk == SharedSdk::EfiLegacy {
                close_legacy_processes(directory)?;
                continue;
            }
            if sdk == SharedSdk::XRite {
                continue;
            }
            let query = ServiceHandle::open(sdk, SERVICE_QUERY_STATUS)?;
            match query.settled_state()? {
                SERVICE_STOPPED => continue,
                SERVICE_RUNNING => {}
                _ => {
                    return Err(io::Error::other(format!(
                        "{} is in an unexpected state.",
                        sdk.service_name()
                    )))
                }
            }
            let service =
                ServiceHandle::open(sdk, SERVICE_QUERY_STATUS | SERVICE_STOP | SERVICE_START)?;
            service.stop()?;
            stopped.push((sdk, service));
            if stopped.last().unwrap().1.settled_state()? != SERVICE_STOPPED {
                return Err(io::Error::other(format!(
                    "{} did not stop.",
                    sdk.service_name()
                )));
            }
        }
        if let Some((_, directory)) = affected.iter().find(|(sdk, _)| *sdk == SharedSdk::Efi) {
            if let Some(parent) = directory.parent() {
                let server = parent.join("EFIMeasurementServer.exe");
                if server.is_file() && crate::windows_app::is_running(&server)? {
                    return Err(io::Error::other(crate::i18n::t(
                        "Close EFIMeasurementServer.exe in your Windows session, then retry. Closing Fiery or stopping its Windows service may leave this process running.",
                    )));
                }
            }
        }
        apply()
    })();

    let errors: Vec<_> = stopped
        .into_iter()
        .rev()
        .filter_map(|(sdk, service)| {
            service
                .restart()
                .err()
                .map(|error| format!("{} · {error}", sdk.service_name()))
        })
        .collect();
    if errors.is_empty() {
        return result;
    }
    let details = errors.join("\n");
    match result {
        Ok(_) => Err(io::Error::other(RestartRequired(details))),
        Err(error) => Err(io::Error::other(format!(
            "{error}\n\n{}\n{details}",
            crate::i18n::t("Restart the measurement service manually or restart Windows.")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_process_requires_both_name_and_directory() {
        let dir = directory_key(Path::new(r"C:\Test\EFI"));
        assert!(legacy_process(&dir.join("ES1000Server.exe"), &dir));
        assert!(legacy_process(&dir.join("ES1000Service.exe"), &dir));
        assert!(!legacy_process(&dir.join("Other.exe"), &dir));
        assert!(!legacy_process(&dir.join("other/ES1000Server.exe"), &dir));
    }

    #[test]
    fn resolves_only_the_sdk_directories_of_the_configured_services() {
        assert_eq!(
            configured_sdk_from_command(
                SharedSdk::XRite,
                r#""D:\X-Rite\Devices\Services\xrdd.exe" -service"#
            ),
            Some(PathBuf::from(r"D:\X-Rite\Devices\i1pro"))
        );
        assert_eq!(
            configured_sdk_from_command(
                SharedSdk::Efi,
                r"D:\EFI Measurement Service\EFIMeasurementServer.exe /service"
            ),
            Some(PathBuf::from(r"D:\EFI Measurement Service\i1ProSDK"))
        );
        assert!(configured_sdk_from_command(SharedSdk::XRite, "xrdd.exe").is_none());
    }

    #[test]
    fn waits_for_a_terminated_process_to_exit() -> io::Result<()> {
        use std::process::{Command, Stdio};
        let mut child = Command::new("cmd.exe")
            .args(["/D", "/C", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let result =
            open_for_termination(child.id()).and_then(|process| terminate_and_wait(&process));
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        assert_eq!(status.code(), Some(1));
        Ok(())
    }
}
