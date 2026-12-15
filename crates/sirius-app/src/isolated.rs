//! Run diagnostic HWNDs on a non-input desktop. There is no SwitchDesktop
//! call, global input injection or screenshot. Fail closed on any setup error.
use crate::win::*;
use windows_sys::Win32::System::StationsAndDesktops::*;

pub struct IsolatedDesktop(HDESK);
impl IsolatedDesktop {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::create().unwrap()
    }
    pub fn create() -> Result<Self, String> {
        let name = wide(&format!("Sirius-ui-{}", sirius_ipc::generate_token()?));
        let rights =
            DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS;
        let h = unsafe {
            CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                rights,
                std::ptr::null(),
            )
        };
        if h.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Self(h))
    }
    pub fn run(
        &self,
        f: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        let h = self.0 as usize;
        std::thread::Builder::new()
            .name("isolated-desktop".into())
            .spawn(move || unsafe {
                if SetThreadDesktop(h as _) == 0 {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                let current =
                    GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
                let mut input = 1i32;
                if current.is_null()
                    || GetUserObjectInformationW(
                        current,
                        UOI_IO,
                        (&raw mut input).cast(),
                        size_of::<i32>() as u32,
                        std::ptr::null_mut(),
                    ) == 0
                    || input != 0
                {
                    return Err("未能确认独立非输入桌面，测试已停止".into());
                }
                let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                crate::OleInitialize(None).map_err(|e| e.to_string())?;
                let result = f();
                crate::OleUninitialize();
                result
            })
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "隔离桌面线程异常".to_string())?
    }
}
impl Drop for IsolatedDesktop {
    fn drop(&mut self) {
        unsafe {
            CloseDesktop(self.0);
        }
    }
}
