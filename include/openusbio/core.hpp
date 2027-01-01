#pragma once
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>

namespace openusbio {
enum class Ioctl : std::uint32_t {
    configure=0x80942024, unconfigure=0x80942028,
    control_in=0x80942032, control_out=0x80942035,
    get_device_parameters=0x8094203c, set_device_parameters=0x80942040,
    configuration_info=0x80942050, driver_info_candidate=0x8094206c,
    bind_pipe=0x80942078, reset_pipe_candidate=0x80942080,
    abort_pipe_candidate=0x80942084, set_pipe_parameters=0x80942090
};
struct Layout { Ioctl code; std::size_t input; std::optional<std::size_t> output; };
inline constexpr std::array<Layout,12> layouts{{
    {Ioctl::configure,260,0}, {Ioctl::unconfigure,0,0},
    {Ioctl::control_in,18,std::nullopt}, {Ioctl::control_out,18,std::nullopt},
    {Ioctl::get_device_parameters,0,8}, {Ioctl::set_device_parameters,8,0},
    {Ioctl::configuration_info,0,776}, {Ioctl::driver_info_candidate,0,12},
    {Ioctl::bind_pipe,1,0}, {Ioctl::reset_pipe_candidate,0,0},
    {Ioctl::abort_pipe_candidate,0,0}, {Ioctl::set_pipe_parameters,4,0}
}};
constexpr bool valid_layout(Ioctl code, std::size_t in, std::size_t out) noexcept {
    for (const auto& layout : layouts)
        if (layout.code == code)
            return in == layout.input && (layout.output ? out == *layout.output : out <= 65535);
    return false;
}
using Byte = std::uint8_t;
constexpr std::uint16_t le16(std::span<const Byte> b, std::size_t p) noexcept {
    return static_cast<std::uint16_t>(b[p] | (std::uint16_t(b[p+1]) << 8));
}
constexpr std::uint32_t le32(std::span<const Byte> b, std::size_t p) noexcept {
    return std::uint32_t(le16(b,p)) | (std::uint32_t(le16(b,p+2)) << 16);
}
struct ControlSetup {
    Byte request_type, request;
    std::uint16_t value, index, length;
};
struct DecodedControl { ControlSetup setup; std::uint32_t flags; };
inline std::optional<DecodedControl> decode_control(Ioctl code, std::span<const Byte> header,
                                                     std::size_t data_length) noexcept {
    if ((code != Ioctl::control_in && code != Ioctl::control_out) ||
        !valid_layout(code,header.size(),data_length)) return std::nullopt;
    const auto flags = le32(header,0);
    const auto type = le32(header,4);
    const auto recipient = le32(header,8);
    // Initial subset: standard USB class/vendor types, defined recipient values,
    // no nonzero legacy reserved bits. Unknown variants must not reach hardware.
    if ((type != 1 && type != 2) || recipient > 3 || header[12] != 0) return std::nullopt;
    const auto request_type = static_cast<Byte>((code == Ioctl::control_in ? 0x80 : 0)
                                               | (type << 5) | recipient);
    return DecodedControl{{request_type,header[13],le16(header,14),le16(header,16),
                           static_cast<std::uint16_t>(data_length)},flags};
}

enum class Status { ok, invalid_request, unsupported, transport_error };
struct Result {
    Status status;
    std::uint32_t native_error = 0;
    std::size_t transferred = 0;
};
// Response observed for the reference EyeOne driver profile on Windows 10.
inline Result reference_driver_info(std::span<const Byte> input, std::span<Byte> output) {
    constexpr std::array<Byte,12> info{0x30,0x02,0x28,0x02,0x23,0x05,0,0,0,0,0,0};
    if (!valid_layout(Ioctl::driver_info_candidate,input.size(),output.size()))
        return {Status::invalid_request};
    std::copy(info.begin(),info.end(),output.begin());
    return {Status::ok,0,info.size()};
}
// First, synchronous slice only. Async completion belongs in a separate layer.
class Transport {
public:
    virtual ~Transport() = default;
    virtual Result control(const ControlSetup&, std::span<Byte>) = 0;
    virtual Result read(Byte endpoint, std::span<Byte>) = 0;
    virtual Result write(Byte endpoint, std::span<const Byte>) = 0;
    virtual Result abort(Byte endpoint) = 0;
    virtual Result reset(Byte endpoint) = 0;
};
inline Result dispatch_control(Transport& transport, Ioctl code,
                               std::span<const Byte> header, std::span<Byte> data) {
    auto decoded = decode_control(code,header,data.size());
    if (!decoded) return {Status::invalid_request};
    // Unknown USBIO flags/short-packet policy are not silently ignored.
    if (decoded->flags != 0) return {Status::unsupported};
    return transport.control(decoded->setup,data);
}
}
