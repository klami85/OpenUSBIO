#pragma once
#include <cfgmgr32.h>
#include <mutex>
#include <map>
#include <set>
#include <string>
#include <vector>
namespace usbio_sdk {
inline std::mutex discovery_lock;
inline std::map<HDEVINFO, std::vector<GUID>> translated;
inline constexpr GUID libusb_guid{0x247e32a0, 0x32f9, 0x11df, {0xaa,0xcc,0x00,0x02,0xa5,0xd5,0xc5,0x1b}};
inline Backend interface_backend(PCWSTR path) {
    auto list = SetupDiCreateDeviceInfoList(nullptr, nullptr);
    if (list == INVALID_HANDLE_VALUE)
        return Backend::automatic;
    SP_DEVICE_INTERFACE_DATA iface{sizeof(iface)};
    SP_DEVINFO_DATA dev{sizeof(dev)};
    DWORD needed = 0;
    wchar_t service[64]{};
    Backend backend = Backend::automatic;
    if (SetupDiOpenDeviceInterfaceW(list, path, 0, &iface) && (iface.Flags & SPINT_ACTIVE)) {
        SetupDiGetDeviceInterfaceDetailW(list, &iface, nullptr, 0, &needed, &dev);
        if (SetupDiGetDeviceRegistryPropertyW(list, &dev, SPDRP_SERVICE, nullptr,
                                              reinterpret_cast<BYTE *>(service), sizeof(service), nullptr))
            backend = service_backend(service);
    }
    SetupDiDestroyDeviceInfoList(list);
    return backend;
}
// Merge verified instrument interfaces from different drivers into a single
// device info set, keeping the native SDK GUID first and one path per devnode.
inline void collect_interfaces(HDEVINFO merged, const GUID& guid, HWND parent, DWORD flags,
                               std::set<DEVINST>& seen, std::vector<GUID>& classes) {
    auto source = SetupDiGetClassDevsW(&guid, nullptr, parent, flags);
    if (source == INVALID_HANDLE_VALUE) return;
    constexpr wchar_t prefix[] = L"\\\\?\\usb#vid_0971&pid_2000#";
    SP_DEVICE_INTERFACE_DATA iface{sizeof(iface)};
    bool added = false;
    for (DWORD i = 0; SetupDiEnumDeviceInterfaces(source, nullptr, &guid, i, &iface); ++i) {
        if (!(iface.Flags & SPINT_ACTIVE)) continue;
        alignas(SP_DEVICE_INTERFACE_DETAIL_DATA_W) BYTE storage[4096]{};
        auto* detail = reinterpret_cast<SP_DEVICE_INTERFACE_DETAIL_DATA_W*>(storage);
        detail->cbSize = sizeof(*detail);
        SP_DEVINFO_DATA dev{sizeof(dev)};
        if (!SetupDiGetDeviceInterfaceDetailW(source, &iface, detail, sizeof(storage), nullptr, &dev) ||
            _wcsnicmp(detail->DevicePath, prefix, std::size(prefix) - 1) ||
            seen.contains(dev.DevInst)) continue;
        if (!IsEqualGUID(guid, legacy_guid) &&
            !accepts_backend(Backend::automatic, interface_backend(detail->DevicePath))) continue;
        if (SetupDiOpenDeviceInterfaceW(merged, detail->DevicePath, 0, nullptr)) {
            seen.insert(dev.DevInst);
            added = true;
        }
    }
    SetupDiDestroyDeviceInfoList(source);
    if (added) classes.push_back(guid);
}
inline HDEVINFO WINAPI configured_discovery(const GUID* guid, PCWSTR enumerator, HWND parent, DWORD flags) {
    if (!guid || !IsEqualGUID(*guid, legacy_guid) || enumerator ||
        flags != (DIGCF_PRESENT | DIGCF_DEVICEINTERFACE))
        return SetupDiGetClassDevsW(guid, enumerator, parent, flags);
    auto merged = SetupDiCreateDeviceInfoList(nullptr, parent);
    if (merged == INVALID_HANDLE_VALUE) return SetupDiGetClassDevsW(guid, enumerator, parent, flags);
    try {
        std::set<DEVINST> seen;
        std::vector<GUID> classes;
        for (const auto& candidate : {legacy_guid, winusb_guid, libusb_guid})
            collect_interfaces(merged, candidate, parent, flags, seen, classes);
        GUID candidate{};
        for (ULONG i = 0; CM_Enumerate_Classes(i, &candidate, CM_ENUMERATE_CLASSES_INTERFACE) == CR_SUCCESS; ++i) {
            if (IsEqualGUID(candidate, winusb_guid) || IsEqualGUID(candidate, legacy_guid) ||
                IsEqualGUID(candidate, libusb_guid)) continue;
            collect_interfaces(merged, candidate, parent, flags, seen, classes);
        }
        if (!classes.empty()) {
            std::lock_guard lock(discovery_lock);
            translated.emplace(merged, std::move(classes));
            return merged;
        }
    } catch (const std::bad_alloc&) {
        OutputDebugStringA("OpenUSBIO: device discovery allocation failed\n");
    }
    SetupDiDestroyDeviceInfoList(merged);
    return SetupDiGetClassDevsW(guid, enumerator, parent, flags);
}
inline HDEVINFO WINAPI configured_discovery_ansi(const GUID* guid, PCSTR enumerator, HWND parent, DWORD flags) {
    if (guid && IsEqualGUID(*guid, legacy_guid) && !enumerator &&
        flags == (DIGCF_PRESENT | DIGCF_DEVICEINTERFACE))
        return configured_discovery(guid, nullptr, parent, flags);
    return SetupDiGetClassDevsA(guid, enumerator, parent, flags);
}
inline BOOL WINAPI configured_enum(HDEVINFO list, PSP_DEVINFO_DATA info, const GUID* guid, DWORD index,
                                   PSP_DEVICE_INTERFACE_DATA iface) {
    if (guid && IsEqualGUID(*guid, legacy_guid)) {
        std::lock_guard lock(discovery_lock);
        const auto it = translated.find(list);
        if (it != translated.end()) {
            for (const auto& candidate : it->second) {
                for (DWORD local = 0; SetupDiEnumDeviceInterfaces(list, info, &candidate, local, iface); ++local) {
                    if (index-- == 0) return TRUE;
                }
                if (GetLastError() != ERROR_NO_MORE_ITEMS) return FALSE;
            }
            SetLastError(ERROR_NO_MORE_ITEMS);
            return FALSE;
        }
    }
    return SetupDiEnumDeviceInterfaces(list, info, guid, index, iface);
}
inline BOOL WINAPI configured_destroy(HDEVINFO list) {
    std::lock_guard lock(discovery_lock);
    auto result = SetupDiDestroyDeviceInfoList(list);
    if (result)
        translated.erase(list);
    return result;
}
inline FARPROC WINAPI configured_proc(HMODULE module, LPCSTR name) {
    auto address = original_get_proc_address(module, name);
    if (!address || module != setupapi_module || IS_INTRESOURCE(name))
        return address;
    if (!strcmp(name, "SetupDiGetClassDevsA"))
        return reinterpret_cast<FARPROC>(configured_discovery_ansi);
    if (!strcmp(name, "SetupDiGetClassDevsW"))
        return reinterpret_cast<FARPROC>(configured_discovery);
    if (!strcmp(name, "SetupDiEnumDeviceInterfaces"))
        return reinterpret_cast<FARPROC>(configured_enum);
    if (!strcmp(name, "SetupDiDestroyDeviceInfoList"))
        return reinterpret_cast<FARPROC>(configured_destroy);
    return address;
}
} // namespace usbio_sdk
