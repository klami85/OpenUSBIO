use crate::proxy::Backend;
use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use winapi::shared::cfg::{DN_HAS_PROBLEM, DN_STARTED};
use winapi::shared::devpkey::DEVPKEY_Device_DriverVersion;
use winapi::shared::guiddef::GUID;
use winapi::shared::usbiodef::GUID_DEVINTERFACE_USB_DEVICE;
use winapi::um::cfgmgr32::{
    CM_Get_DevNode_Status, CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_FILTER, CR_BUFFER_SMALL, CR_SUCCESS,
    CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, HCMNOTIFICATION, PCM_NOTIFY_EVENT_DATA,
};
use winapi::um::handleapi::INVALID_HANDLE_VALUE;
use winapi::um::setupapi::*;

pub struct Instrument {
    pub name: String,
    pub service: String,
    pub driver_version: String,
    pub started: bool,
    pub problem: Option<u32>,
    pub xrite_interface: Option<bool>,
}

impl Instrument {
    pub fn ready(&self) -> bool {
        self.started && service_matches(&self.service, Backend::Auto)
    }

    pub fn driver_label(&self) -> String {
        let name = match self.service.as_str() {
            service if service.eq_ignore_ascii_case("libusb0") => "libusb-win32 (libusb0)",
            service if service.eq_ignore_ascii_case("WinUSB") => "Microsoft WinUSB",
            "" => crate::i18n::t("Missing"),
            other => other,
        };
        let label = format!("{name} {}", self.driver_version);
        match self.problem {
            Some(code) => format!(
                "{} · {} {code}",
                label.trim_end(),
                crate::i18n::t("Windows device error")
            ),
            None => label.trim_end().to_owned(),
        }
    }
}

struct WatchContext {
    changed: AtomicBool,
    ui: eframe::egui::Context,
}

pub struct Watch {
    registration: HCMNOTIFICATION,
    context: *mut WatchContext,
}

type Callback = unsafe extern "system" fn(
    HCMNOTIFICATION,
    *mut std::ffi::c_void,
    CM_NOTIFY_ACTION,
    PCM_NOTIFY_EVENT_DATA,
    u32,
) -> u32;

#[link(name = "cfgmgr32")]
unsafe extern "system" {
    fn CM_Register_Notification(
        filter: *mut CM_NOTIFY_FILTER,
        context: *mut std::ffi::c_void,
        callback: Callback,
        registration: *mut HCMNOTIFICATION,
    ) -> u32;
    fn CM_Unregister_Notification(registration: HCMNOTIFICATION) -> u32;
}

unsafe extern "system" fn device_changed(
    _: HCMNOTIFICATION,
    context: *mut std::ffi::c_void,
    action: CM_NOTIFY_ACTION,
    _: PCM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    if matches!(
        action,
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
    ) {
        let context = unsafe { &*context.cast::<WatchContext>() };
        context.changed.store(true, Ordering::Release);
        context.ui.request_repaint();
    }
    0
}

impl Watch {
    pub fn new(ui: &eframe::egui::Context) -> Option<Self> {
        let context = Box::into_raw(Box::new(WatchContext {
            changed: AtomicBool::new(false),
            ui: ui.clone(),
        }));
        let mut registration = null_mut();
        unsafe {
            let mut filter: CM_NOTIFY_FILTER = zeroed();
            filter.cbSize = size_of::<CM_NOTIFY_FILTER>() as u32;
            filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
            filter.u.DeviceInterface_mut().ClassGuid = GUID_DEVINTERFACE_USB_DEVICE;
            if CM_Register_Notification(
                &mut filter,
                context.cast(),
                device_changed,
                &mut registration,
            ) != 0
            {
                drop(Box::from_raw(context));
                return None;
            }
        }
        Some(Self {
            registration,
            context,
        })
    }

    pub fn changed(&self) -> bool {
        unsafe { (*self.context).changed.swap(false, Ordering::AcqRel) }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            if CM_Unregister_Notification(self.registration) == 0 {
                drop(Box::from_raw(self.context));
            }
        }
    }
}

