#pragma once

#include <memory>
#include <mutex>
#include <vector>
#include "calibration_eeprom.hpp"

namespace xrga_transport {
struct Session {
    usbio_sdk::SessionState startup;
    std::mutex indicator_gate;
    std::size_t indicator_bytes = 0;
    std::mutex eeprom_gate;
    CalibrationEeprom eeprom_overlay;
    std::uint32_t eeprom_offset = 0;
    std::uint32_t eeprom_remaining = 0;
};
inline thread_local std::shared_ptr<Session> active_session;
struct Channel {
    std::shared_ptr<Session> session;
    HANDLE file = nullptr;
    usb_backend::Handle usb;
    UCHAR endpoint = 0;
    bool es1000 = false;
    bool stopped = false;
    std::mutex gate;

    ~Channel() {
        const DWORD error = GetLastError();
        if (usb) usb_backend::Free(usb);
        if (file) CloseHandle(file);
        SetLastError(error);
    }

    bool initialize(HANDLE sdk_handle, UCHAR address) {
        endpoint = address;
        const HANDLE process = GetCurrentProcess();
        return DuplicateHandle(process, sdk_handle, process, &file, 0, FALSE, DUPLICATE_SAME_ACCESS) &&
            usb_backend::Initialize(file, &usb);
    }

