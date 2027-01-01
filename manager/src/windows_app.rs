use eframe::egui::ColorImage;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::process::Command;
use std::ptr::null_mut;
use winapi::shared::minwindef::DWORD;
use winapi::um::handleapi::{CloseHandle, INVALID_HANDLE_VALUE};
use winapi::um::processthreadsapi::OpenProcess;
use winapi::um::shellapi::{
    ExtractIconExW, SHGetFileInfoW, ShellExecuteW, SHFILEINFOW, SHGFI_ICON, SHGFI_USEFILEATTRIBUTES,
};
use winapi::um::tlhelp32::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use winapi::um::winbase::QueryFullProcessImageNameW;
use winapi::um::wingdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use winapi::um::winnt::{FILE_ATTRIBUTE_NORMAL, HANDLE, PROCESS_QUERY_LIMITED_INFORMATION};
use winapi::um::winuser::{DestroyIcon, DrawIconEx, SW_SHOWNORMAL};

const DI_NORMAL: u32 = 0x0003;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn is_running(path: &Path) -> io::Result<bool> {
    let executable = path.canonicalize()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // Toolhelp enumerates processes without opening them. We resolve only matching EXE names.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as DWORD;
        if Process32FirstW(snapshot.0, &mut entry) == 0 {
            return Err(io::Error::last_os_error());
        }
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(&name) {
                let process =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let process = Handle(process);
                    let mut buffer = vec![0u16; 32768];
                    let mut len = buffer.len() as DWORD;
                    if QueryFullProcessImageNameW(process.0, 0, buffer.as_mut_ptr(), &mut len) != 0
                    {
                        let running = std::path::PathBuf::from(std::ffi::OsString::from_wide(
                            &buffer[..len as usize],
                        ));
                        if running
                            .canonicalize()
                            .is_ok_and(|running| running == executable)
                        {
                            return Ok(true);
                        }
                    }
                }
            }
            if Process32NextW(snapshot.0, &mut entry) == 0 {
                break;
            }
        }
    }
    Ok(false)
}

pub fn launch(path: &Path, shortcut: Option<&Path>) -> io::Result<bool> {
    if is_running(path)? {
        return Ok(false);
    }
    if let Some(shortcut) = shortcut {
        let path: Vec<u16> = shortcut.as_os_str().encode_wide().chain([0]).collect();
        // The shell resolves the installed shortcut, including its arguments.
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                std::ptr::null(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            return Err(io::Error::other(format!(
                "Windows could not launch the shortcut ({})",
                result as isize
            )));
        }
        return Ok(true);
    }
    let path = std::path::absolute(path)?;
    let mut command = Command::new(&path);
    if let Some(directory) = path.parent() {
        command.current_dir(directory);
    }
    command.spawn()?;
    Ok(true)
}

pub fn open_parent(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "The file has no parent folder."))?;
    open_folder(directory)
}

pub fn open_folder(directory: &Path) -> io::Result<()> {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    Command::new(Path::new(&windows).join("explorer.exe"))
        .arg(directory)
        .spawn()?;
    Ok(())
}

pub fn icon(path: &Path) -> Option<ColorImage> {
    const SIZE: usize = 32;
    let path = crate::windows_path(path);
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // Shell icons are drawn on black and white to recover transparency for both
    // newer alpha icons and older icons stored as an XOR/AND mask.
    unsafe {
        let mut info: SHFILEINFOW = zeroed();
        let info_size = size_of::<SHFILEINFOW>() as DWORD;
        if SHGetFileInfoW(path.as_ptr(), 0, &mut info, info_size, SHGFI_ICON) == 0 || info.hIcon.is_null() {
            if !info.hIcon.is_null() { DestroyIcon(info.hIcon); }
            info.hIcon = null_mut();
            ExtractIconExW(path.as_ptr(), 0, &mut info.hIcon, null_mut(), 1);
        }
        if info.hIcon.is_null() {
            let generic: Vec<u16> = "application.exe".encode_utf16().chain([0]).collect();
            if SHGetFileInfoW(
                generic.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut info,
                info_size,
                SHGFI_ICON | SHGFI_USEFILEATTRIBUTES,
            ) == 0
            {
                return None;
            }
        }
        let result = if info.hIcon.is_null() {
            None
        } else {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                None
            } else {
                let mut bitmap: BITMAPINFO = zeroed();
                bitmap.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as DWORD;
                bitmap.bmiHeader.biWidth = SIZE as i32;
                bitmap.bmiHeader.biHeight = -(SIZE as i32);
                bitmap.bmiHeader.biPlanes = 1;
                bitmap.bmiHeader.biBitCount = 32;
                bitmap.bmiHeader.biCompression = BI_RGB;
                let mut bits = null_mut();
                let dib = CreateDIBSection(dc, &bitmap, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                let image = if dib.is_null() || bits.is_null() {
                    None
                } else {
                    let previous = SelectObject(dc, dib.cast());
                    let raw = std::slice::from_raw_parts_mut(bits.cast::<u8>(), SIZE * SIZE * 4);
                    let mut draw = |background| {
                        raw.fill(background);
                        let drawn = DrawIconEx(
                            dc,
                            0,
                            0,
                            info.hIcon,
                            SIZE as i32,
                            SIZE as i32,
                            0,
                            null_mut(),
                            DI_NORMAL,
                        ) != 0;
                        GdiFlush();
                        drawn.then(|| raw.to_vec())
                    };
                    let pixels = draw(0).zip(draw(255)).map(|(black, white)| {
                        let mut pixels = Vec::with_capacity(raw.len());
                        for (black, white) in black
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .zip(white.as_chunks::<4>().0)
                        {
                            let alpha = 255 - white[2].saturating_sub(black[2]);
                            pixels.extend([
                                black[2].min(alpha),
                                black[1].min(alpha),
                                black[0].min(alpha),
                                alpha,
                            ]);
                        }
                        ColorImage::from_rgba_premultiplied([SIZE, SIZE], &pixels)
                    });
                    SelectObject(dc, previous);
                    pixels
                };
                if !dib.is_null() {
                    DeleteObject(dib.cast());
                }
                DeleteDC(dc);
                image
            }
        };
        if !info.hIcon.is_null() {
            DestroyIcon(info.hIcon);
        }
        result
    }
}
