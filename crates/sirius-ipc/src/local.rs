//! Native access control for a single interactive Windows logon.
use std::{ffi::CStr, io, mem::size_of, ptr};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidA, ConvertStringSecurityDescriptorToSecurityDescriptorA,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_GROUPS, TOKEN_QUERY, TokenLogonSid,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn logon_sid() -> io::Result<String> {
    // SAFETY: pointers come from the process token and are copied while the aligned
    // group buffer is alive. No fallback to an inherited or user-wide DACL.
    unsafe {
        let mut token = ptr::null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let mut len = 0;
        GetTokenInformation(token, TokenLogonSid, ptr::null_mut(), 0, &mut len);
        // TokenLogonSid contains exactly one group; validate before dereferencing.
        if !(size_of::<TOKEN_GROUPS>()..=65536).contains(&(len as usize)) {
            CloseHandle(token);
            return Err(io::Error::other(sirius_i18n::t("无法查询登录 SID")));
        }
        let mut buffer = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        let result = check(GetTokenInformation(
            token,
            TokenLogonSid,
            buffer.as_mut_ptr().cast(),
            len,
            &mut len,
        ));
        CloseHandle(token);
        result?;
        let groups = &*buffer.as_ptr().cast::<TOKEN_GROUPS>();
        if groups.GroupCount != 1 {
            return Err(io::Error::other(sirius_i18n::t("无唯一登录 SID")));
        }
        let mut text = ptr::null_mut();
        check(ConvertSidToStringSidA(groups.Groups[0].Sid, &mut text))?;
        let sid = CStr::from_ptr(text.cast()).to_string_lossy().into_owned();
        LocalFree(text.cast());
        Ok(sid)
    }
}

pub(super) struct Security {
    descriptor: *mut std::ffi::c_void,
}
impl Security {
    pub(super) fn new(sid: &str, access: &str) -> io::Result<Self> {
        let acl = format!("D:P(A;;{access};;;{sid})\0");
        let mut descriptor = ptr::null_mut();
        // SAFETY: NUL-terminated ASCII SDDL, owned allocation released by Drop.
        unsafe {
            check(ConvertStringSecurityDescriptorToSecurityDescriptorA(
                acl.as_ptr(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            ))?;
        }
        Ok(Self { descriptor })
    }
    pub(super) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor,
            bInheritHandle: 0,
        }
    }
}
impl Drop for Security {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorA.
        unsafe {
            LocalFree(self.descriptor);
        }
    }
}

pub(super) struct Listener {
    name: String,
    security: Security,
}
impl Listener {
    pub(super) fn new(name: String) -> io::Result<Self> {
        Ok(Self {
            name,
            security: Security::new(&logon_sid()?, "GA")?,
        })
    }
    pub(super) fn bind(&self, first: bool) -> io::Result<NamedPipeServer> {
        let mut attrs = self.security.attributes();
        // SAFETY: both attributes and descriptor outlive CreateNamedPipeW.
        unsafe {
            ServerOptions::new()
                .reject_remote_clients(true)
                .first_pipe_instance(first)
                .create_with_security_attributes_raw(&self.name, ptr::from_mut(&mut attrs).cast())
        }
    }
}
