#include "../sdk_usbio.hpp"
#include "live_transport.hpp"

static BOOL pipe_ok = FALSE;
static BOOL WINAPI pipe_op(WINUSB_INTERFACE_HANDLE, UCHAR) { return pipe_ok; }

int main() {
    using namespace xrga_transport;
    constexpr std::uint32_t calibration_offset = 0x0414;
    const auto pipe = reinterpret_cast<HANDLE>(static_cast<ULONG_PTR>(1));
    auto channel = std::make_shared<Channel>();
    channel->endpoint = 0x03;
    channel->session = std::make_shared<Session>();
    registry.push_back({pipe, channel});

    const std::array<openusbio::Byte, 4> value{1, 2, 3, 4};
    const openusbio::Byte acknowledgement = 0;
    const std::array<std::span<const openusbio::Byte>, 3> writes{
        value, std::span(&acknowledgement, 1), std::span(&acknowledgement, 1)};
    if (!channel->session->eeprom_overlay.begin_write(calibration_offset, static_cast<std::uint32_t>(value.size())))
        return 1;

    for (const auto bytes : writes) {
        const auto size = static_cast<DWORD>(bytes.size());
        DWORD written = 0;
        if (!write_file(pipe, bytes.data(), size, &written, nullptr) || written != size) {
            std::fprintf(stderr, "Calibration bulk write (%lu bytes) failed with Win32 error %lu\n",
                         size, GetLastError());
            return 1;
        }
    }

    std::array<openusbio::Byte, value.size()> readback{};
    channel->session->eeprom_overlay.apply(calibration_offset, readback);
    if (channel->session->eeprom_overlay.write_pending() || readback != value) return 1;
    auto other = std::make_shared<Channel>();
    other->endpoint = 0x03;
    other->session = std::make_shared<Session>();
    const auto other_pipe = reinterpret_cast<HANDLE>(static_cast<ULONG_PTR>(2));
    registry.push_back({other_pipe, other});
    std::array<openusbio::Byte,4> untouched{};
    other->session->eeprom_overlay.apply(calibration_offset, untouched);
    if (untouched != std::array<openusbio::Byte,4>{}) return 1;
    // Exercise the real IOCTL handlers without a device or SDK.
    usb_backend::LibUsbAbortPipe = usb_backend::LibUsbResetPipe = pipe_op;
    channel->usb.libusb = true;
    auto& state = *channel->session;
    const auto command = [&](openusbio::Ioctl op) {
        DWORD returned = 0;
        return device_io_control(pipe, static_cast<DWORD>(op), nullptr, 0, nullptr, 0, &returned, nullptr);
    };
    for (auto op : {openusbio::Ioctl::abort_pipe_candidate, openusbio::Ioctl::reset_pipe_candidate}) {
        channel->endpoint = 0x03;
        state.indicator_bytes = 32;
        if (!state.eeprom_overlay.begin_write(calibration_offset, 4) ||
            !state.eeprom_overlay.accept_write(std::array<openusbio::Byte,4>{9,9,9,9})) return 2;
        state.eeprom_offset = 100;
        state.eeprom_remaining = 64;
        pipe_ok = FALSE;
        if (command(op) || !state.eeprom_overlay.write_pending() || state.indicator_bytes != 32) return 3;
        pipe_ok = TRUE;
        channel->endpoint = 0x84;
        if (!command(op) || !state.eeprom_overlay.write_pending() || state.eeprom_remaining != 64) return 4;
        channel->endpoint = 0x03;
        if (!command(op) || state.eeprom_overlay.write_pending() || state.indicator_bytes ||
            state.eeprom_remaining != 64) return 5;
        readback.fill(0);
        state.eeprom_overlay.apply(calibration_offset, readback);
        if (readback != value) return 6;
        channel->endpoint = 0x82;
        if (!command(op) || state.eeprom_remaining || state.eeprom_offset) return 7;
        channel->endpoint = 0x03;
        if (!state.eeprom_overlay.begin_write(calibration_offset, 4)) return 8;
        for (auto bytes : writes)
            if (!state.eeprom_overlay.accept_write(bytes)) return 9;
    }
    discard_channels(channel->session);
    return lookup(pipe) || lookup(other_pipe) != other ? 1 : 0;
}
