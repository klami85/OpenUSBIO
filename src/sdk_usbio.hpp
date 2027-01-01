#pragma once

#include <windows.h>
#include "usb_backend.hpp"
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <bitset>

#include "openusbio/core.hpp"
#include "openusbio/legacy_session.hpp"

namespace usbio_sdk {
using DeviceIoControlFn = decltype(&::DeviceIoControl);
inline DeviceIoControlFn original_ioctl = &::DeviceIoControl;

inline constexpr std::array<openusbio::Byte,8> spot_parameters{2,0,0,0,0xd0,7,0,0};
inline decltype(&::CreateFileW) original_create_file = &::CreateFileW;
inline constexpr DWORD eeprom_length = 0x4000;
inline decltype(&::ReadFile) original_read_file = &::ReadFile;
inline decltype(&::WriteFile) original_write_file = &::WriteFile;
inline decltype(&::CloseHandle) original_close_handle = &::CloseHandle;

struct PipeHandle {
    HANDLE handle = nullptr;
    UCHAR endpoint = 0;
};
struct SessionState {
    bool opening = false;
    bool closing = false;
    std::size_t next_cleanup_control = 0;
    bool emulate_unconfigure = false;
    bool verify_configuration = false;
    bool reply_device_parameters = false;
    bool accept_device_parameters = false;
    bool configured = false;
    HANDLE reported_device = nullptr;
    bool duplicate_pipe_handle = false;
    wchar_t device_path[1024]{};
    bool bind_endpoints = false;
    bool set_pipe_parameters = false;
    bool get_configuration_info = false;
    bool transfer_startup_controls = false;
    std::size_t next_startup_control = 0;
    bool read_eeprom = false;
    DWORD eeprom_remaining = 0;
    bool run_indicator_sequence = false;
    bool indicator_pending = false;
    std::array<openusbio::Byte,776> configuration_info{};
    std::array<PipeHandle,32> pipes{};
    std::bitset<256> endpoints{};
    bool es1000_profile = false;
    LPCWSTR verified_open_path = nullptr;
};
inline thread_local SessionState *active_state = nullptr;
inline thread_local SessionState inactive_state{};
inline SessionState& state() { return active_state ? *active_state : inactive_state; }

inline BOOL WINAPI close_handle(HANDLE handle) {
    const BOOL closed = original_close_handle(handle);
    if (closed && state().bind_endpoints) {
        for (auto& pipe : state().pipes) {
            if (pipe.handle == handle) pipe = {};
        }
        if (handle == state().reported_device) {
            state().reported_device = nullptr;
            state().configured = false;
            state().endpoints.reset();
        }
    }
    return closed;
}

inline void (*observe_startup_image)(std::span<const openusbio::Byte>) = nullptr;
inline HANDLE WINAPI create_file(LPCWSTR path, DWORD access, DWORD sharing,
    LPSECURITY_ATTRIBUTES security, DWORD disposition, DWORD flags, HANDLE template_file) {
    constexpr wchar_t prefix[] = L"\\\\?\\usb#vid_0971&pid_2000#";
    constexpr wchar_t suffix[] = L"#{989d6515-e122-4442-a357-751457f102a5}";
    const auto length = path ? std::wcslen(path) : 0;
    const auto suffix_length = std::size(suffix) - 1;
    const bool target = state().opening && state().duplicate_pipe_handle && length < std::size(state().device_path) &&
        length >= std::size(prefix) - 1 + suffix_length &&
        _wcsnicmp(path, prefix, std::size(prefix) - 1) == 0 &&
        (state().verified_open_path == path || _wcsicmp(path + length - suffix_length, suffix) == 0) &&
        access == (GENERIC_READ | GENERIC_WRITE) && sharing == (FILE_SHARE_READ | FILE_SHARE_WRITE) &&
        !security && disposition == OPEN_EXISTING && flags == FILE_FLAG_OVERLAPPED && !template_file;

    if (target && state().configured && state().reported_device && _wcsicmp(path, state().device_path) == 0) {
        const auto slot = std::find_if(state().pipes.begin(), state().pipes.end(),
            [](const PipeHandle& pipe) { return !pipe.handle; });
        if (state().bind_endpoints && slot == state().pipes.end()) {
            SetLastError(ERROR_TOO_MANY_OPEN_FILES);
            return INVALID_HANDLE_VALUE;
        }
        const auto process = GetCurrentProcess();
        HANDLE duplicate = nullptr;
        if (!DuplicateHandle(process, state().reported_device, process, &duplicate, 0, FALSE, DUPLICATE_SAME_ACCESS))
            return INVALID_HANDLE_VALUE;
        if (state().bind_endpoints) *slot = {duplicate, 0};
        std::puts("Duplicated the transport device handle for an SDK pipe open");
        return duplicate;
    }
    const auto handle = original_create_file(path, access, sharing, security, disposition, flags, template_file);
    if (target && !state().reported_device && handle != INVALID_HANDLE_VALUE)
        std::wmemcpy(state().device_path, path, length + 1);
    return handle;
}

inline BOOL complete_inline(DWORD bytes, LPDWORD returned, LPOVERLAPPED overlapped) {
    if (returned) *returned = bytes;
    if (overlapped) {
        overlapped->InternalHigh = bytes;
        overlapped->Internal = 0;  // STATUS_SUCCESS
        const auto event = reinterpret_cast<ULONG_PTR>(overlapped->hEvent) & ~ULONG_PTR{1};
        if (event && !SetEvent(reinterpret_cast<HANDLE>(event))) return FALSE;
    }
    return TRUE;
}

inline BOOL WINAPI read_file(HANDLE device, LPVOID buffer, DWORD requested,
    LPDWORD returned, LPOVERLAPPED overlapped) {
    if ((!state().opening && !state().closing) || !state().read_eeprom || !state().eeprom_remaining)
        return original_read_file(device, buffer, requested, returned, overlapped);
    const auto pipe = std::find_if(state().pipes.begin(), state().pipes.end(),
        [device](const PipeHandle& entry) { return entry.handle == device; });
    if (pipe == state().pipes.end() || pipe->endpoint != 0x82 || !buffer || !requested ||
        requested > state().eeprom_remaining || (!returned && !overlapped)) {
        std::printf("Stopped before unexpected EEPROM read (%lu bytes)\n", requested);
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }

    usb_backend::Handle usb;
    if (!usb_backend::Initialize(device, &usb)) return FALSE;
    ULONG timeout_ms = 5000;
    ULONG transferred = 0;
    const BOOL ok = usb_backend::SetPipePolicy(usb, pipe->endpoint, PIPE_TRANSFER_TIMEOUT,
                                        sizeof(timeout_ms), &timeout_ms) &&
        usb_backend::ReadPipe(usb, pipe->endpoint, static_cast<PUCHAR>(buffer), requested,
                        &transferred, nullptr);
    const DWORD error = ok ? 0 : GetLastError();
    usb_backend::Free(usb);
    std::printf("EEPROM bulk IN endpoint=0x%02X requested=%lu bytes=%lu error=%lu\n",
                unsigned(pipe->endpoint), requested, transferred, error);
    if (!ok) {
        SetLastError(error);
        return FALSE;
    }
    state().eeprom_remaining -= transferred;
    return complete_inline(transferred, returned, overlapped);
}

inline BOOL WINAPI write_file(HANDLE device, LPCVOID buffer, DWORD requested,
    LPDWORD returned, LPOVERLAPPED overlapped) {
    if ((!state().opening && !state().closing) || !state().run_indicator_sequence)
        return original_write_file(device, buffer, requested, returned, overlapped);
    const auto pipe = std::find_if(state().pipes.begin(), state().pipes.end(),
        [device](const PipeHandle& entry) { return entry.handle == device; });
    if (pipe == state().pipes.end() || !device)
        return original_write_file(device, buffer, requested, returned, overlapped);

    constexpr std::array<openusbio::Byte,32> indicator{
        0x00,0x00,0x00,0x02, 0x00,0x00,0x00,0x0a,
        0x00,0x00,0x00,0x01, 0x00,0x36,0x40,0x00,
        0x00,0x01,0x00,0x00, 0x00,0x0a,0xff,0xff,
        0xff,0xff,0x3f,0x36, 0x40,0x00,0x00,0x01};
    constexpr std::array<openusbio::Byte,15> indicator_off{
        0,0,0,1, 0,0,0,7, 0,0,0,2, 0,0,1};
    const std::span<const openusbio::Byte> expected =
        state().closing ? std::span<const openusbio::Byte>(indicator_off) : std::span<const openusbio::Byte>(indicator);
    if (!state().indicator_pending || pipe->endpoint != 0x03 || requested != expected.size() ||
        !buffer || (!returned && !overlapped) || std::memcmp(buffer, expected.data(), expected.size()) != 0) {
        std::printf("Stopped before unexpected bulk OUT on 0x%02X (%lu bytes)\n",
                    unsigned(pipe->endpoint), requested);
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }

    usb_backend::Handle usb;
    if (!usb_backend::Initialize(device, &usb)) return FALSE;
    ULONG timeout_ms = 2000;
    ULONG transferred = 0;
    const BOOL ok = usb_backend::SetPipePolicy(usb, pipe->endpoint, PIPE_TRANSFER_TIMEOUT,
                                        sizeof(timeout_ms), &timeout_ms) &&
        usb_backend::WritePipe(usb, pipe->endpoint, const_cast<PUCHAR>(static_cast<const UCHAR*>(buffer)),
                         requested, &transferred, nullptr);
    const DWORD error = ok ? 0 : GetLastError();
    usb_backend::Free(usb);
    std::printf("Indicator bulk OUT endpoint=0x%02X bytes=%lu error=%lu\n",
                unsigned(pipe->endpoint), transferred, error);
    if (!ok) {
        SetLastError(error);
        return FALSE;
    }
    state().indicator_pending = false;
    return complete_inline(transferred, returned, overlapped);
}

inline bool matches_active_configuration(HANDLE device, std::span<const openusbio::Byte> input) {
    constexpr auto observed = [] {
        std::array<openusbio::Byte,260> request{};
        request[2] = 1;   // One interface, configuration index zero.
        request[10] = 2;  // 128 KiB maximum transfer size for interface 0, alternate 0.
        return request;
    }();
    if (!std::equal(input.begin(), input.end(), observed.begin(), observed.end())) {
        std::puts("USBIO configuration payload differs from the reference");
        return false;
    }

    usb_backend::Handle usb;
    if (!usb_backend::Initialize(device, &usb)) {
        std::printf("WinUsb_Initialize failed (%lu)\n", GetLastError());
        return false;
    }
    USB_CONFIGURATION_DESCRIPTOR config{};
    USB_INTERFACE_DESCRIPTOR iface{};
    UCHAR active = 0;
    constexpr UCHAR alternate = 0;
    ULONG bytes = 0;
    bool match =
        usb_backend::GetDescriptor(usb, USB_CONFIGURATION_DESCRIPTOR_TYPE, 0, 0,
            reinterpret_cast<PUCHAR>(&config), sizeof(config), &bytes) &&
        bytes == sizeof(config) && config.bNumInterfaces == 1 &&
        usb_backend::is_alternate_zero(usb, config) &&
        usb_backend::QueryInterfaceSettings(usb, alternate, &iface) && iface.bInterfaceNumber == 0 &&
        usb_backend::get_active_configuration(usb, active) &&
        active != 0 && active == config.bConfigurationValue;
    state().endpoints.reset();
    state().configuration_info.fill(0);
    if (match && state().bind_endpoints) {
        state().configuration_info[0] = 1;
        state().configuration_info[4] = iface.bNumEndpoints;
        state().configuration_info[8] = iface.bInterfaceNumber;
        state().configuration_info[9] = iface.bAlternateSetting;
        state().configuration_info[10] = iface.bInterfaceClass;
        state().configuration_info[11] = iface.bInterfaceSubClass;
        state().configuration_info[12] = iface.bInterfaceProtocol;
        state().configuration_info[13] = iface.bNumEndpoints;
        if (iface.bNumEndpoints > (state().configuration_info.size() - 264) / 16) match = false;
        for (UCHAR index = 0; match && index < iface.bNumEndpoints; ++index) {
            WINUSB_PIPE_INFORMATION pipe{};
            if (!usb_backend::QueryPipe(usb, alternate, index, &pipe) || pipe.PipeId == 0) {
                match = false;
                break;
            }
            state().endpoints.set(pipe.PipeId);
            const auto offset = 264 + 16 * index;
            state().configuration_info[offset] = static_cast<openusbio::Byte>(pipe.PipeType);
            state().configuration_info[offset + 6] = 0x40; // Captured USBIO maximum transfer size: 4 MiB.
            state().configuration_info[offset + 8] = static_cast<openusbio::Byte>(pipe.MaximumPacketSize);
            state().configuration_info[offset + 9] = static_cast<openusbio::Byte>(pipe.MaximumPacketSize >> 8);
            state().configuration_info[offset + 10] = pipe.PipeId;
            state().configuration_info[offset + 11] = pipe.Interval;
            state().configuration_info[offset + 12] = iface.bInterfaceNumber;
        }
    }
    usb_backend::Free(usb);
    std::printf("WinUSB configuration descriptor=%u active=%u alternate=%u match=%u\n",
        unsigned(config.bConfigurationValue), unsigned(active), unsigned(alternate), unsigned(match));
    return match;
}

inline std::optional<openusbio::legacy::Range> es1000_range(std::span<const openusbio::Byte> data) {
    if (data.size() == 8) return openusbio::legacy::decode_range(data);
    if (data.size() != 6) return {};
    std::array<openusbio::Byte,8> legacy_data{};
    std::ranges::copy(data, legacy_data.begin());
    return openusbio::legacy::decode_range(legacy_data);
}

inline bool es1000_control_allowed(const openusbio::ControlSetup& setup, std::span<const openusbio::Byte> data) {
    if (setup.request_type == 0xc0 && (setup.request == 0xd2 || (setup.request == 0xd1 && data.size() == 8)))
        return !setup.value && !setup.index && data.size() == 8;
    if (setup.request_type == 0x40 && !setup.value && !setup.index) {
        if (setup.request == 0xc4) return es1000_range(data).has_value();
        if (setup.request == 0xca && data.size() == 2) return data[0] == 0x1f && data[1] == 0;
    }
    return setup.request != 0xc3 && openusbio::legacy::allowed(setup, data);
}

inline openusbio::Result transfer_control(HANDLE device, const openusbio::ControlSetup& setup,
    std::span<openusbio::Byte> data) {
    usb_backend::Handle usb;
    if (!usb_backend::Initialize(device, &usb)) return {openusbio::Status::transport_error, GetLastError()};
    const WINUSB_SETUP_PACKET packet{setup.request_type, setup.request, setup.value, setup.index, setup.length};
    ULONG transferred = 0;
    const BOOL ok = usb_backend::ControlTransfer(usb, packet, data.data(), setup.length, &transferred, nullptr);
    const DWORD error = ok ? 0 : GetLastError();
    usb_backend::Free(usb);
    return {ok ? openusbio::Status::ok : openusbio::Status::transport_error, error, transferred};
}

inline openusbio::Result es1000_control(usb_backend::Handle usb, openusbio::ControlSetup setup,
                                       std::span<openusbio::Byte> data) {
    const auto sdk_size = data.size();
    std::array<openusbio::Byte,8> legacy_data{};
    if (setup.request_type == 0x40 && setup.request == 0xc4 && data.size() == 6) {
        std::ranges::copy(data, legacy_data.begin());
        data = legacy_data;
        setup.length = static_cast<std::uint16_t>(data.size());
    }
    ULONG bytes = 0;
    const WINUSB_SETUP_PACKET packet{setup.request_type, setup.request, setup.value, setup.index, setup.length};
    if (!usb_backend::ControlTransfer(usb, packet, data.data(), setup.length, &bytes, nullptr))
        return {openusbio::Status::transport_error, GetLastError()};
    if (data.size() != sdk_size && bytes != data.size())
        return {openusbio::Status::transport_error, ERROR_INVALID_DATA};
    return {openusbio::Status::ok, 0, std::min<std::size_t>(bytes, sdk_size)};
}

inline openusbio::Result es1000_startup_transfer(HANDLE file, const openusbio::ControlSetup& setup,
                                       std::span<openusbio::Byte> data) {
    usb_backend::Handle usb;
    if (!usb_backend::Initialize(file, &usb))
        return {openusbio::Status::transport_error, GetLastError()};
    const auto result = es1000_control(usb, setup, data);
    usb_backend::Free(usb);
    return result;
}

inline BOOL cleanup_control(HANDLE device, std::span<const openusbio::Byte> header,
    std::span<openusbio::Byte> data, LPDWORD returned, LPOVERLAPPED overlapped) {
    constexpr std::array<openusbio::Byte,4> indicator_off{0,0,0,15};
    constexpr std::array<openusbio::Byte,6> first_read{0,0,0x0c,0x14,0,0x40};
    constexpr std::array<openusbio::Byte,6> second_read{0,0,0x04,0x14,0,0x40};
    const std::array<std::span<const openusbio::Byte>,3> payloads{indicator_off, first_read, second_read};
    const auto decoded = openusbio::decode_control(openusbio::Ioctl::control_out, header, data.size());
    const auto step = state().next_cleanup_control;
    if (decoded && step < payloads.size() && !state().eeprom_remaining && !state().indicator_pending &&
        decoded->setup.request_type == 0x40 && !decoded->setup.value && !decoded->setup.index &&
        !decoded->flags && decoded->setup.request == (step == 0 ? 0xd6 : 0xc4) &&
        std::equal(data.begin(), data.end(), payloads[step].begin(), payloads[step].end())) {
        const auto result = transfer_control(device, decoded->setup, data);
        if (result.status != openusbio::Status::ok) {
            SetLastError(result.native_error);
            return FALSE;
        }
        if (result.transferred != data.size()) {
            SetLastError(ERROR_INVALID_DATA);
            return FALSE;
        }
        ++state().next_cleanup_control;
        state().indicator_pending = step == 0;
        state().eeprom_remaining = step == 0 ? 0 : 64;
        std::printf("Cleanup OUT control 0x%02X completed\n", unsigned(decoded->setup.request));
        return complete_inline(static_cast<DWORD>(result.transferred), returned, overlapped);
    }
    if (decoded) std::printf("Rejected cleanup OUT control 0x%02X\n", unsigned(decoded->setup.request));
    SetLastError(ERROR_NOT_SUPPORTED);
    return FALSE;
}

inline BOOL startup_control(HANDLE device, openusbio::Ioctl request,
    std::span<const openusbio::Byte> header, std::span<openusbio::Byte> data,
    LPDWORD returned, LPOVERLAPPED overlapped) {
    constexpr std::array<openusbio::Byte,15> requests{
        0xca, 0xc9, 0xd5, 0xd9, 0xc9, 0xd9, 0xcf, 0xc4, 0xc9, 0xd2, 0xd2, 0xd2, 0xd5, 0xc9, 0xd6};
    constexpr std::array<std::size_t,15> lengths{2, 8, 16, 4, 8, 4, 1, 6, 8, 8, 8, 8, 16, 8, 4};
    constexpr std::array<openusbio::Byte,6> eeprom_request{0,0,0,0,0x40,0};
    const auto decoded = openusbio::decode_control(request, header, data.size());
    const auto step = state().next_startup_control;
    if (decoded) {
        const auto& setup = decoded->setup;
        if (state().es1000_profile) {
            if (!decoded->flags && (!state().eeprom_remaining || setup.request_type == 0xc0) &&
                es1000_control_allowed(setup, data)) {
                const auto outcome = es1000_startup_transfer(device, setup, data);
                std::printf("ES-1000 startup control 0x%02X size=%zu bytes=%zu error=%u\n",
                            unsigned(setup.request), data.size(), outcome.transferred, outcome.native_error);
                if (outcome.status != openusbio::Status::ok) {
                    SetLastError(outcome.native_error);
                    return FALSE;
                }
                if (setup.request_type == 0x40 && setup.request == 0xc4 && outcome.transferred == data.size())
                    state().eeprom_remaining = es1000_range(data)->size;
                return complete_inline(static_cast<DWORD>(outcome.transferred), returned, overlapped);
            }
            if (setup.request_type == 0x40 && setup.request == 0xc4 && data.size() >= 6) {
                std::printf("Rejected ES-1000 C4 range: %02X%02X%02X%02X length=%02X%02X\n",
                            data[0], data[1], data[2], data[3], data[4], data[5]);
            } else {
                std::printf("Rejected ES-1000 control %02X/%02X (%zu bytes)\n",
                            unsigned(setup.request_type), unsigned(setup.request), data.size());
            }
            SetLastError(ERROR_NOT_SUPPORTED);
            return FALSE;
        }
        const bool output = step == 0 || step == 6 || step == 7 || step == 14;
        const bool expected = state().transfer_startup_controls && step < (state().run_indicator_sequence ? requests.size() : state().read_eeprom ? 14 : 6) &&
            setup.request == requests[step] && data.size() == lengths[step] &&
            (step < 8 || state().eeprom_remaining == 0) &&
            setup.request_type == (output ? 0x40 : 0xc0) &&
            !setup.value && !setup.index && !decoded->flags &&
            (step != 0 || (data[0] == 0x1f && data[1] == 0)) &&
            (step != 6 || data[0] == 1) &&
            (step != 7 || std::equal(eeprom_request.begin(), eeprom_request.end(), data.begin())) &&
            (step != 14 || (data[0] == 0 && data[1] == 0 && data[2] == 0 && data[3] == 32));

        if (expected) {
            const auto outcome = transfer_control(device, setup, data);
            const auto bytes = static_cast<DWORD>(outcome.transferred);
            const auto error = static_cast<DWORD>(outcome.native_error);
            std::printf("Startup control 0x%02X direction=%s bytes=%lu error=%lu\n",
                        unsigned(setup.request), setup.request_type == 0x40 ? "OUT" : "IN", bytes, error);
            if (outcome.status != openusbio::Status::ok) {
                SetLastError(error);
                return FALSE;
            }
            if (!complete_inline(bytes, returned, overlapped)) return FALSE;
            if (bytes == data.size()) {
                ++state().next_startup_control;
                if (step == 1 && data[0] == 0x01 && data[1] == 0xf7 &&
                    state().endpoints.count() == 4 && state().endpoints.test(0x01) && state().endpoints.test(0x03) &&
                    state().endpoints.test(0x82) && state().endpoints.test(0x84)) {
                    state().es1000_profile = true;
                    std::puts("Selected ES-1000 firmware 503 protocol for the XRGA SDK");
                }
                if (setup.request == 0xc4) state().eeprom_remaining = eeprom_length;
                if (setup.request == 0xd6) state().indicator_pending = true;
            }
            return TRUE;
        }
        if (request == openusbio::Ioctl::control_out)
            std::printf("Stopped before vendor OUT request 0x%02X (%zu bytes)\n",
                        unsigned(setup.request), data.size());
        else
            std::printf("Stopped before vendor IN request 0x%02X (%zu bytes)\n",
                        unsigned(setup.request), data.size());
    }
    SetLastError(ERROR_NOT_SUPPORTED);
    return FALSE;
}

inline BOOL WINAPI device_io_control(HANDLE device, DWORD code, LPVOID input,
    DWORD input_size, LPVOID output, DWORD output_size, LPDWORD returned,
    LPOVERLAPPED overlapped) {
    const auto request = static_cast<openusbio::Ioctl>(code);
    if (state().closing && !state().es1000_profile && device == state().reported_device && request == openusbio::Ioctl::control_out &&
        input && output && (returned || overlapped))
        return cleanup_control(device, {static_cast<const openusbio::Byte*>(input), input_size},
                               {static_cast<openusbio::Byte*>(output), output_size}, returned, overlapped);
    if ((state().opening || state().closing) && (returned || overlapped) &&
        openusbio::valid_layout(request, input_size, output_size)) {
        if (request == openusbio::Ioctl::driver_info_candidate && output) {
            const auto result = openusbio::reference_driver_info(
                {}, {static_cast<openusbio::Byte*>(output), output_size});
            if (!complete_inline(static_cast<DWORD>(result.transferred), returned, overlapped))
                return FALSE;
            if (!state().reported_device) state().reported_device = device;
            std::puts("Replied to USBIO 0x8094206C with the reference driver profile");
            return TRUE;
        }
        if (request == openusbio::Ioctl::configure && state().verify_configuration &&
            state().reported_device && device == state().reported_device && input &&
            matches_active_configuration(device, {static_cast<const openusbio::Byte*>(input), input_size})) {
            if (!complete_inline(0, returned, overlapped)) return FALSE;
            state().configured = true;
            std::puts("Completed USBIO 0x80942024 using the active WinUSB configuration");
            return TRUE;
        }
        if (state().configured && device == state().reported_device) {
            if (request == openusbio::Ioctl::get_device_parameters && state().reply_device_parameters && output) {
                std::copy(spot_parameters.begin(), spot_parameters.end(), static_cast<openusbio::Byte*>(output));
                if (!complete_inline(static_cast<DWORD>(spot_parameters.size()), returned, overlapped))
                    return FALSE;
                std::puts("Replied to USBIO 0x8094203C with the reference spot parameters");
                return TRUE;
            }
            if (request == openusbio::Ioctl::set_device_parameters && state().accept_device_parameters && input &&
                std::equal(spot_parameters.begin(), spot_parameters.end(), static_cast<const openusbio::Byte*>(input))) {
                // The SDK wrote back the same values. No diagnostic state needs updating.
                if (!complete_inline(0, returned, overlapped)) return FALSE;
                std::puts("Completed USBIO 0x80942040 for unchanged spot parameters");
                return TRUE;
            }
        }
        if (state().configured && state().bind_endpoints && device && input &&
            (request == openusbio::Ioctl::bind_pipe || request == openusbio::Ioctl::set_pipe_parameters)) {
            const auto pipe = std::find_if(state().pipes.begin(), state().pipes.end(),
                [device](const PipeHandle& entry) { return entry.handle == device; });
            if (pipe != state().pipes.end() && request == openusbio::Ioctl::bind_pipe) {
                const auto endpoint = *static_cast<const UCHAR*>(input);
                if (!pipe->endpoint && state().endpoints.test(endpoint)) {
                    if (!complete_inline(0, returned, overlapped)) return FALSE;
                    pipe->endpoint = endpoint;
                    std::printf("Bound SDK pipe to endpoint 0x%02X\n", unsigned(endpoint));
                    return TRUE;
                }
            }
            if (pipe != state().pipes.end() && request == openusbio::Ioctl::set_pipe_parameters &&
                state().set_pipe_parameters && (pipe->endpoint & 0x80) &&
                openusbio::le32({static_cast<const openusbio::Byte*>(input), input_size}, 0) == 0x00010000) {
                if (!complete_inline(0, returned, overlapped)) return FALSE;
                std::printf("Accepted short-transfer flag for SDK pipe 0x%02X\n", unsigned(pipe->endpoint));
                return TRUE;
            }
        }
        if (state().configured && state().get_configuration_info && device == state().reported_device &&
            request == openusbio::Ioctl::configuration_info && output) {
            std::copy(state().configuration_info.begin(), state().configuration_info.end(), static_cast<openusbio::Byte*>(output));
            if (!complete_inline(static_cast<DWORD>(state().configuration_info.size()), returned, overlapped)) return FALSE;
            std::puts("Replied to USBIO 0x80942050 from the active descriptors");
            return TRUE;
        }
        if (state().configured && state().get_configuration_info && device == state().reported_device && input && (output || !output_size) &&
            (request == openusbio::Ioctl::control_out ||
             (state().transfer_startup_controls && request == openusbio::Ioctl::control_in))) {
            return startup_control(device, request,
                {static_cast<const openusbio::Byte*>(input), input_size},
                {static_cast<openusbio::Byte*>(output), output_size}, returned, overlapped);
        }
        if (state().closing && request == openusbio::Ioctl::abort_pipe_candidate && device) {
            const auto pipe = std::find_if(state().pipes.begin(), state().pipes.end(),
                [device](const PipeHandle& entry) { return entry.handle == device; });
            if (pipe != state().pipes.end() && pipe->endpoint) {
                usb_backend::Handle usb;
                if (!usb_backend::Initialize(device, &usb)) return FALSE;
                const BOOL ok = usb_backend::AbortPipe(usb, pipe->endpoint);
                const DWORD error = ok ? 0 : GetLastError();
                usb_backend::Free(usb);
                std::printf("Cleanup abort endpoint 0x%02X error=%lu\n", unsigned(pipe->endpoint), error);
                if (!ok) {
                    SetLastError(error);
                    return FALSE;
                }
                return complete_inline(0, returned, overlapped);
            }
        }
        if (request == openusbio::Ioctl::unconfigure && state().emulate_unconfigure &&
            state().reported_device && device == state().reported_device) {
            // Clear logical bindings. WinUSB owns the physical USB configuration.
            if (!complete_inline(0, returned, overlapped)) return FALSE;
            state().configured = false;
            state().endpoints.reset();
            state().eeprom_remaining = 0;
            for (auto& pipe : state().pipes) {
                pipe.endpoint = 0;
            }
            std::puts("Completed USBIO 0x80942028 for the diagnostic device");
            return TRUE;
        }
    }
    return original_ioctl(device, code, input, input_size, output, output_size, returned, overlapped);
}


// Stage the whole set before modifying any IAT slots. Missing imports are
// permitted: other SDK revisions may not use that Win32 entry point.
class HookTransaction {
    struct Hook { void* volatile* slot; void* original; void* replacement; };
    std::array<Hook, 32> hooks{};
    std::size_t count = 0;
    HMODULE module;
    static bool exchange(const Hook& hook, void* value, bool& changed) {
        DWORD protection = 0, unused = 0;
        changed = false;
        if (!VirtualProtect(const_cast<void**>(hook.slot), sizeof(void*), PAGE_READWRITE, &protection))
            return false;
        InterlockedExchangePointer(hook.slot, value);
        changed = true;
        return VirtualProtect(const_cast<void**>(hook.slot), sizeof(void*), protection, &unused) != FALSE;
    }
public:
    explicit HookTransaction(HMODULE module) : module(module) {}
    template <class Function>
    bool stage(const char* function_name, Function replacement, Function& original,
               const char* dll = "KERNEL32.dll") {
        if (!module) return false;
        auto* base = reinterpret_cast<unsigned char*>(module);
        const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
        const auto* pe = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
        const auto rva = pe->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT].VirtualAddress;
        if (!rva) return true;
        const auto* entry = reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(base + rva);
        for (; entry->Name; ++entry) {
            if (_stricmp(reinterpret_cast<const char*>(base + entry->Name), dll) != 0 ||
                !entry->OriginalFirstThunk) continue;
            const auto* name = reinterpret_cast<const IMAGE_THUNK_DATA*>(base + entry->OriginalFirstThunk);
            auto* slot = reinterpret_cast<IMAGE_THUNK_DATA*>(base + entry->FirstThunk);
            for (; name->u1.AddressOfData; ++name, ++slot) {
                if (IMAGE_SNAP_BY_ORDINAL(name->u1.Ordinal)) continue;
                const auto* import = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(base + name->u1.AddressOfData);
                if (std::strcmp(import->Name, function_name) != 0) continue;
                if (count == hooks.size()) return false;
                original = reinterpret_cast<Function>(slot->u1.Function);
                hooks[count++] = {reinterpret_cast<void* volatile*>(&slot->u1.Function),
                    reinterpret_cast<void*>(original), reinterpret_cast<void*>(replacement)};
            }
        }
        return true;
    }
    bool commit() {
        static std::mutex gate;
        std::lock_guard lock(gate);
        std::size_t modified = 0;
        for (; modified < count; ++modified) {
            bool changed = false;
            if (!exchange(hooks[modified], hooks[modified].replacement, changed)) {
                if (changed) ++modified;
                while (modified) {
                    const auto& hook = hooks[--modified];
                    bool restored = false;
                    if (!exchange(hook, hook.original, restored))
                        OutputDebugStringA("OpenUSBIO: IAT rollback failed\n");
                }
                return false;
            }
        }
        return true;
    }
};
}
