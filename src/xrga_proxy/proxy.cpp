#include "../sdk_usbio.hpp"

#include "config.hpp"
#include "../sdk_discovery.hpp"
#include "discovery.hpp"

#include "live_transport.hpp"
#include <map>
struct Device;
using DeviceAction = int (*)(Device *);
using GetDevices = int (*)(Device ***, unsigned *);
constexpr int sdk_open_failure = 12; // Observed SDK result when opening transport fails.

bool sibling_path(wchar_t (&path)[32768], const wchar_t *name) {
    HMODULE proxy = nullptr;
    if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                            reinterpret_cast<PCWSTR>(sibling_path), &proxy))
        return false;
    const DWORD length = GetModuleFileNameW(proxy, path, static_cast<DWORD>(std::size(path)));
    if (!length || length == std::size(path))
        return false;
    auto *directory_end = std::wcsrchr(path, L'\\');
    if (!directory_end)
        return false;
    ++directory_end;
    return wcscpy_s(directory_end, std::size(path) - (directory_end - path), name) == 0;
}

HMODULE open_original() {
    wchar_t path[32768];
    const auto &config = settings();
    if (!config.valid || !sibling_path(path, config.original_library.empty() ? OPENUSBIO_ORIGINAL_SDK :
                                      config.original_library.c_str()))
        return nullptr;
    HMODULE sdk = LoadLibraryExW(path, nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
                                               LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    HMODULE proxy = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<PCWSTR>(open_original), &proxy);
    if (sdk && sdk == proxy) {
        FreeLibrary(sdk);
        return nullptr;
    }
    return sdk;
}

HMODULE original_module() { static const HMODULE sdk = open_original(); return sdk; }
FARPROC original_export(const char *name) {
    const auto sdk = original_module();
    return sdk ? GetProcAddress(sdk, name) : nullptr;
}

std::mutex lifecycle_gate;
std::map<Device*, std::pair<std::shared_ptr<xrga_transport::Session>, Backend>> sessions;
struct Lifecycle {
    explicit Lifecycle(std::shared_ptr<xrga_transport::Session> session) {
        xrga_transport::active_session = std::move(session);
        usbio_sdk::active_state = &xrga_transport::active_session->startup;
    }
    ~Lifecycle() {
        usbio_sdk::active_state = nullptr;
        xrga_transport::active_session.reset();
    }
};
thread_local bool native_device = false;
thread_local Backend opening_backend = Backend::automatic;
HANDLE WINAPI verified_create(LPCWSTR path, DWORD access, DWORD share, LPSECURITY_ATTRIBUTES sa,
                              DWORD disposition, DWORD flags, HANDLE tpl) {
    if (usbio_sdk::state().opening && path &&
        !_wcsnicmp(path, L"\\\\?\\usb#vid_0971&pid_2000#", std::size(L"\\\\?\\usb#vid_0971&pid_2000#") - 1)) {
        const auto actual = usbio_sdk::interface_backend(path);
        if (!accepts_backend(Backend::automatic, actual)) {
            native_device = true;
            usbio_sdk::state().opening = false;
        } else {
            opening_backend = actual;
            usbio_sdk::state().verified_open_path = path;
        }
    }
    auto file = usbio_sdk::create_file(path, access, share, sa, disposition, flags, tpl);
    usbio_sdk::state().verified_open_path = nullptr;
    return file;
}
bool initialize_hooks() {
    using namespace usbio_sdk;
    HookTransaction hooks(original_module());
    static auto original_discover_w = &SetupDiGetClassDevsW;
    static auto original_discover_a = &SetupDiGetClassDevsA;
    static auto original_enum = &SetupDiEnumDeviceInterfaces;
    static auto original_destroy = &SetupDiDestroyDeviceInfoList;
    return hooks.stage("SetupDiGetClassDevsW", configured_discovery, original_discover_w, "SETUPAPI.dll") &&
           hooks.stage("SetupDiGetClassDevsA", configured_discovery_ansi, original_discover_a, "SETUPAPI.dll") &&
           hooks.stage("SetupDiEnumDeviceInterfaces", configured_enum, original_enum, "SETUPAPI.dll") &&
           hooks.stage("SetupDiDestroyDeviceInfoList", configured_destroy, original_destroy, "SETUPAPI.dll") &&
           hooks.stage("GetProcAddress", configured_proc, original_get_proc_address) &&
           hooks.stage("DeviceIoControl", xrga_transport::device_io_control, original_ioctl) &&
           hooks.stage("CreateFileW", verified_create, original_create_file) &&
           hooks.stage("CloseHandle", xrga_transport::close_handle, original_close_handle) &&
           hooks.stage("ReadFile", xrga_transport::read_file, original_read_file) &&
           hooks.stage("WriteFile", xrga_transport::write_file, original_write_file) &&
           hooks.stage("GetOverlappedResult", xrga_transport::get_result, xrga_transport::original_get_result) &&
           hooks.stage("CancelIo", xrga_transport::cancel_io, xrga_transport::original_cancel_io) &&
           hooks.commit();
}

