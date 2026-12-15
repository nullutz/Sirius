// In-proc extension hosted by Windows' COM surrogate. No shell selection data
// crosses the process boundary. Send a fixed desktop verb and, for a dynamic
// label, the bit used to choose its title.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shobjidl.h>
#include <shlwapi.h>
#include <strsafe.h>
#include <new>

extern "C" IMAGE_DOS_HEADER __ImageBase;

namespace {
constexpr GUID root_id = {0x181c59fb,0x5ce9,0x4f5a,{0xbc,0x2a,0x48,0x0d,0x1f,0x92,0x7f,0x53}};
constexpr ULONG entries = 8;
constexpr ULONG commands[entries] = {1,2,3,4,5,6,8,7};
LONG active = 0;

HMODULE module() noexcept {
    return reinterpret_cast<HMODULE>(&__ImageBase);
}

DWORD snapshot() noexcept {
    DWORD bits = 0, length = sizeof(bits);
    LSTATUS result = RegGetValueW(HKEY_CURRENT_USER, L"Software\\SiriusWorkspace", L"MenuState",
                                  RRF_RT_REG_DWORD, nullptr, &bits, &length);
    if (result != ERROR_SUCCESS) return 0;
    // Lock and undo survive restart, temporary panel visibility does not.
    // A forced exit can leave an old bit in the last published snapshot.
    if (bits & 1) {
        HANDLE owner = OpenMutexW(SYNCHRONIZE, FALSE, L"Local\\SiriusWorkspace.Main.v1");
        if (!owner) bits &= ~1UL;
        else CloseHandle(owner);
    }
    return bits;
}

constexpr PCWSTR label(ULONG command, DWORD state) noexcept {
    switch (command) {
    case 0: return L"Sirius Workspace";
    case 1: return (state & 1) ? L"显示全部面板" : L"隐藏全部面板";
    case 2: return (state & 2) ? L"解锁布局" : L"锁定布局";
    case 3: return L"新建分组";
    case 4: return L"添加文件夹面板…";
    case 5: return L"一键整理桌面";
    case 6: return L"撤销上次操作";
    case 7: return L"设置…";
    case 8: return L"切换工作空间…";
    default: return nullptr;
    }
}

// No search-path lookup, registry command string, or shell parser.
HRESULT executable(wchar_t (&path)[32768]) noexcept {
    const DWORD n = GetModuleFileNameW(module(), path, ARRAYSIZE(path));
    if (n == 0 || n >= ARRAYSIZE(path)) return HRESULT_FROM_WIN32(ERROR_BAD_PATHNAME);
    wchar_t* slash = wcsrchr(path, L'\\');
    if (!slash) return HRESULT_FROM_WIN32(ERROR_BAD_PATHNAME);
    slash[1] = L'\0';
    return StringCchCatW(path, ARRAYSIZE(path), L"sirius-app.exe");
}

void CALLBACK dispatch(PTP_CALLBACK_INSTANCE, void* context) noexcept {
    wchar_t path[32768], line[32768];
    const ULONG request = PtrToUlong(context);
    const ULONG id = request & 0xff;
    if (id >= 1 && id <= entries && SUCCEEDED(executable(path))) {
        const HRESULT hr = id == 1 || id == 2
            ? StringCchPrintfW(line, ARRAYSIZE(line), L"\"%s\" --command %lu --observed %lu",
                               path, id, (request >> 8) & 1UL)
            : StringCchPrintfW(line, ARRAYSIZE(line), L"\"%s\" --command %lu", path, id);
        STARTUPINFOW startup{};
        startup.cb = sizeof(startup);
        PROCESS_INFORMATION child{};
        if (SUCCEEDED(hr) && CreateProcessW(path, line, nullptr, nullptr, FALSE, 0, nullptr, nullptr, &startup, &child)) {
            CloseHandle(child.hThread);
            CloseHandle(child.hProcess);
        }
    }
    InterlockedDecrement(&active);
}

template<class Derived, class Interface>
class Object : public Interface {
    LONG refs = 1;
protected:
    Object() noexcept { InterlockedIncrement(&active); }
    ~Object() noexcept { InterlockedDecrement(&active); }
public:
    IFACEMETHODIMP QueryInterface(REFIID iid, void** out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != IID_IUnknown && iid != __uuidof(Interface)) return E_NOINTERFACE;
        *out = static_cast<Interface*>(this);
        AddRef();
        return S_OK;
    }
    IFACEMETHODIMP_(ULONG) AddRef() override {
        return static_cast<ULONG>(InterlockedIncrement(&refs));
    }
    IFACEMETHODIMP_(ULONG) Release() override {
        const LONG n = InterlockedDecrement(&refs);
        if (!n) delete static_cast<Derived*>(this);
        return static_cast<ULONG>(n);
    }
};

