#pragma once

#include <algorithm>
#include <array>
#include <cstdint>
#include <optional>
#include <span>

namespace xrga_transport {
class CalibrationEeprom {
public:
    using Byte = std::uint8_t;

    bool begin_write(std::uint32_t offset, std::uint32_t length) {
        if (staged_ || length != value_.size()) return false;
        const auto slot = std::find(offsets_.begin(), offsets_.end(), offset);
        if (slot == offsets_.end()) return false;
        staged_ = static_cast<std::size_t>(slot - offsets_.begin());
        phase_ = 0;
        return true;
    }

    bool write_pending() const { return staged_.has_value(); }
    void cancel_write() { staged_.reset(); phase_ = 0; }

    bool accept_write(std::span<const Byte> data) {
        if (!staged_) return false;
        if (phase_ == 0) {
            if (data.size() != value_.size()) return false;
            std::copy(data.begin(), data.end(), value_.begin());
        } else if (data.size() != 1 || data[0] != 0) {
            return false;
        }
        if (++phase_ == 3) {
            overlay_[*staged_] = value_;
            staged_.reset();
        }
        return true;
    }

    void apply(std::uint32_t offset, std::span<Byte> data) const {
        for (std::size_t slot = 0; slot < overlay_.size(); ++slot) {
            if (!overlay_[slot]) continue;
            const auto& value = *overlay_[slot];
            for (std::size_t byte = 0; byte < value.size(); ++byte) {
                const auto address = offsets_[slot] + byte;
                if (address >= offset && address - offset < data.size())
                    data[address - offset] = value[byte];
            }
        }
    }

private:
    // Four-byte records written by the inspected SDK in x86/x64 reference captures.
    static constexpr std::array<std::uint32_t,12> offsets_{
        0x0000, 0x0414, 0x0418, 0x041c, 0x0420, 0x0424,
        0x0800, 0x0c14, 0x0c18, 0x0c1c, 0x0c20, 0x0c24};
    std::array<std::optional<std::array<Byte,4>>, offsets_.size()> overlay_{};
    std::optional<std::size_t> staged_;
    std::array<Byte,4> value_{};
    unsigned phase_ = 0;
};
}
