#pragma once

#include "../sdk_usbio.hpp"
#include "openusbio/legacy_session.hpp"
#include <atomic>
#include <map>
#include <memory>
#include <mutex>

namespace legacy_transport {
using namespace openusbio;

inline BOOL fail(DWORD error = ERROR_NOT_SUPPORTED) {
    SetLastError(error);
    return FALSE;
}

inline BOOL complete(Result result, LPDWORD returned, LPOVERLAPPED overlapped) {
    if (result.status == Status::ok)
        return usbio_sdk::complete_inline(static_cast<DWORD>(result.transferred), returned, overlapped);
    return fail(result.status == Status::invalid_request ? ERROR_INVALID_PARAMETER :
                result.native_error ? result.native_error : ERROR_NOT_SUPPORTED);
}

struct Device final : Transport {
    HANDLE file;
    usb_backend::Handle usb;
    std::wstring path;
    std::mutex protocol_gate;
    std::mutex submission_gate;
    std::optional<legacy::Session> protocol;
    std::atomic<bool> configured = false;
    std::bitset<256> endpoints;

    Device(HANDLE file, const wchar_t* path) : file(file), path(path), protocol(std::in_place, *this) {}
    ~Device() override {
        const auto error = GetLastError();
        if (usb) usb_backend::Free(usb);
        CloseHandle(file);
        SetLastError(error);
    }

    bool configure(std::span<const Byte> input) {
        constexpr auto expected = [] {
            std::array<Byte,260> bytes{};
            bytes[2] = 1; // One interface, configuration index zero.
            bytes[10] = 1; // Legacy requests 64 KiB, XRGA requests 128 KiB.
            return bytes;
        }();
        if (!std::equal(input.begin(), input.end(), expected.begin(), expected.end()))
            return fail();
        USB_DEVICE_DESCRIPTOR identity{};
        USB_CONFIGURATION_DESCRIPTOR config{};
        USB_INTERFACE_DESCRIPTOR iface{};
        UCHAR active = 0;
        ULONG bytes = 0;
        if (!usb_backend::GetDescriptor(usb, USB_DEVICE_DESCRIPTOR_TYPE, 0, 0,
                reinterpret_cast<PUCHAR>(&identity), sizeof(identity), &bytes) ||
            bytes != sizeof(identity) || identity.idVendor != 0x0971 || identity.idProduct != 0x2000 ||
            identity.bcdDevice != 0x0300 ||
            !usb_backend::GetDescriptor(usb, USB_CONFIGURATION_DESCRIPTOR_TYPE, 0, 0,
                reinterpret_cast<PUCHAR>(&config), sizeof(config), &bytes) ||
            bytes != sizeof(config) || config.bNumInterfaces != 1 ||
            !usb_backend::is_alternate_zero(usb, config) ||
            !usb_backend::QueryInterfaceSettings(usb, 0, &iface) || iface.bInterfaceNumber != 0 ||
            !usb_backend::get_active_configuration(usb, active) ||
            !active || active != config.bConfigurationValue)
            return fail(ERROR_INVALID_DATA);
        endpoints.reset();
        for (UCHAR index = 0; index < iface.bNumEndpoints; ++index) {
            WINUSB_PIPE_INFORMATION pipe{};
            if (!usb_backend::QueryPipe(usb, 0, index, &pipe)) return false;
            if ((pipe.PipeId == 0x03 || pipe.PipeId == 0x82) && pipe.PipeType == UsbdPipeTypeBulk)
                endpoints.set(pipe.PipeId);
            if (pipe.PipeId == 0x84 && pipe.PipeType == UsbdPipeTypeInterrupt)
                endpoints.set(pipe.PipeId);
        }
        if (endpoints.count() != 3) return fail(ERROR_INVALID_DATA);
        configured = true;
        return true;
    }