    void stop() {
        std::lock_guard lock(gate);
        stopped = true;
        if (endpoint & 0x80) usb_backend::AbortPipe(usb, endpoint);
    }
};

struct Entry {
    HANDLE sdk_handle = nullptr;
    std::shared_ptr<Channel> channel;
};

inline std::mutex registry_gate;
inline constexpr std::size_t max_indicator_bytes = 4096;
inline std::vector<Entry> registry;
inline decltype(&::GetOverlappedResult) original_get_result = &::GetOverlappedResult;
inline decltype(&::CancelIo) original_cancel_io = &::CancelIo;

inline std::shared_ptr<Channel> lookup(HANDLE handle) {
    std::lock_guard lock(registry_gate);
    for (const auto& entry : registry)
        if (entry.sdk_handle && entry.sdk_handle == handle) return entry.channel;
    return {};
}

inline void stop_reads(const std::shared_ptr<Session>& session) {
    std::lock_guard lock(registry_gate);
    for (const auto& entry : registry)
        if (entry.channel && entry.channel->session == session && (entry.channel->endpoint & 0x80))
            entry.channel->stop();
}

inline void discard_channels(const std::shared_ptr<Session>& session) {
    std::lock_guard lock(registry_gate);
    for (auto it = registry.begin(); it != registry.end();) {
        if (it->channel && it->channel->session == session) {
            it->channel->stop();
            it = registry.erase(it);
        } else ++it;
    }
}

inline bool publish_channels() {
    if (!active_session || !usbio_sdk::state().reported_device) return false;
    std::vector<Entry> entries;
    const auto add = [&](HANDLE sdk_handle, UCHAR endpoint) {
        auto channel = lookup(sdk_handle);
        if (!channel) {
            channel = std::make_shared<Channel>();
            channel->session = active_session;
            if (!channel->initialize(sdk_handle, endpoint)) return false;
        }
        if (!endpoint) channel->es1000 = usbio_sdk::state().es1000_profile;
        entries.push_back({sdk_handle, std::move(channel)});
        return true;
    };
    try {
        if (!add(usbio_sdk::state().reported_device, 0)) return false;
        for (const auto& pipe : usbio_sdk::state().pipes)
            if (pipe.handle && pipe.endpoint && !add(pipe.handle, pipe.endpoint)) return false;
        std::lock_guard lock(registry_gate);
        registry.reserve(registry.size() + entries.size());
        std::erase_if(registry, [&](const Entry& entry) {
            return entry.channel && entry.channel->session == active_session;
        });
        registry.insert(registry.end(), entries.begin(), entries.end());
        return true;
    } catch (const std::bad_alloc&) {
        SetLastError(ERROR_NOT_ENOUGH_MEMORY);
        return false;
    }
}

inline bool publish_button_channel(HANDLE device) {
    if (!active_session) return false;
    try {
        auto channel = std::make_shared<Channel>();
        channel->session = active_session;
        if (!channel->initialize(device, 0x84)) return false;
        std::lock_guard lock(registry_gate);
        registry.push_back({device, std::move(channel)});
        return true;
    } catch (const std::bad_alloc&) {
        SetLastError(ERROR_NOT_ENOUGH_MEMORY);
        return false;
    }
}

inline BOOL WINAPI close_handle(HANDLE device) {
    std::shared_ptr<Channel> channel;
    {
        std::lock_guard lock(registry_gate);
        auto it = std::find_if(registry.begin(), registry.end(), [&](const Entry& entry) {
            return entry.sdk_handle == device;
        });
        if (it != registry.end()) {
            channel = std::move(it->channel);
            registry.erase(it);
        }
    }
    if (channel) channel->stop();
    return usbio_sdk::close_handle(device);
}

inline BOOL read_eeprom(Channel& channel, LPVOID buffer, DWORD requested,
    LPDWORD returned, LPOVERLAPPED overlapped) {
    if (!requested || requested > channel.session->eeprom_remaining) {
        SetLastError(ERROR_INVALID_PARAMETER);
        return FALSE;
    }

    ULONG previous_timeout = 0;
    ULONG policy_size = sizeof(previous_timeout);
    if (!usb_backend::GetPipePolicy(channel.usb, channel.endpoint, PIPE_TRANSFER_TIMEOUT,
                              &policy_size, &previous_timeout)) return FALSE;
    ULONG timeout_ms = 5000;
    if (!usb_backend::SetPipePolicy(channel.usb, channel.endpoint, PIPE_TRANSFER_TIMEOUT,
                              sizeof(timeout_ms), &timeout_ms)) return FALSE;
    ULONG bytes = 0;
    const BOOL ok = usb_backend::ReadPipe(channel.usb, channel.endpoint, static_cast<PUCHAR>(buffer),
                                  requested, &bytes, nullptr);
    const DWORD error = ok ? 0 : GetLastError();
    usb_backend::SetPipePolicy(channel.usb, channel.endpoint, PIPE_TRANSFER_TIMEOUT,
                                             sizeof(previous_timeout), &previous_timeout);
    if (!ok) {
        SetLastError(error);
        return FALSE;
    }
    channel.session->eeprom_overlay.apply(channel.session->eeprom_offset, {static_cast<openusbio::Byte*>(buffer), bytes});
    channel.session->eeprom_offset += bytes;
    channel.session->eeprom_remaining -= bytes;
    return usbio_sdk::complete_inline(bytes, returned, overlapped);
}

inline BOOL WINAPI read_file(HANDLE device, LPVOID buffer, DWORD requested,
    LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto channel = lookup(device);
    if (!channel || (active_session == channel->session && (usbio_sdk::state().closing || (usbio_sdk::state().opening && channel->endpoint != 0x84))))
        return usbio_sdk::read_file(device, buffer, requested, returned, overlapped);
    if (!(channel->endpoint & 0x80) || !overlapped || !buffer || requested > 0x20000) {
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }

    std::lock_guard lock(channel->gate);
    if (channel->stopped) {
        SetLastError(ERROR_OPERATION_ABORTED);
        return FALSE;
    }
    if (channel->endpoint == 0x82) {
        std::lock_guard eeprom_lock(channel->session->eeprom_gate);
        if (channel->session->eeprom_remaining) return read_eeprom(*channel, buffer, requested, returned, overlapped);
    }
    const BOOL ok = usb_backend::ReadPipe(channel->usb, channel->endpoint,
        static_cast<PUCHAR>(buffer), requested, nullptr, overlapped);
    if (channel->endpoint == 0x84 && ok)
        SetLastError(ERROR_SUCCESS);
    if (ok && returned) return usb_backend::GetOverlappedResult(channel->usb, overlapped, returned, FALSE);
    if (returned) *returned = 0;
    return ok;
}

inline BOOL WINAPI get_result(HANDLE device, LPOVERLAPPED overlapped, LPDWORD returned, BOOL wait) {
    if (const auto channel = lookup(device))
        return usb_backend::GetOverlappedResult(channel->usb, overlapped, returned, wait);
    return original_get_result(device, overlapped, returned, wait);
}

inline BOOL WINAPI cancel_io(HANDLE device) {
    if (const auto channel = lookup(device)) return CancelIo(channel->file);
    return original_cancel_io(device);
}

inline constexpr std::uint32_t read_be32(std::span<const openusbio::Byte> bytes, std::size_t offset) {
    return (std::uint32_t(bytes[offset]) << 24) | (std::uint32_t(bytes[offset + 1]) << 16) |
        (std::uint32_t(bytes[offset + 2]) << 8) | bytes[offset + 3];
}

inline bool valid_indicator(std::span<const openusbio::Byte> data) {
    if (data.size() < 15 || data.size() > max_indicator_bytes) return false;
    const auto blocks = read_be32(data, 0);
    if (!blocks || blocks > (data.size() - 4) / 11) return false;
    std::size_t offset = 4;
    for (std::uint32_t block = 0; block < blocks; ++block) {
        if (data.size() - offset < 11) return false;
        const auto size = read_be32(data, offset);
        offset += 4;
        // The size covers the repeat count and one or more three-byte LED entries.
        if (size < 7 || size > data.size() - offset || (size - 4) % 3 != 0) return false;
        for (std::size_t i = offset + 4; i < offset + size; i += 3)
            if (data[i] & 0xc0) return false;
        offset += size;
    }
    return offset == data.size();
}

inline BOOL WINAPI write_file(HANDLE device, LPCVOID buffer, DWORD requested,
    LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto channel = lookup(device);
    if (!channel || (active_session == channel->session && (usbio_sdk::state().opening || usbio_sdk::state().closing)))
        return usbio_sdk::write_file(device, buffer, requested, returned, overlapped);
    if (channel->endpoint != 0x03 || !buffer || (!returned && !overlapped)) {
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }
    std::lock_guard pipe_lock(channel->gate);
    if (channel->stopped) {
        SetLastError(ERROR_OPERATION_ABORTED);
        return FALSE;
    }
    {
        std::lock_guard eeprom_lock(channel->session->eeprom_gate);
        if (channel->session->eeprom_overlay.write_pending()) {
            if (!channel->session->eeprom_overlay.accept_write({static_cast<const openusbio::Byte*>(buffer), requested})) {
                SetLastError(ERROR_NOT_SUPPORTED);
                return FALSE;
            }
            return usbio_sdk::complete_inline(requested, returned, overlapped);
        }
    }
    std::lock_guard sequence_lock(channel->session->indicator_gate);
    if (channel->stopped || !channel->session->indicator_bytes || requested != channel->session->indicator_bytes ||
        !valid_indicator({static_cast<const openusbio::Byte*>(buffer), requested})) {
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }
    ULONG timeout_ms = 2000;
    ULONG bytes = 0;
    if (!usb_backend::SetPipePolicy(channel->usb, channel->endpoint, PIPE_TRANSFER_TIMEOUT,
                              sizeof(timeout_ms), &timeout_ms) ||
        !usb_backend::WritePipe(channel->usb, channel->endpoint,
                          const_cast<PUCHAR>(static_cast<const UCHAR*>(buffer)), requested, &bytes, nullptr))
        return FALSE;
    channel->session->indicator_bytes = 0;
    if (bytes != requested) {
        SetLastError(ERROR_INVALID_DATA);
        return FALSE;
    }
    return usbio_sdk::complete_inline(bytes, returned, overlapped);
}

inline bool is_eeprom_read(std::span<const openusbio::Byte> payload) {
    constexpr std::uint32_t eeprom_size = usbio_sdk::eeprom_length;
    if (payload.size() != 6) return false;
    const auto offset = read_be32(payload, 0);
    const auto count = (std::uint32_t(payload[4]) << 8) | payload[5];
    return count != 0 && offset < eeprom_size && count <= eeprom_size - offset;
}

inline BOOL es1000_live_control(Channel& channel, const openusbio::DecodedControl& decoded,
                               std::span<openusbio::Byte> data, LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto& setup = decoded.setup;
    if (!decoded.flags && !setup.value && !setup.index && setup.request_type == 0x40 && setup.request == 0xc3) {
        std::lock_guard eeprom_lock(channel.session->eeprom_gate);
        const auto range = usbio_sdk::es1000_range(data);
        const bool accepted = range && !channel.session->eeprom_remaining && channel.session->eeprom_overlay.begin_write(range->offset, range->size);

        if (accepted)
            return usbio_sdk::complete_inline(static_cast<DWORD>(data.size()), returned, overlapped);
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }
    if (decoded.flags || !usbio_sdk::es1000_control_allowed(setup, data)) {
        SetLastError(ERROR_NOT_SUPPORTED);
        return FALSE;
    }

    std::lock_guard eeprom_lock(channel.session->eeprom_gate);
    if (setup.request_type == 0x40 && channel.session->eeprom_remaining) {
        SetLastError(ERROR_BUSY);
        return FALSE;
    }
    const auto outcome = usbio_sdk::es1000_control(channel.usb, setup, data);
    if (outcome.status != openusbio::Status::ok) {
        SetLastError(outcome.native_error);
        return FALSE;
    }
    if (setup.request_type == 0x40 && setup.request == 0xc4 && outcome.transferred == data.size()) {
        const auto range = *usbio_sdk::es1000_range(data);
        channel.session->eeprom_offset = range.offset;
        channel.session->eeprom_remaining = range.size;
    }
    return usbio_sdk::complete_inline(static_cast<DWORD>(outcome.transferred), returned, overlapped);
}

inline BOOL WINAPI device_io_control(HANDLE device, DWORD code, LPVOID input, DWORD input_size,
    LPVOID output, DWORD output_size, LPDWORD returned, LPOVERLAPPED overlapped) {
    const auto channel = lookup(device);
    if (!channel || (active_session == channel->session && (usbio_sdk::state().opening || usbio_sdk::state().closing))) {
        const BOOL ok = usbio_sdk::device_io_control(device, code, input, input_size,
                                                    output, output_size, returned, overlapped);
        // The SDK may start the interrupt read before I1_OpenDevice returns.
        if (ok && usbio_sdk::state().opening && code == static_cast<DWORD>(openusbio::Ioctl::bind_pipe) &&
            input && input_size == 1 && *static_cast<const UCHAR*>(input) == 0x84)
            return publish_button_channel(device);
        return ok;
    }

    const auto request = static_cast<openusbio::Ioctl>(code);
    if (openusbio::valid_layout(request, input_size, output_size) && (returned || overlapped)) {
        std::lock_guard lock(channel->gate);
        if (channel->stopped) {
            SetLastError(ERROR_OPERATION_ABORTED);
            return FALSE;
        }
        if (channel->endpoint && (request == openusbio::Ioctl::abort_pipe_candidate ||
                                  request == openusbio::Ioctl::reset_pipe_candidate)) {
            const auto interrupt = [&] {
                return request == openusbio::Ioctl::abort_pipe_candidate
                    ? usb_backend::AbortPipe(channel->usb, channel->endpoint)
                    : usb_backend::ResetPipe(channel->usb, channel->endpoint);
            };
            auto& session = *channel->session;
            if (channel->endpoint == 0x03) {
                std::scoped_lock lock(session.eeprom_gate, session.indicator_gate);
                if (!interrupt()) return FALSE;
                session.eeprom_overlay.cancel_write();
                session.indicator_bytes = 0;
            } else if (channel->endpoint == 0x82) {
                std::lock_guard lock(session.eeprom_gate);
                if (!interrupt()) return FALSE;
                session.eeprom_offset = 0;
                session.eeprom_remaining = 0;
            } else if (!interrupt()) return FALSE;
            return usbio_sdk::complete_inline(0, returned, overlapped);
        }

        if (!channel->endpoint && input && (output || !output_size) &&
            (request == openusbio::Ioctl::control_in || request == openusbio::Ioctl::control_out)) {
            const auto decoded = openusbio::decode_control(request,
                {static_cast<const openusbio::Byte*>(input), input_size}, output_size);
            if (decoded && channel->es1000)
                return es1000_live_control(*channel, *decoded,
                    {static_cast<openusbio::Byte*>(output), output_size}, returned, overlapped);
            if (decoded && !decoded->flags && !decoded->setup.value && !decoded->setup.index) {
                const auto& setup = decoded->setup;
                const bool trigger = setup.request_type == 0x40 && setup.request == 0xd4 && setup.length == 14;
                const bool read = setup.request_type == 0xc0 &&
                    ((setup.request == 0xc9 && setup.length == 8) ||
                     (setup.request == 0xd5 && setup.length == 16) ||
                     (setup.request == 0xd8 && setup.length == 4) ||
                     (setup.request == 0xd9 && setup.length == 4));
                const bool eeprom_read = setup.request_type == 0x40 && setup.request == 0xc4 &&
                    is_eeprom_read({static_cast<const openusbio::Byte*>(output), output_size});
                const bool indicator = setup.request_type == 0x40 && setup.request == 0xd6 && output_size == 4;
                std::unique_lock sequence_lock(channel->session->indicator_gate, std::defer_lock);
                std::uint32_t declared = 0;
                if (indicator) {
                    sequence_lock.lock();
                    declared = read_be32({static_cast<const openusbio::Byte*>(output), output_size}, 0);
                    if (channel->session->indicator_bytes || declared < 15 || declared > max_indicator_bytes) {
                        SetLastError(ERROR_NOT_SUPPORTED);
                        return FALSE;
                    }
                }
                const bool eeprom_write = setup.request_type == 0x40 && setup.request == 0xc3 &&
                    is_eeprom_read({static_cast<const openusbio::Byte*>(output), output_size});
                std::unique_lock eeprom_lock(channel->session->eeprom_gate, std::defer_lock);
                if (eeprom_read || eeprom_write) {
                    eeprom_lock.lock();
                    const auto payload = std::span<const openusbio::Byte>(
                        static_cast<const openusbio::Byte*>(output), output_size);
                    const auto offset = read_be32(payload, 0);
                    const auto count = (std::uint32_t(payload[4]) << 8) | payload[5];
                    if (channel->session->eeprom_remaining || channel->session->eeprom_overlay.write_pending()) {
                        SetLastError(ERROR_BUSY);
                        return FALSE;
                    }
                    if (eeprom_write) {
                        const bool accepted = channel->session->eeprom_overlay.begin_write(offset, count);
                        if (!accepted) {
                            SetLastError(ERROR_NOT_SUPPORTED);
                            return FALSE;
                        }
                        return usbio_sdk::complete_inline(output_size, returned, overlapped);
                    }
                }
                if (trigger || read || eeprom_read || indicator) {
                    const WINUSB_SETUP_PACKET packet{setup.request_type,setup.request,setup.value,setup.index,setup.length};
                    ULONG bytes = 0;
                    if (!usb_backend::ControlTransfer(channel->usb, packet, static_cast<PUCHAR>(output),
                                                setup.length, &bytes, nullptr)) {
                        const DWORD error = GetLastError();
                        SetLastError(error);
                        return FALSE;
                    }
                    if (indicator) {
                        if (bytes != output_size) {
                            SetLastError(ERROR_INVALID_DATA);
                            return FALSE;
                        }
                        channel->session->indicator_bytes = declared;
                    }
                    if (eeprom_read) {
                        if (bytes != output_size) {
                            SetLastError(ERROR_INVALID_DATA);
                            return FALSE;
                        }
                        const auto payload = std::span<const openusbio::Byte>(
                            static_cast<const openusbio::Byte*>(output), output_size);
                        channel->session->eeprom_offset = read_be32(payload, 0);
                        channel->session->eeprom_remaining = (std::uint32_t(payload[4]) << 8) | payload[5];
                    }
                    return usbio_sdk::complete_inline(bytes, returned, overlapped);
                }
            }
        }
    }
    SetLastError(ERROR_NOT_SUPPORTED);
    return FALSE;
}
}
