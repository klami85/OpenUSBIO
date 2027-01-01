#include <windows.h>
#include <cstdio>
#include <cwchar>
#include <iterator>

namespace {
constexpr const char* names[]{
#include "export_names.inc"
};
}

int wmain(int argc, wchar_t** argv) {
    const bool detect = argc == 3 && !std::wcscmp(argv[2], L"--detect");
    if (argc != 2 && !detect) {
        std::fputs("Usage: openusbio_legacy_check ABSOLUTE_DLL_PATH [--detect]\n", stderr);
        return 1;
    }
    const auto sdk = LoadLibraryExW(argv[1], nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
                                                     LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!sdk) {
        std::fprintf(stderr, "LoadLibraryExW failed: %lu\n", GetLastError());
        return 1;
    }
    for (WORD i = 0; i < std::size(names); ++i) {
        const auto by_name = GetProcAddress(sdk, names[i]);
        const auto by_ordinal = GetProcAddress(sdk, MAKEINTRESOURCEA(i + 3));
        if (!by_name || by_name != by_ordinal) {
            std::fprintf(stderr, "Export mismatch at %u (%s)\n", unsigned(i + 3), names[i]);
            return 1;
        }
    }
    std::printf("Verified %zu exports by name and ordinal\n", std::size(names));
    if (detect) {
        // Verified on the pinned reference: no arguments, 32-bit SDK result.
        const auto entry = GetProcAddress(sdk, MAKEINTRESOURCEA(14));
        if (!entry) return 1;
        const auto connected = reinterpret_cast<int (*)()>(entry);
        const int result = connected();
        std::printf("I1_IsConnected returned %d\n", result);
        return result == 0 ? 0 : result == 2 ? 2 : 1;
    }
}
