#pragma once

#include <windows.h>
#include <winusb.h>
#include <array>
#include <mutex>
#include <utility>
#include "../include/openusbio/usb_handle.hpp"

namespace usb_backend {
// libusbK exposes WinUSB-compatible calls for libusb0.sys.
// Keep the transport with each handle so outstanding I/O retains its original
// backend when a later device open uses a different Windows driver.
#define OPENUSBIO_USB_OPERATIONS(X) \
    X(Free) X(GetDescriptor) X(GetCurrentAlternateSetting) X(QueryInterfaceSettings) \
    X(QueryPipe) X(ControlTransfer) X(SetPipePolicy) X(GetPipePolicy) X(ReadPipe) \
    X(WritePipe) X(AbortPipe) X(ResetPipe) X(GetOverlappedResult)

inline decltype(&::WinUsb_Initialize) LibUsbInitialize = nullptr;
#define OPENUSBIO_USB_DISPATCH(name) \
    inline decltype(&::WinUsb_##name) LibUsb##name = nullptr; \
    template <typename... Args> \
    BOOL name(Handle usb, Args&&... args) { \
        return (usb.libusb ? LibUsb##name : &::WinUsb_##name)(usb.value, std::forward<Args>(args)...); \
    }
OPENUSBIO_USB_OPERATIONS(OPENUSBIO_USB_DISPATCH)
#undef OPENUSBIO_USB_DISPATCH

inline BOOL (WINAPI* LibUsbGetConfiguration)(WINUSB_INTERFACE_HANDLE, PUCHAR) = nullptr;
inline bool probe_libusb = false;
inline BOOL (*initialize_proxy)(HANDLE, Handle*) = nullptr;

inline BOOL initialize(HANDLE file, Handle* usb, bool libusb) {
    usb->libusb = libusb;
    return (libusb ? LibUsbInitialize : &::WinUsb_Initialize)(file, &usb->value);
}

inline BOOL Initialize(HANDLE file, Handle* usb) {
    return initialize_proxy ? initialize_proxy(file, usb) : initialize(file, usb, probe_libusb);
}

inline bool get_active_configuration(Handle usb, UCHAR& value) {
    if (usb.libusb && LibUsbGetConfiguration)
        return LibUsbGetConfiguration(usb.value, &value) != FALSE;
    ULONG bytes = 0;
    return ControlTransfer(usb, WINUSB_SETUP_PACKET{0x80, 8, 0, 0, 1}, &value, 1, &bytes, nullptr) && bytes == 1;
}

inline bool has_only_alternate_zero(Handle usb, const USB_CONFIGURATION_DESCRIPTOR& config) {
    std::array<BYTE,1024> descriptors{};
    ULONG bytes = 0;
    if (config.wTotalLength < sizeof(config) || config.wTotalLength > descriptors.size() ||
        !GetDescriptor(usb, USB_CONFIGURATION_DESCRIPTOR_TYPE, 0, 0,
                       descriptors.data(), config.wTotalLength, &bytes) || bytes != config.wTotalLength)
        return false;
    unsigned interfaces = 0;
    for (size_t offset = 0; offset < bytes;) {
        if (bytes - offset < 2) return false;
        const auto length = descriptors[offset];
        const auto type = descriptors[offset + 1];
        if (length < 2 || length > bytes - offset) return false;
        if (type == USB_INTERFACE_DESCRIPTOR_TYPE) {
            if (length < sizeof(USB_INTERFACE_DESCRIPTOR) || descriptors[offset + 2] != 0 ||
                descriptors[offset + 3] != 0)
                return false;
            ++interfaces;
        }
        offset += length;
    }
    return interfaces == 1;
}

inline bool is_alternate_zero(Handle usb, const USB_CONFIGURATION_DESCRIPTOR& config) {
    // On the ES-1000 with libusb0 a query for the active alternate can
    // disrupt later controls. A sole alternate zero needs no query.
    UCHAR alternate = 0;
    return has_only_alternate_zero(usb, config) ||
        (GetCurrentAlternateSetting(usb, &alternate) && alternate == 0);
}

inline bool load_libusb(const wchar_t *absolute_path) {
    static std::mutex load_gate;
    std::lock_guard lock(load_gate);
    if (LibUsbInitialize)
        return true;
    HMODULE library = LoadLibraryExW(absolute_path, nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
                                                          LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (!library)
        return false;
#define OPENUSBIO_USB_ADDRESS(name) \
    const auto name##K = reinterpret_cast<decltype(LibUsb##name)>(GetProcAddress(library, "UsbK_" #name));
    OPENUSBIO_USB_ADDRESS(Initialize)
    OPENUSBIO_USB_OPERATIONS(OPENUSBIO_USB_ADDRESS)
#undef OPENUSBIO_USB_ADDRESS
#define OPENUSBIO_USB_MISSING(name) || !name##K
    if (!InitializeK OPENUSBIO_USB_OPERATIONS(OPENUSBIO_USB_MISSING)) {
        FreeLibrary(library);
        SetLastError(ERROR_PROC_NOT_FOUND);
        return false;
    }
#undef OPENUSBIO_USB_MISSING
#define OPENUSBIO_USB_RECORD(name) LibUsb##name = name##K;
    OPENUSBIO_USB_OPERATIONS(OPENUSBIO_USB_RECORD)
#undef OPENUSBIO_USB_RECORD
#undef OPENUSBIO_USB_OPERATIONS
    LibUsbGetConfiguration = reinterpret_cast<decltype(LibUsbGetConfiguration)>(
        GetProcAddress(library, "UsbK_GetConfiguration"));
    LibUsbInitialize = InitializeK;
    return true;
}

template <typename SiblingPath>
bool load_sibling_libusb(SiblingPath sibling_path, const wchar_t* filename = L"") {
    wchar_t path[32768];
    if (*filename)
        return sibling_path(path, filename) && load_libusb(path);
    constexpr auto preferred = sizeof(void*) == 8 ? L"libusbK-x64.dll" : L"libusbK-x86.dll";
    if (!sibling_path(path, preferred)) return false;
    if (GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES) return load_libusb(path);
    const auto error = GetLastError();
    if (error != ERROR_FILE_NOT_FOUND && error != ERROR_PATH_NOT_FOUND) return false;
    return sibling_path(path, L"libusbK.dll") && load_libusb(path);
}
}