    Result control(const ControlSetup& setup, std::span<Byte> data) override {
        ULONG bytes = 0;
        const WINUSB_SETUP_PACKET packet{setup.request_type, setup.request, setup.value, setup.index, setup.length};
        const BOOL ok = usb_backend::ControlTransfer(usb, packet, data.data(), setup.length, &bytes, nullptr);
        const DWORD error = ok ? ERROR_SUCCESS : GetLastError();
        if (!ok) return {Status::transport_error, error};
        return {Status::ok, 0, bytes};
    }
    Result read(Byte endpoint, std::span<Byte> data) override {
        // Only the bounded startup EEPROM path uses a synchronous read.
        ULONG old_timeout = 0, size = sizeof(old_timeout), timeout = 5000, bytes = 0;
        if (!usb_backend::GetPipePolicy(usb, endpoint, PIPE_TRANSFER_TIMEOUT, &size, &old_timeout) ||
            !usb_backend::SetPipePolicy(usb, endpoint, PIPE_TRANSFER_TIMEOUT, sizeof(timeout), &timeout))
            return {Status::transport_error, GetLastError()};
        const BOOL ok = usb_backend::ReadPipe(usb, endpoint, data.data(), static_cast<ULONG>(data.size()),
                                              &bytes, nullptr);
        const DWORD error = ok ? 0 : GetLastError();
        const BOOL restored = usb_backend::SetPipePolicy(usb, endpoint, PIPE_TRANSFER_TIMEOUT,
                                                         sizeof(old_timeout), &old_timeout);
        if (!restored) OutputDebugStringA("OpenUSBIO Legacy: EEPROM read timeout policy could not be restored\n");
        return {ok ? Status::ok : Status::transport_error, error, bytes};
    }
    Result write(Byte, std::span<const Byte>) override { return {Status::unsupported}; }
    Result abort(Byte endpoint) override {
        if (!usb_backend::AbortPipe(usb, endpoint)) return {Status::transport_error, GetLastError()};
        return {Status::ok};
    }
    Result reset(Byte endpoint) override {
        if (!usb_backend::ResetPipe(usb, endpoint)) return {Status::transport_error, GetLastError()};
        return {Status::ok};
    }
};

struct Handle {
    std::shared_ptr<Device> device;
    bool owner;
    std::mutex gate;
    bool closed = false;
    Byte endpoint = 0;
    std::map<LPOVERLAPPED,DWORD> pending;

