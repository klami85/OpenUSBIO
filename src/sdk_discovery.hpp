#pragma once

#include <setupapi.h>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <iterator>
#include <new>
#include <vector>

namespace usbio_sdk {
inline constexpr GUID legacy_guid{0x989d6515,0xe122,0x4442,{0xa3,0x57,0x75,0x14,0x57,0xf1,0x02,0xa5}};
inline constexpr GUID winusb_guid{0xdee824ef,0x729b,0x4a0e,{0x9c,0x14,0xb7,0x11,0x7d,0x33,0xa8,0x17}};
inline decltype(&::GetProcAddress) original_get_proc_address = &::GetProcAddress;
inline HMODULE setupapi_module = nullptr;
} // namespace usbio_sdk
