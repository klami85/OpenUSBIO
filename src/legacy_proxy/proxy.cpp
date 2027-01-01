#include "../sdk_usbio.hpp"
#include "../xrga_proxy/config.hpp"
#include "../sdk_discovery.hpp"
#include "../xrga_proxy/discovery.hpp"
#include "transport.hpp"

bool sibling_path(wchar_t (&path)[32768], const wchar_t* name) {
    HMODULE proxy = nullptr;
    if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                            reinterpret_cast<PCWSTR>(sibling_path), &proxy))
        return false;
    const DWORD length = GetModuleFileNameW(proxy, path, static_cast<DWORD>(std::size(path)));
    if (!length || length == std::size(path)) return false;
    auto* directory_end = std::wcsrchr(path, L'\\');
    if (!directory_end) return false;
    ++directory_end;
    return wcscpy_s(directory_end, std::size(path) - (directory_end - path), name) == 0;
}

namespace {
constexpr DWORD local_search = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
constexpr const char* export_names[]{
#include "export_names.inc"
};

HDEVINFO WINAPI discover_ansi(const GUID* guid, PCSTR enumerator, HWND parent, DWORD flags) {
    if (guid && IsEqualGUID(*guid, usbio_sdk::legacy_guid) && !enumerator &&
        flags == (DIGCF_PRESENT | DIGCF_DEVICEINTERFACE))
        return usbio_sdk::configured_discovery(guid, nullptr, parent, flags);
    return SetupDiGetClassDevsA(guid, enumerator, parent, flags);
}

FARPROC WINAPI get_proc_address(HMODULE module, LPCSTR name) {
    if (module == usbio_sdk::setupapi_module && !IS_INTRESOURCE(name) &&
        !std::strcmp(name, "SetupDiGetClassDevsA"))
        return reinterpret_cast<FARPROC>(discover_ansi);
    return usbio_sdk::configured_proc(module, name);
}

HMODULE initialize() {
    const auto& config = settings();
    wchar_t path[32768];
    if (!config.valid) return nullptr;
    const auto default_original = sizeof(void*) == 8 ? L"OpenUSBIO_legacy_original64.dll" : L"OpenUSBIO_legacy_original32.dll";
    if (!sibling_path(path, config.original_library.empty() ? default_original :
                      config.original_library.c_str()))
        return nullptr;
    usbio_sdk::setupapi_module = LoadLibraryExW(L"setupapi.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    auto sdk = LoadLibraryExW(path, nullptr, local_search);
    if (!sdk || !usbio_sdk::setupapi_module) return nullptr;
    HMODULE proxy = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<PCWSTR>(initialize), &proxy);
    if (sdk == proxy) { FreeLibrary(sdk); return nullptr; }
    usbio_sdk::HookTransaction hooks(sdk);
    static auto original_discover_w = &SetupDiGetClassDevsW;
    static auto original_discover_a = &SetupDiGetClassDevsA;
    static auto original_enum = &SetupDiEnumDeviceInterfaces;
    static auto original_destroy = &SetupDiDestroyDeviceInfoList;
    if (!hooks.stage("SetupDiGetClassDevsW", usbio_sdk::configured_discovery, original_discover_w, "SETUPAPI.dll") ||
        !hooks.stage("SetupDiGetClassDevsA", discover_ansi, original_discover_a, "SETUPAPI.dll") ||
        !hooks.stage("SetupDiEnumDeviceInterfaces", usbio_sdk::configured_enum, original_enum, "SETUPAPI.dll") ||
        !hooks.stage("SetupDiDestroyDeviceInfoList", usbio_sdk::configured_destroy, original_destroy, "SETUPAPI.dll") ||
        !hooks.stage("CreateFileA", legacy_transport::create, legacy_transport::original_create) ||
        !hooks.stage("DeviceIoControl", legacy_transport::ioctl, usbio_sdk::original_ioctl) ||
        !hooks.stage("CloseHandle", legacy_transport::close, usbio_sdk::original_close_handle) ||
        !hooks.stage("ReadFile", legacy_transport::read, usbio_sdk::original_read_file) ||
        !hooks.stage("WriteFile", legacy_transport::write, usbio_sdk::original_write_file) ||
        !hooks.stage("GetOverlappedResult", legacy_transport::result, legacy_transport::original_result) ||
        !hooks.stage("CancelIo", legacy_transport::cancel, legacy_transport::original_cancel) ||
        !hooks.stage("GetProcAddress", get_proc_address, usbio_sdk::original_get_proc_address) ||
        !hooks.commit()) {
        OutputDebugStringA("OpenUSBIO Legacy: could not initialize SDK USBIO imports\n");
        return nullptr;
    }
    OutputDebugStringA("OpenUSBIO Legacy: EyeOne USBIO hooks initialized\n");
    return sdk;
}
} // namespace

extern "C" FARPROC resolve_legacy(unsigned ordinal) {
    const auto previous_error = GetLastError();
    static const HMODULE sdk = []() -> HMODULE {
        try {
            return initialize();
        } catch (const std::bad_alloc&) {
            OutputDebugStringA("OpenUSBIO Legacy: unable to allocate SDK initialization state\n");
            return nullptr;
        }
    }();
    const auto entry = sdk && ordinal >= 3 && ordinal - 3 < std::size(export_names)
        ? GetProcAddress(sdk, export_names[ordinal - 3]) : nullptr;
    if (entry) SetLastError(previous_error);
    return entry;
}
