#pragma once
#include <string_view>

enum class Backend { automatic, winusb, libusb };

constexpr Backend configured_backend(std::wstring_view value) {
    if (value == L"WinUSB") return Backend::winusb;
    if (value == L"LibUSB") return Backend::libusb;
    return Backend::automatic;
}

inline Backend service_backend(const wchar_t* service) {
    if (!_wcsicmp(service, L"WinUSB")) return Backend::winusb;
    if (!_wcsicmp(service, L"libusb0")) return Backend::libusb;
    return Backend::automatic;
}

constexpr bool accepts_backend(Backend configured, Backend actual) {
    return actual != Backend::automatic &&
        (configured == Backend::automatic || configured == actual);
}