    Handle(std::shared_ptr<Device> device, bool owner) : device(std::move(device)), owner(owner) {}
};

inline std::mutex registry_gate;
inline std::map<HANDLE,std::shared_ptr<Handle>> registry;

inline std::shared_ptr<Handle> find(HANDLE handle) {
    std::lock_guard lock(registry_gate);
    const auto it = registry.find(handle);
    return it != registry.end() ? it->second : nullptr;
}

inline decltype(&::CreateFileA) original_create = &::CreateFileA;
inline decltype(&::GetOverlappedResult) original_result = &::GetOverlappedResult;
inline decltype(&::CancelIo) original_cancel = &::CancelIo;

inline HANDLE WINAPI create(LPCSTR path, DWORD access, DWORD share, LPSECURITY_ATTRIBUTES security,
                            DWORD disposition, DWORD flags, HANDLE templ) {
    constexpr char prefix[] = "\\\\?\\usb#vid_0971&pid_2000#";
    if (!path || _strnicmp(path, prefix, sizeof(prefix) - 1))
        return original_create(path, access, share, security, disposition, flags, templ);
    // Device-interface paths for this VID/PID are ASCII in the reference.
    wchar_t wide[1024]{};
    if (!MultiByteToWideChar(CP_ACP, 0, path, -1, wide, static_cast<int>(std::size(wide))))
        return INVALID_HANDLE_VALUE;
    const auto backend = usbio_sdk::interface_backend(wide);
    if (!accepts_backend(Backend::automatic, backend))
        return original_create(path, access, share, security, disposition, flags, templ);
    if (disposition != OPEN_EXISTING) {
        fail(ERROR_INVALID_PARAMETER);
        return INVALID_HANDLE_VALUE;
    }
    HANDLE duplicate = nullptr;
    HANDLE unowned_file = INVALID_HANDLE_VALUE;
    try {
        std::lock_guard lock(registry_gate);
        std::shared_ptr<Device> device;
        for (const auto& [key, handle] : registry) {
            if (handle->owner && !_wcsicmp(wide, handle->device->path.c_str())) {
                device = handle->device;
                break;
            }
        }
        const bool owner = !device;
        if (owner) {
            const bool libusb = backend == Backend::libusb;
            if (libusb && !usb_backend::load_sibling_libusb(sibling_path, L""))
                return INVALID_HANDLE_VALUE;
            unowned_file = original_create(path, access, share, security, disposition,
                                            flags | FILE_FLAG_OVERLAPPED, templ);
            if (unowned_file == INVALID_HANDLE_VALUE) return unowned_file;
            device = std::make_shared<Device>(unowned_file, wide);
            unowned_file = INVALID_HANDLE_VALUE;
            if (!usb_backend::initialize(device->file, &device->usb, libusb)) return INVALID_HANDLE_VALUE;
        }
        const auto process = GetCurrentProcess();
        if (!DuplicateHandle(process, device->file, process, &duplicate, 0,
                             security && security->bInheritHandle, DUPLICATE_SAME_ACCESS))
            return INVALID_HANDLE_VALUE;
        registry.emplace(duplicate, std::make_shared<Handle>(device, owner));
        return duplicate;
    } catch (const std::bad_alloc&) {
        if (duplicate) CloseHandle(duplicate);
        if (unowned_file != INVALID_HANDLE_VALUE) CloseHandle(unowned_file);
        fail(ERROR_NOT_ENOUGH_MEMORY);
        return INVALID_HANDLE_VALUE;
    }
}

inline BOOL WINAPI ioctl(HANDLE file, DWORD code, LPVOID in, DWORD in_size, LPVOID out,
                         DWORD out_size, LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto handle = find(file);
    if (!handle) return usbio_sdk::original_ioctl(file, code, in, in_size, out, out_size, returned, overlapped);
    const auto request = static_cast<Ioctl>(code);
    if ((!returned && !overlapped) || (in_size && !in) || (out_size && !out) ||
        !valid_layout(request, in_size, out_size))
        return fail(ERROR_INVALID_PARAMETER);
    auto& device = *handle->device;
    std::lock_guard pipe_lock(handle->gate);
    if (handle->closed) return fail(ERROR_INVALID_HANDLE);
    const auto input = std::span(static_cast<const Byte*>(in), in_size);
    auto output = std::span(static_cast<Byte*>(out), out_size);
    if (request == Ioctl::driver_info_candidate)
        return complete(reference_driver_info(input, output), returned, overlapped);
    std::lock_guard protocol_lock(device.protocol_gate);
    if (handle->owner && request == Ioctl::unconfigure) {
        std::lock_guard submission_lock(device.submission_gate);
        if (device.configured.exchange(false)) {
            usb_backend::AbortPipe(device.usb, 0x82);
            usb_backend::AbortPipe(device.usb, 0x84);
        }
        device.protocol.emplace(device);
        return usbio_sdk::complete_inline(0, returned, overlapped);
    }
    if (handle->owner && request == Ioctl::configure && !device.configured)
        return device.configure(input) && usbio_sdk::complete_inline(0, returned, overlapped);
    if (!device.configured) return fail();
    if (!handle->owner) {
        if (request == Ioctl::bind_pipe && !handle->endpoint && device.endpoints.test(input[0])) {
            handle->endpoint = input[0];
            return usbio_sdk::complete_inline(0, returned, overlapped);
        }
        if (handle->endpoint && request == Ioctl::abort_pipe_candidate)
            return complete(device.protocol->abort(handle->endpoint), returned, overlapped);
        if ((handle->endpoint & 0x80) && request == Ioctl::reset_pipe_candidate)
            return complete(device.reset(handle->endpoint), returned, overlapped);
        return fail();
    }
    constexpr std::array<Byte,8> parameters{2,0,0,0,0,0,0,0};
    if (request == Ioctl::get_device_parameters) {
        std::ranges::copy(parameters, output.begin());
        return usbio_sdk::complete_inline(static_cast<DWORD>(parameters.size()), returned, overlapped);
    }
    if (request == Ioctl::set_device_parameters && std::ranges::equal(input, parameters))
        return usbio_sdk::complete_inline(0, returned, overlapped);
    return complete(device.protocol->control(request, input, output), returned, overlapped);
}

inline BOOL WINAPI read(HANDLE file, LPVOID buffer, DWORD count, LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto handle = find(file);
    if (!handle) return usbio_sdk::original_read_file(file, buffer, count, returned, overlapped);
    auto& device = *handle->device;
    std::lock_guard lock(handle->gate);
    if (handle->closed || !device.configured) return fail(ERROR_OPERATION_ABORTED);
    if (!(handle->endpoint & 0x80) || !overlapped || !buffer || !count || count > 0x10000)
        return fail(ERROR_INVALID_PARAMETER);
    if (returned) *returned = 0;
    if (handle->endpoint == 0x82) {
        std::lock_guard protocol_lock(device.protocol_gate);
        if (!device.configured) return fail(ERROR_OPERATION_ABORTED);
        if (device.protocol->reading_eeprom())
            return complete(device.protocol->read(handle->endpoint, {static_cast<Byte*>(buffer), count}),
                            returned, overlapped);
        if (device.protocol->writing_eeprom()) return fail(ERROR_BUSY);
    }
    try {
        handle->pending.insert_or_assign(overlapped, GetCurrentThreadId());
    } catch (const std::bad_alloc&) {
        return fail(ERROR_NOT_ENOUGH_MEMORY);
    }
    std::lock_guard submission_lock(device.submission_gate);
    if (!device.configured) {
        handle->pending.erase(overlapped);
        return fail(ERROR_OPERATION_ABORTED);
    }
    const BOOL ok = usb_backend::ReadPipe(device.usb, handle->endpoint,
                                         static_cast<PUCHAR>(buffer), count, nullptr, overlapped);
    if (ok || GetLastError() != ERROR_IO_PENDING)
        handle->pending.erase(overlapped);
    if (ok && returned) return usb_backend::GetOverlappedResult(device.usb, overlapped, returned, FALSE);
    return ok;
}

inline BOOL WINAPI write(HANDLE file, LPCVOID buffer, DWORD count, LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto handle = find(file);
    if (!handle) return usbio_sdk::original_write_file(file, buffer, count, returned, overlapped);
    std::lock_guard pipe_lock(handle->gate);
    std::lock_guard protocol_lock(handle->device->protocol_gate);
    if (handle->closed || !handle->device->configured) return fail(ERROR_OPERATION_ABORTED);
    if (!buffer || (!returned && !overlapped)) return fail(ERROR_INVALID_PARAMETER);
    return complete(handle->device->protocol->write(handle->endpoint, {static_cast<const Byte*>(buffer), count}),
                    returned, overlapped);
}

inline BOOL WINAPI result(HANDLE file, LPOVERLAPPED overlapped, LPDWORD returned, BOOL wait) {
    const auto handle = find(file);
    if (!handle) return original_result(file, overlapped, returned, wait);
    if (!overlapped || !returned) return fail(ERROR_INVALID_PARAMETER);
    {
        std::lock_guard lock(handle->gate);
        if (handle->closed) return fail(ERROR_INVALID_HANDLE);
    }
    const BOOL ok = usb_backend::GetOverlappedResult(handle->device->usb, overlapped, returned, wait);
    const DWORD error = ok ? ERROR_SUCCESS : GetLastError();
    if (ok || error != ERROR_IO_INCOMPLETE) {
        std::lock_guard lock(handle->gate);
        handle->pending.erase(overlapped);
    }
    if (!ok) SetLastError(error);
    return ok;
}

inline BOOL WINAPI cancel(HANDLE file) {
    const auto handle = find(file);
    if (!handle) return original_cancel(file);
    std::lock_guard lock(handle->gate);
    if (handle->closed) return fail(ERROR_INVALID_HANDLE);
    const auto thread = GetCurrentThreadId();
    for (const auto& [overlapped, issuer] : handle->pending) {
        if (thread == issuer && !CancelIoEx(handle->device->file, overlapped) && GetLastError() != ERROR_NOT_FOUND)
            return FALSE;
    }
    return TRUE;
}

inline BOOL WINAPI close(HANDLE file) {
    std::shared_ptr<Handle> handle;
    {
        std::lock_guard lock(registry_gate);
        auto entry = registry.extract(file);
        if (!entry.empty()) handle = std::move(entry.mapped());
    }
    if (handle) {
        std::lock_guard lock(handle->gate);
        handle->closed = true;
        auto& device = *handle->device;
        if (handle->owner) {
            std::lock_guard protocol_lock(device.protocol_gate);
            std::lock_guard submission_lock(device.submission_gate);
            if (device.configured.exchange(false)) {
                usb_backend::AbortPipe(device.usb, 0x82);
                usb_backend::AbortPipe(device.usb, 0x84);
            }
        } else if (handle->endpoint & 0x80) {
            usb_backend::AbortPipe(device.usb, handle->endpoint);
        }
    }
    return usbio_sdk::original_close_handle(file);
}
} // namespace legacy_transport