void prepare_open() {
    using namespace usbio_sdk;
    state().run_indicator_sequence = true;
    state().read_eeprom = true;
    state().bind_endpoints = true;
    state().set_pipe_parameters = true;
    state().get_configuration_info = true;
    state().transfer_startup_controls = true;
    state().duplicate_pipe_handle = true;
    state().emulate_unconfigure = true;
    state().verify_configuration = true;
    state().reply_device_parameters = true;
    state().accept_device_parameters = true;
    state().next_startup_control = 0;
    state().es1000_profile = false;
    state().eeprom_remaining = 0;
    state().indicator_pending = false;
}

bool ready_sdk() {
    static const bool ready = [] {
        const auto &c = settings();
        if (!c.valid)
            return false;
        usb_backend::initialize_proxy = [](HANDLE file, usb_backend::Handle* usb) -> BOOL {
            const bool libusb = opening_backend == Backend::libusb;
            if (libusb && !usb_backend::load_sibling_libusb(sibling_path, L"")) {
                OutputDebugStringA("OpenUSBIO: could not load the architecture-matched libusbK library beside the proxy\n");
                return FALSE;
            }
            return usb_backend::initialize(file, usb, libusb);
        };
        usbio_sdk::setupapi_module = LoadLibraryExW(L"setupapi.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        return usbio_sdk::setupapi_module && initialize_hooks();
    }();
    return ready;
}


extern "C" FARPROC resolve_original(const char *name) {
    return ready_sdk() ? original_export(name) : nullptr;
}

extern "C" int I1_GetDevices(Device ***devices, unsigned *count) {
    const auto enumerate = reinterpret_cast<GetDevices>(original_export("I1_GetDevices"));
    if (!enumerate || !ready_sdk())
        return sdk_open_failure;
    int status = enumerate(devices, count);
    {
        char line[128];
        snprintf(line, sizeof(line), "OpenUSBIO: enumeration status=%d count=%u\n", status,
                 (!status && count) ? *count : 0);
        OutputDebugStringA(line);
    }
    return status;
}

extern "C" int I1_OpenDevice(Device *device) {
    const auto open = original_export("I1_OpenDevice");
    static const bool ready = open && ready_sdk();
    if (!ready) return sdk_open_failure;
    std::lock_guard lock(lifecycle_gate);
    if (sessions.contains(device)) return sdk_open_failure;
    try {
        const auto session = std::make_shared<xrga_transport::Session>();
        const auto [entry, inserted] = sessions.emplace(device, std::make_pair(session, Backend::automatic));
        if (!inserted) return sdk_open_failure;
        Lifecycle scope(session);
        prepare_open();
        native_device = false;
        opening_backend = Backend::automatic;
        usbio_sdk::state().opening = true;
        const int result = reinterpret_cast<DeviceAction>(open)(device);
        usbio_sdk::state().opening = false;
        if (native_device || (!usbio_sdk::state().reported_device && opening_backend == Backend::automatic)) {
            sessions.erase(entry);
            return result;
        }
        if (result == 0 && xrga_transport::publish_channels()) {
            entry->second.second = opening_backend;
            return result;
        }
        if (result == 0) {
            const auto close = reinterpret_cast<DeviceAction>(original_export("I1_CloseDevice"));
            xrga_transport::stop_reads(session);
            usbio_sdk::state().closing = true;
            if (close) close(device);
            usbio_sdk::state().closing = false;
        }
        xrga_transport::discard_channels(session);
        sessions.erase(entry);
        return result ? result : sdk_open_failure;
    } catch (const std::bad_alloc&) {
        const auto entry = sessions.find(device);
        if (entry != sessions.end()) {
            xrga_transport::stop_reads(entry->second.first);
            xrga_transport::discard_channels(entry->second.first);
            sessions.erase(entry);
        }
        return sdk_open_failure;
    }
}

extern "C" int I1_CloseDevice(Device *device) {
    const auto close = reinterpret_cast<DeviceAction>(original_export("I1_CloseDevice"));
    if (!close) return sdk_open_failure;
    std::lock_guard lock(lifecycle_gate);
    auto entry = sessions.find(device);
    if (entry == sessions.end()) return close(device);
    const auto session = entry->second.first;
    Lifecycle scope(session);
    opening_backend = entry->second.second;
    xrga_transport::stop_reads(session);
    usbio_sdk::state().next_cleanup_control = 0;
    usbio_sdk::state().closing = true;
    const int result = close(device);
    usbio_sdk::state().closing = false;
    xrga_transport::discard_channels(session);
    sessions.erase(entry);
    return result;
}

extern "C" int I1_GetOption(Device *device, const char *key, char *output, unsigned *size) {
    using ReadOption = int (*)(Device *, const char *, char *, unsigned *);
    const auto get = reinterpret_cast<ReadOption>(original_export("I1_GetOption"));
    if (!get || !ready_sdk())
        return sdk_open_failure;
    return get(device, key, output, size);
}
