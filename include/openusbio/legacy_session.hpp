#pragma once
#include "openusbio/core.hpp"

namespace openusbio::legacy {
// Profile observed with EyeOne64 on Rev E instruments, not a claim about
// the EEPROM size or supported modes of genuine Rev A-D hardware.
inline constexpr std::size_t eeprom_window = 0x2000;
inline constexpr std::size_t sample_bytes = 256;
struct Range { std::uint32_t offset; std::uint16_t size; };

inline std::optional<Range> decode_range(std::span<const Byte> data) {
    if (data.size() != 8) return {};
    const auto offset = (std::uint32_t(data[0]) << 24) |
        (std::uint32_t(data[1]) << 16) | (std::uint32_t(data[2]) << 8) | data[3];
    const auto size = std::uint16_t((std::uint16_t(data[4]) << 8) | data[5]);
    if (!size || offset >= eeprom_window || size > eeprom_window - offset) return {};
    return Range{offset, size}; // Preserve trailing wire bytes, not interpreted here.
}

inline bool allowed(const ControlSetup& s, std::span<const Byte> data) {
    if (s.value || s.index || s.length != data.size()) return false;
    if (s.request_type == 0xc0)
        return ((s.request == 0xc2 || s.request == 0xc9) && data.size() == 8) ||
               (s.request == 0xd1 && data.size() == 6);
    if (s.request_type != 0x40) return false;
    switch (s.request) {
    case 0xc0: return data.empty();
    case 0xc1: return data.size() == 8;
    case 0xc3: case 0xc4: return decode_range(data).has_value();
    case 0xca: return data.size() == 1 && data[0] == 0x1f;
    case 0xcf: return data.size() == 1 && (data[0] == 1 || data[0] == 2);
    default: return false;
    }
}

// Bounded, session-local copy-on-write. Never issue C3 or replay captured
// writes to the instrument. The per-block length mapping is from the
// Rev E Legacy Ambient, Spot, Strip and Emission captures.
class VolatileEeprom {
public:
    bool begin(Range r) {
        if (pending_) return false;
        const auto it = std::find_if(ranges.begin(), ranges.end(), [&](Range v) {
            return v.offset == r.offset && v.size == r.size;
        });
        if (it == ranges.end()) return false;
        pending_ = r;
        phase_ = 0;
        return true;
    }
    bool pending() const { return pending_.has_value(); }
    void cancel() { pending_.reset(); phase_ = 0; }
    bool write(std::span<const Byte> data) {
        if (!pending_) return false;
        if (phase_ == 0) {
            if (data.size() != pending_->size) return false;
            std::copy(data.begin(), data.end(), staging_.begin());
        } else if (data.size() != 1 || data[0] != 0) return false;
        if (++phase_ == 3) {
            const auto r = *pending_;
            for (std::size_t i = 0; i < r.size; ++i) {
                values_[r.offset + i] = staging_[i];
                present_[r.offset + i] = true;
            }
            cancel();
        }
        return true;
    }
    void apply(std::uint32_t offset, std::span<Byte> data) const {
        if (offset >= values_.size()) return;
        const auto count = std::min(data.size(), values_.size() - offset);
        for (std::size_t i = 0; i < count; ++i)
            if (present_[offset + i]) data[i] = values_[offset + i];
    }
private:
    // Mirrored usage-log blocks: eight 256-byte and two 40-byte writes.
    static constexpr std::array<Range,10> ranges{{
        {0x000,256}, {0x100,256}, {0x200,256}, {0x300,256}, {0x400,40},
        {0x800,256}, {0x900,256}, {0xa00,256}, {0xb00,256}, {0xc00,40}
    }};
    std::array<Byte,eeprom_window> values_{};
    std::array<bool,eeprom_window> present_{};
    std::array<Byte,256> staging_{};
    std::optional<Range> pending_;
    unsigned phase_ = 0;
};

// Portable synchronous reference implementation. A Windows frontend must
// separately provide real OVERLAPPED semantics and independent pending reads.
// Not thread-safe; do not hold a global lock across blocking USB transfers.
class Session {
public:
    explicit Session(Transport& t) : transport_(t) {}
    Session(const Session&) = delete;
    Session& operator=(const Session&) = delete;

    bool reading_eeprom() const { return pending_read_.has_value(); }
    bool writing_eeprom() const { return eeprom_.pending(); }

    Result control(Ioctl code, std::span<const Byte> header, std::span<Byte> data) {
        const auto d = decode_control(code, header, data.size());
        if (!d) return {Status::invalid_request};
        const auto& s = d->setup;
        if (d->flags || !allowed(s, data)) return {Status::unsupported};
        const bool out = s.request_type == 0x40;
        if (out && (pending_read_ || eeprom_.pending())) return {Status::unsupported};
        if (out && s.request == 0xc3) {
            if (!eeprom_.begin(*decode_range(data))) return {Status::unsupported};
            return {Status::ok, 0, data.size()};
        }
        const auto range = out && s.request == 0xc4 ? decode_range(data) : std::optional<Range>{};
        auto result = transport_.control(s, data);
        if (result.status == Status::ok && result.transferred > data.size())
            return {Status::transport_error};
        if (range && result.status == Status::ok && result.transferred == data.size())
            pending_read_ = *range;
        return result;
    }

    Result read(Byte endpoint, std::span<Byte> data) {
        if (endpoint != 0x82 && endpoint != 0x84) return {Status::unsupported};
        if (endpoint == 0x82 && eeprom_.pending()) return {Status::unsupported};
        if (endpoint == 0x82 && pending_read_ && data.size() > pending_read_->size)
            return {Status::invalid_request};
        auto result = transport_.read(endpoint, data);
        if (result.status != Status::ok) return result;
        if (result.transferred > data.size()) return {Status::transport_error};
        if (endpoint == 0x82 && pending_read_) {
            eeprom_.apply(pending_read_->offset, data.first(result.transferred));
            pending_read_->offset += static_cast<std::uint32_t>(result.transferred);
            pending_read_->size -= static_cast<std::uint16_t>(result.transferred);
            if (!pending_read_->size) pending_read_.reset();
        }
        // Preserve the actual spectral stream. Do not frame, segment, average,
        // equalize counts per patch, or synthesize Zebra Ruler positions.
        return result;
    }

    Result write(Byte endpoint, std::span<const Byte> data) {
        if (endpoint != 0x03 || !eeprom_.write(data)) return {Status::unsupported};
        return {Status::ok, 0, data.size()};
    }

    Result abort(Byte endpoint) {
        if (endpoint == 0x03 && eeprom_.pending()) {
            eeprom_.cancel();
            return {Status::ok};
        }
        if (endpoint != 0x82 && endpoint != 0x84) return {Status::unsupported};
        auto result = transport_.abort(endpoint);
        if (endpoint == 0x82 && result.status == Status::ok) pending_read_.reset();
        return result;
    }
private:
    Transport& transport_;
    VolatileEeprom eeprom_;
    std::optional<Range> pending_read_;
};
} // namespace openusbio::legacy
