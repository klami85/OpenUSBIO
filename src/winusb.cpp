#include "openusbio/winusb.hpp"
#include "usb_backend.hpp"
#include <limits>
#include <stdexcept>
#include <system_error>
namespace openusbio {
namespace {
[[noreturn]] void fail(const char* operation, DWORD error) {
    throw std::system_error(static_cast<int>(error),std::system_category(),operation);
}
Result result(BOOL ok, ULONG bytes = 0) {
    if (ok) return {Status::ok,0,bytes};
    return {Status::transport_error,GetLastError(),0};
}
bool valid_size(std::size_t size) {
    return size <= (std::numeric_limits<ULONG>::max)();
}
}
WinUsbTransport::WinUsbTransport(const std::wstring& path) {
    file_ = CreateFileW(path.c_str(),GENERIC_READ | GENERIC_WRITE,
                       FILE_SHARE_READ | FILE_SHARE_WRITE,nullptr,OPEN_EXISTING,
                       FILE_FLAG_OVERLAPPED,nullptr);
    if (file_ == INVALID_HANDLE_VALUE) fail("CreateFileW",GetLastError());
    if (!usb_backend::Initialize(file_,&usb_)) {
        const auto error=GetLastError();
        CloseHandle(file_);
        file_=INVALID_HANDLE_VALUE;
        fail("WinUsb_Initialize",error);
    }
}
WinUsbTransport::~WinUsbTransport() {
    if (usb_) usb_backend::Free(usb_);
    if (file_ != INVALID_HANDLE_VALUE) CloseHandle(file_);
}
Result WinUsbTransport::control(const ControlSetup& s,std::span<Byte> data) {
    if (s.length != data.size()) return {Status::invalid_request};
    WINUSB_SETUP_PACKET packet{s.request_type,s.request,s.value,s.index,s.length};
    ULONG transferred=0;
    const BOOL ok=usb_backend::ControlTransfer(usb_,packet,data.data(),
                                        static_cast<ULONG>(data.size()),&transferred,nullptr);
    return result(ok,transferred);
}
Result WinUsbTransport::read(Byte endpoint,std::span<Byte> data) {
    if (!(endpoint & 0x80) || !(endpoint & 0x0f) || !valid_size(data.size()))
        return {Status::invalid_request};
    ULONG transferred=0;
    const BOOL ok=usb_backend::ReadPipe(usb_,endpoint,data.data(),static_cast<ULONG>(data.size()),
                                  &transferred,nullptr);
    return result(ok,transferred);
}
Result WinUsbTransport::write(Byte endpoint,std::span<const Byte> data) {
    if ((endpoint & 0x80) || !(endpoint & 0x0f) || !valid_size(data.size()))
        return {Status::invalid_request};
    ULONG transferred=0;
    // WinUSB declares an IN buffer as non-const; it is not modified for writes.
    const BOOL ok=usb_backend::WritePipe(usb_,endpoint,const_cast<Byte*>(data.data()),
                                   static_cast<ULONG>(data.size()),&transferred,nullptr);
    return result(ok,transferred);
}
Result WinUsbTransport::abort(Byte endpoint) {
    const BOOL ok=usb_backend::AbortPipe(usb_,endpoint);
    return result(ok);
}
Result WinUsbTransport::reset(Byte endpoint) {
    const BOOL ok=usb_backend::ResetPipe(usb_,endpoint);
    return result(ok);
}
USB_DEVICE_DESCRIPTOR WinUsbTransport::device_descriptor() const {
    USB_DEVICE_DESCRIPTOR d{};
    ULONG length=0;
    if (!usb_backend::GetDescriptor(usb_,USB_DEVICE_DESCRIPTOR_TYPE,0,0,
                             reinterpret_cast<PUCHAR>(&d),sizeof(d),&length))
        fail("WinUsb_GetDescriptor",GetLastError());
    if (length != sizeof(d) || d.bDescriptorType != USB_DEVICE_DESCRIPTOR_TYPE)
        throw std::runtime_error("Invalid device descriptor");
    return d;
}
USB_INTERFACE_DESCRIPTOR WinUsbTransport::interface_descriptor() const {
    USB_INTERFACE_DESCRIPTOR d{};
    if (!usb_backend::QueryInterfaceSettings(usb_,0,&d))
        fail("WinUsb_QueryInterfaceSettings",GetLastError());
    return d;
}
WINUSB_PIPE_INFORMATION WinUsbTransport::pipe_info(UCHAR alternate,UCHAR index) const {
    WINUSB_PIPE_INFORMATION p{};
    if (!usb_backend::QueryPipe(usb_,alternate,index,&p)) fail("WinUsb_QueryPipe",GetLastError());
    return p;
}
}