pub fn connected() -> io::Result<Vec<Instrument>> {
    unsafe {
        let devices =
            SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if devices == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut result = Vec::new();
        let mut device: SP_DEVINFO_DATA = zeroed();
        device.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        let mut index = 0;
        while SetupDiEnumDeviceInfo(devices, index, &mut device) != 0 {
            index += 1;
            let mut id = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(
                devices,
                &mut device,
                id.as_mut_ptr(),
                id.len() as u32,
                null_mut(),
            ) == 0
                || !decode(&id)
                    .to_ascii_uppercase()
                    .starts_with("USB\\VID_0971&PID_2000\\")
            {
                continue;
            }
            let mut property = |key| {
                let mut value = [0u16; 512];
                if SetupDiGetDeviceRegistryPropertyW(
                    devices,
                    &mut device,
                    key,
                    null_mut(),
                    value.as_mut_ptr().cast(),
                    size_of::<[u16; 512]>() as u32,
                    null_mut(),
                ) == 0
                {
                    return String::new();
                }
                decode(&value)
            };
            let name = property(SPDRP_FRIENDLYNAME);
            let name = if name.is_empty() {
                property(SPDRP_DEVICEDESC)
            } else {
                name
            };
            let service = property(SPDRP_SERVICE);
            let mut version = [0u16; 64];
            let mut property_type = 0;
            let driver_version = if SetupDiGetDevicePropertyW(
                devices,
                &mut device,
                &DEVPKEY_Device_DriverVersion,
                &mut property_type,
                version.as_mut_ptr().cast(),
                size_of::<[u16; 64]>() as u32,
                null_mut(),
                0,
            ) != 0
            {
                decode(&version)
            } else {
                String::new()
            };
            let (mut flags, mut problem) = (0, 0);
            let status_available =
                CM_Get_DevNode_Status(&mut flags, &mut problem, device.DevInst, 0) == 0;
            result.push(Instrument {
                name,
                service,
                driver_version,
                started: status_available && flags & DN_STARTED != 0 && flags & DN_HAS_PROBLEM == 0,
                problem: (status_available && flags & DN_HAS_PROBLEM != 0).then_some(problem),
                xrite_interface: xrite_interface_present(&mut id),
            });
        }
        SetupDiDestroyDeviceInfoList(devices);
        Ok(result)
    }
}

fn xrite_interface_present(id: &mut [u16]) -> Option<bool> {
    let mut guid = GUID {
        Data1: 0x989d6515,
        Data2: 0xe122,
        Data3: 0x4442,
        Data4: [0xa3, 0x57, 0x75, 0x14, 0x57, 0xf1, 0x02, 0xa5],
    };
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    for _ in 0..3 {
        let mut length = 0;
        // The instance ID was filled by SetupDiGetDeviceInstanceIdW and is NUL-terminated.
        unsafe {
            if CM_Get_Device_Interface_List_SizeW(&mut length, &mut guid, id.as_mut_ptr(), flags)
                != CR_SUCCESS
            {
                return None;
            }
            let mut list = vec![0; length as usize];
            match CM_Get_Device_Interface_ListW(
                &mut guid,
                id.as_mut_ptr(),
                list.as_mut_ptr(),
                length,
                flags,
            ) {
                CR_SUCCESS => return Some(list.first().is_some_and(|unit| *unit != 0)),
                CR_BUFFER_SMALL => continue,
                _ => return None,
            }
        }
    }
    None
}

fn decode(value: &[u16]) -> String {
    let length = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..length])
}

pub fn service_matches(service: &str, backend: Backend) -> bool {
    match backend {
        Backend::Auto => {
            service_matches(service, Backend::WinUsb) || service_matches(service, Backend::LibUsb)
        }
        Backend::WinUsb => service.eq_ignore_ascii_case("WinUSB"),
        Backend::LibUsb => service.eq_ignore_ascii_case("libusb0"),
    }
}
