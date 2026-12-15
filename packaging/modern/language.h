#pragma once
#include <windows.h>

// Generated in the temporary build directory, in the Rust catalog column order.
inline constexpr PCWSTR menu_text[10][8] = {
#include <sirius_menu_labels.inc>
};

inline unsigned menu_language() noexcept {
    WCHAR saved[16]{};
    DWORD size = sizeof(saved);
    constexpr PCWSTR tags[] = {L"zh-CN", L"en", L"zh-TW", L"ja", L"fr", L"de", L"es", L"ar"};
    if (RegGetValueW(HKEY_CURRENT_USER, L"Software\\SiriusWorkspace", L"Language",
                     RRF_RT_REG_SZ, nullptr, saved, &size) == ERROR_SUCCESS) {
        for (unsigned i = 0; i < ARRAYSIZE(tags); ++i)
            if (!_wcsicmp(saved, tags[i])) return i;
    }
    const LANGID ui = GetUserDefaultUILanguage();
    switch (PRIMARYLANGID(ui)) {
    case LANG_CHINESE:
        switch (SUBLANGID(ui)) {
        case SUBLANG_CHINESE_TRADITIONAL:
        case SUBLANG_CHINESE_HONGKONG:
        case SUBLANG_CHINESE_MACAU:
            return 2;
        default: return 0;
        }
    case LANG_JAPANESE: return 3;
    case LANG_FRENCH: return 4;
    case LANG_GERMAN: return 5;
    case LANG_SPANISH: return 6;
    case LANG_ARABIC: return 7;
    default: return 1;
    }
}
