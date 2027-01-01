#pragma once
#include <string>
#include "backend_selection.hpp"

struct ProxyConfig {
    bool valid = true;
    std::wstring original_library;
};

bool sibling_path(wchar_t (&path)[32768], const wchar_t *name);
const ProxyConfig &settings() {
    static const ProxyConfig config = [] {
        ProxyConfig c;
        wchar_t path[32768];
        if (!sibling_path(path, L"OpenUSBIO.ini")) {
            c.valid = false;
            return c;
        }
        auto read = [&](const wchar_t *section, const wchar_t *key, const wchar_t *fallback) {
            wchar_t value[256];
            DWORD n = GetPrivateProfileStringW(section, key, fallback, value, 256, path);
            if (n >= 255)
                c.valid = false;
            std::wstring s(value, n);
            auto first = s.find_first_not_of(L" \t");
            return first == s.npos ? std::wstring{} : s.substr(first, s.find_last_not_of(L" \t") - first + 1);
        };
#ifdef OPENUSBIO_LEGACY_FRONTEND
        constexpr auto library_key = sizeof(void*) == 8 ? L"LegacyOriginalLibrary64" : L"LegacyOriginalLibrary32";
#else
        constexpr auto library_key = sizeof(void*) == 8 ? L"OriginalLibrary64" : L"OriginalLibrary32";
#endif
        c.original_library = read(L"SDK", library_key, L"");
        const auto valid_library = [](const std::wstring& name) {
            return name.empty() || (name.size() > 4 && !_wcsicmp(name.c_str() + name.size() - 4, L".dll") &&
                                    name.find_first_of(L"\\/:\"<>|?*") == name.npos);
        };
        c.valid &= valid_library(c.original_library);
        if (!c.valid)
            OutputDebugStringW(L"OpenUSBIO: invalid INI configuration\n");
        return c;
    }();
    return config;
}
