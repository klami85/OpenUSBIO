#pragma once
#ifdef _WIN32
#include "openusbio/core.hpp"
#include "openusbio/usb_handle.hpp"
#include <windows.h>
#include <winusb.h>
#include <string>

namespace openusbio {
class WinUsbTransport final : public Transport {
public:
    explicit WinUsbTransport(const std::wstring& path);
    ~WinUsbTransport() override;
    WinUsbTransport(const WinUsbTransport&) = delete;
    WinUsbTransport& operator=(const WinUsbTransport&) = delete;
    Result control(const ControlSetup&, std::span<Byte>) override;
    Result read(Byte endpoint, std::span<Byte>) override;
    Result write(Byte endpoint, std::span<const Byte>) override;
    Result abort(Byte endpoint) override;
    Result reset(Byte endpoint) override;
    USB_DEVICE_DESCRIPTOR device_descriptor() const;
    USB_INTERFACE_DESCRIPTOR interface_descriptor() const;
    WINUSB_PIPE_INFORMATION pipe_info(UCHAR alternate, UCHAR index) const;
private:
    HANDLE file_ = INVALID_HANDLE_VALUE;
    usb_backend::Handle usb_;
};
}
#endif
