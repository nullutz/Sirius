// Load from isolated build output and exercise the real COM DLL without
// registering an extension, modifying HKCU, or launching an application.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shobjidl.h>
#include <cstdio>
#include <cwchar>
#include <bit>
#include "language.h"
#include <wrl/client.h>
using Microsoft::WRL::ComPtr;

#define REQUIRE(expr) do { if (!(expr)) { std::fprintf(stderr, "Menu smoke test failed on line %d: %s\n", __LINE__, #expr); return 1; } } while (0)

// The isolated fixture includes a second copy of this binary under the expected
// executable name. The callback can only signal the exact command requested.
int wmain(int argc, wchar_t** argv) {
    if (argc > 1) {
        REQUIRE((argc == 3 || argc == 5) && !wcscmp(argv[1], L"--command"));
        REQUIRE(wcslen(argv[2]) == 1 && argv[2][0] >= L'1' && argv[2][0] <= L'8');
        if (argv[2][0] == L'1' || argv[2][0] == L'2') {
            REQUIRE(argc == 5 && !wcscmp(argv[3], L"--observed"));
            wchar_t observed[2]{};
            REQUIRE(GetEnvironmentVariableW(L"SIRIUS_SMOKE_OBSERVED",observed,ARRAYSIZE(observed)) == 1);
            REQUIRE(!wcscmp(observed,argv[4]));
        } else REQUIRE(argc == 3);
        wchar_t eventName[128];
        DWORD len = GetEnvironmentVariableW(L"SIRIUS_SMOKE_EVENT",eventName,ARRAYSIZE(eventName));
        REQUIRE(len > 0 && len < ARRAYSIZE(eventName));
        REQUIRE(eventName[len-1] == argv[2][0]);
        HANDLE ready = OpenEventW(EVENT_MODIFY_STATE,FALSE,eventName);
        REQUIRE(ready && SetEvent(ready));
        CloseHandle(ready);
        return 0;
    }
    REQUIRE(SUCCEEDED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED)));
    HMODULE menu = LoadLibraryExW(L"SiriusMenu.dll",nullptr,
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    REQUIRE(menu != nullptr);
    auto canUnload = std::bit_cast<decltype(&DllCanUnloadNow)>(GetProcAddress(menu,"DllCanUnloadNow"));
    auto getClass = std::bit_cast<decltype(&DllGetClassObject)>(GetProcAddress(menu,"DllGetClassObject"));
    REQUIRE(canUnload && getClass);
    const GUID root = {0x181c59fb,0x5ce9,0x4f5a,{0xbc,0x2a,0x48,0x0d,0x1f,0x92,0x7f,0x53}};
    REQUIRE(canUnload() == S_OK);
    {
        ComPtr<IClassFactory> factory;
        REQUIRE(getClass(GUID_NULL, IID_PPV_ARGS(&factory)) == CLASS_E_CLASSNOTAVAILABLE);
        REQUIRE(getClass(root, IID_PPV_ARGS(&factory)) == S_OK);
        REQUIRE(canUnload() == S_FALSE);
        ComPtr<IExplorerCommand> command;
        REQUIRE(factory->CreateInstance(nullptr, IID_PPV_ARGS(&command)) == S_OK);
        EXPCMDFLAGS flags{};
        REQUIRE(command->GetFlags(&flags) == S_OK && flags == ECF_HASSUBCOMMANDS);
        PWSTR text = nullptr;
        REQUIRE(command->GetTitle(nullptr, &text) == S_OK && wcscmp(text,L"Sirius Workspace") == 0);
        CoTaskMemFree(text);
        REQUIRE(command->GetIcon(nullptr, &text) == S_OK && wcsstr(text,L"\\sirius-app.exe,0"));
        CoTaskMemFree(text);
        REQUIRE(command->Invoke(nullptr,nullptr) == E_ACCESSDENIED);
        ComPtr<IEnumExplorerCommand> e, copy;
        REQUIRE(command->EnumSubCommands(&e) == S_OK);
        REQUIRE(e->Skip(3) == S_OK);
        REQUIRE(e->Clone(&copy) == S_OK);
        REQUIRE(copy->Skip(5) == S_OK);
        REQUIRE(copy->Skip(1) == S_FALSE);
        REQUIRE(e->Reset() == S_OK);
        ULONG count = 0;
        IExplorerCommand* items[9]{};
        REQUIRE(e->Next(9,items,&count) == S_FALSE && count == 8);
        constexpr ULONG ids[] = {1,2,3,4,5,6,8,7};
        const auto lang = menu_language();
        for (ULONG i = 0; i < count; ++i) {
            auto* cmd = items[i];
            GUID id{};
            EXPCMDSTATE state{};
            REQUIRE(cmd->GetCanonicalName(&id) == S_OK && id.Data1 == root.Data1 + ids[i]);
            REQUIRE(cmd->GetFlags(&flags) == S_OK && flags == ECF_DEFAULT);
            REQUIRE(cmd->EnumSubCommands(&copy) == E_NOTIMPL);
            REQUIRE(cmd->GetState(nullptr, FALSE, &state) == S_OK);
            REQUIRE(state == ECS_ENABLED || (i == 5 && state == ECS_DISABLED));
            if (state == ECS_DISABLED) {
                REQUIRE(cmd->Invoke(nullptr,nullptr) == E_ACCESSDENIED);
            } else {
                wchar_t eventName[128];
                REQUIRE(swprintf_s(eventName, L"Local\\SiriusMenu.Test.%lu.%lu", GetCurrentProcessId(), ids[i])>0);
                HANDLE ready = CreateEventW(nullptr,TRUE,FALSE,eventName);
                REQUIRE(ready && GetLastError() != ERROR_ALREADY_EXISTS);
                REQUIRE(SetEnvironmentVariableW(L"SIRIUS_SMOKE_EVENT",eventName));
                if (i < 2) {
                    REQUIRE(cmd->GetTitle(nullptr, &text) == S_OK && text && *text);
                    const bool observed = !wcscmp(text,menu_text[0][lang]) || !wcscmp(text,menu_text[2][lang]);
                    CoTaskMemFree(text);
                    REQUIRE(SetEnvironmentVariableW(L"SIRIUS_SMOKE_OBSERVED",observed ? L"1" : L"0"));
                }
                REQUIRE(cmd->Invoke(nullptr,nullptr) == S_OK);
                REQUIRE(WaitForSingleObject(ready,3000) == WAIT_OBJECT_0);
                CloseHandle(ready);
                REQUIRE(SetEnvironmentVariableW(L"SIRIUS_SMOKE_EVENT",nullptr));
                if (i < 2) REQUIRE(SetEnvironmentVariableW(L"SIRIUS_SMOKE_OBSERVED",nullptr));
            }
            REQUIRE(cmd->GetTitle(nullptr, &text) == S_OK && text && *text);
            if (i == 0) REQUIRE(!wcscmp(text,menu_text[0][lang]) || !wcscmp(text,menu_text[1][lang]));
            else if (i == 1) REQUIRE(!wcscmp(text,menu_text[2][lang]) || !wcscmp(text,menu_text[3][lang]));
            else REQUIRE(wcscmp(text,menu_text[ids[i] + 1][lang]) == 0);
            CoTaskMemFree(text);
            cmd->Release();
        }
    }
    REQUIRE(canUnload() == S_OK);
    REQUIRE(FreeLibrary(menu));
    CoUninitialize();
    std::puts("SiriusMenu COM smoke test passed (one root, eight leaves, no registration).");
    return 0;
}
