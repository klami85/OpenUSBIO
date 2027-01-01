#pragma once
#include <windows.h>
#include <winusb.h>

namespace usb_backend {
struct Handle {
    WINUSB_INTERFACE_HANDLE value = nullptr;
    bool libusb = false;
    explicit operator bool() const { return value != nullptr; }
};
}