class Command final : public Object<Command, IExplorerCommand> {
    const ULONG id;
    const DWORD state;
public:
    explicit Command(ULONG number = 0, DWORD bits = 0) noexcept : id(number), state(bits) {}
    IFACEMETHODIMP GetTitle(IShellItemArray*, PWSTR* title) override {
        if (!title) return E_POINTER;
        return SHStrDupW(label(id, state), title);
    }
    IFACEMETHODIMP GetIcon(IShellItemArray*, PWSTR* icon) override {
        if (!icon) return E_POINTER;
        *icon = nullptr;
        if (id) return E_NOTIMPL;
        wchar_t path[32768];
        HRESULT hr = executable(path);
        if (SUCCEEDED(hr)) hr = StringCchCatW(path, ARRAYSIZE(path), L",0");
        return SUCCEEDED(hr) ? SHStrDupW(path, icon) : hr;
    }
    IFACEMETHODIMP GetToolTip(IShellItemArray*, PWSTR* tip) override {
        if (!tip) return E_POINTER;
        *tip = nullptr;
        return E_NOTIMPL;
    }
    IFACEMETHODIMP GetCanonicalName(GUID* name) override {
        if (!name) return E_POINTER;
        *name = root_id;
        name->Data1 += id;
        return S_OK;
    }
    IFACEMETHODIMP GetState(IShellItemArray*, BOOL, EXPCMDSTATE* result) override {
        if (!result) return E_POINTER;
        *result = (id == 6 && !(state & 4)) ? ECS_DISABLED : ECS_ENABLED;
        return S_OK;
    }
    IFACEMETHODIMP Invoke(IShellItemArray*, IBindCtx*) override {
        if (!id || id > entries || (id == 6 && !(state & 4))) return E_ACCESSDENIED;
        TP_CALLBACK_ENVIRON env;
        InitializeThreadpoolEnvironment(&env);
        SetThreadpoolCallbackLibrary(&env, module());
        InterlockedIncrement(&active);
        // Carry the bit that selected the title. If another entry point
        // already did this action, the UI must not toggle it back.
        const ULONG observed = id == 1 ? state & 1UL : id == 2 ? (state >> 1) & 1UL : 0;
        BOOL queued = TrySubmitThreadpoolCallback(dispatch, UlongToPtr(id | (observed << 8)), &env);
        const DWORD error = GetLastError();
        DestroyThreadpoolEnvironment(&env);
        if (queued) return S_OK;
        InterlockedDecrement(&active);
        return HRESULT_FROM_WIN32(error);
    }
    IFACEMETHODIMP GetFlags(EXPCMDFLAGS* flags) override {
        if (!flags) return E_POINTER;
        *flags = id ? ECF_DEFAULT : ECF_HASSUBCOMMANDS;
        return S_OK;
    }
    IFACEMETHODIMP EnumSubCommands(IEnumExplorerCommand** children) override;
};

class Enumerator final : public Object<Enumerator, IEnumExplorerCommand> {
    const DWORD bits;
    ULONG position;
public:
    explicit Enumerator(DWORD flags, ULONG offset = 0) noexcept : bits(flags), position(offset) {}
    IFACEMETHODIMP Next(ULONG count, IExplorerCommand** out, ULONG* fetched) override {
        if (fetched) *fetched = 0;
        if (!out || (!fetched && count != 1)) return E_POINTER;
        ULONG n = 0;
        while (n < count && position < entries) {
            out[n] = new(std::nothrow) Command(commands[position], bits);
            if (!out[n]) {
                position -= n;
                while (n) {
                    out[--n]->Release();
                    out[n] = nullptr;
                }
                return E_OUTOFMEMORY;
            }
            ++n;
            ++position;
        }
        if (fetched) *fetched = n;
        return n == count ? S_OK : S_FALSE;
    }
    IFACEMETHODIMP Skip(ULONG count) override {
        if (count > entries - position) {
            position = entries;
            return S_FALSE;
        }
        position += count;
        return S_OK;
    }
    IFACEMETHODIMP Reset() override {
        position = 0;
        return S_OK;
    }
    IFACEMETHODIMP Clone(IEnumExplorerCommand** out) override {
        if (!out) return E_POINTER;
        *out = new(std::nothrow) Enumerator(bits, position);
        return *out ? S_OK : E_OUTOFMEMORY;
    }
};

HRESULT Command::EnumSubCommands(IEnumExplorerCommand** children) {
    if (!children) return E_POINTER;
    *children = nullptr;
    if (id) return E_NOTIMPL;
    *children = new(std::nothrow) Enumerator(snapshot());
    return *children ? S_OK : E_OUTOFMEMORY;
}

template<class T>
HRESULT create(REFIID iid, void** out) noexcept {
    if (!out) return E_POINTER;
    *out = nullptr;
    auto* object = new(std::nothrow) T();
    if (!object) return E_OUTOFMEMORY;
    HRESULT hr = object->QueryInterface(iid, out);
    object->Release();
    return hr;
}

class Factory final : public Object<Factory, IClassFactory> {
public:
    IFACEMETHODIMP CreateInstance(IUnknown* outer, REFIID iid, void** out) override {
        if (outer) return CLASS_E_NOAGGREGATION;
        return create<Command>(iid, out);
    }
    IFACEMETHODIMP LockServer(BOOL lock) override {
        if (lock) InterlockedIncrement(&active);
        else InterlockedDecrement(&active);
        return S_OK;
    }
};
} // namespace

STDAPI DllCanUnloadNow() {
    return InterlockedCompareExchange(&active, 0, 0) ? S_FALSE : S_OK;
}

STDAPI DllGetClassObject(REFCLSID clsid, REFIID iid, void** out) {
    if (!out) return E_POINTER;
    *out = nullptr;
    if (clsid != root_id) return CLASS_E_CLASSNOTAVAILABLE;
    return create<Factory>(iid, out);
}
