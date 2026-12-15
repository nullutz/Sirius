//! All child lookups use a single validated leaf relative to a pinned parent.
//! Never reopen a verified file by its DOS path to move it or retire its source.
use super::*;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek};
use std::mem::{offset_of, size_of};
use std::os::windows::{
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle},
};
use std::ptr;
use windows_sys::{
    Wdk::{Foundation::OBJECT_ATTRIBUTES, Storage::FileSystem as nt},
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            IO::IO_STATUS_BLOCK,
            SystemServices::FILE_NAMED_STREAMS,
            WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
        },
    },
};

fn fail() -> String {
    io::Error::last_os_error().to_string()
}
fn status(s: NTSTATUS) -> io::Result<()> {
    if s >= 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(s) } as i32,
        ))
    }
}

const DIRECTORY: u32 = FILE_READ_ATTRIBUTES | FILE_TRAVERSE | FILE_LIST_DIRECTORY;
const SHARED: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;
const PRIVATE: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE;

fn child(
    parent: &File,
    name: &str,
    access: u32,
    share: u32,
    disposition: u32,
    options: u32,
) -> io::Result<File> {
    if !leaf(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            tr("非法文件名"),
        ));
    }
    let mut utf16: Vec<_> = name.encode_utf16().collect();
    let n = (utf16.len() * 2) as u16;
    let string = UNICODE_STRING {
        Length: n,
        MaximumLength: n,
        Buffer: utf16.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &string,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = ptr::null_mut();
    let mut iosb = IO_STATUS_BLOCK::default();
    // The referenced buffers and parent live until this synchronous call returns.
    unsafe {
        status(nt::NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            &mut iosb,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            nt::FILE_SYNCHRONOUS_IO_NONALERT | nt::FILE_OPEN_REPARSE_POINT | options,
            ptr::null(),
            0,
        ))?;
        Ok(File::from_raw_handle(handle))
    }
}

fn checked<T: Default>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Result<T> {
    let mut info = T::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            class,
            (&raw mut info).cast(),
            size_of::<T>() as u32,
        )
    } == 0
    {
        return Err(fail());
    }
    Ok(info)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub(super) struct Identity {
    volume: u64,
    file: [u8; 16],
}

impl Identity {
    pub fn valid_on(self, directory: Identity) -> bool {
        self.volume != 0 && self.volume == directory.volume && self.file != [0; 16]
    }

    /// Identical to sirius_index::file_id. Never look up the path again to
    /// produce a pin ID: it may already belong to a different file.
    pub fn index_id(self) -> String {
        format!(
            "{:016x}-{:032x}",
            self.volume,
            u128::from_le_bytes(self.file)
        )
    }
}

pub(super) fn identity(file: &File) -> Result<Identity> {
    let info: FILE_ID_INFO = checked(file, FileIdInfo)?;
    if info.FileId.Identifier == [0; 16] || info.VolumeSerialNumber == 0 {
        return Err(tr("文件系统未提供稳定标识").into());
    }
    Ok(Identity {
        volume: info.VolumeSerialNumber,
        file: info.FileId.Identifier,
    })
}

fn actual(file: &File) -> Result<String> {
    let mut buf = vec![0u16; 512];
    loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                VOLUME_NAME_GUID,
            )
        } as usize;
        if n == 0 {
            return Err(fail());
        }
        if n < buf.len() {
            return String::from_utf16(&buf[..n]).map_err(|_| tr("文件路径编码无效").into());
        }
        if n > 32768 {
            return Err(tr("路径过长").into());
        }
        buf.resize(n + 1, 0);
    }
}

fn no_reparse(file: &File) -> Result<FILE_BASIC_INFO> {
    let info: FILE_BASIC_INFO = checked(file, FileBasicInfo)?;
    if info.FileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0 {
        return Err(tr("拒绝重定向、链接或离线文件").into());
    }
    Ok(info)
}

pub(super) struct Directory {
    // The handles deny FILE_SHARE_DELETE along the whole ancestry.
    chain: Vec<File>,
    pub ids: Vec<Identity>,
    pub volume: String,
    path: String,
}
impl Directory {
    pub fn open(path: &Path, create_last: bool) -> Result<Self> {
        let raw = validate(path)?;
        let mut letters = raw[..3].encode_utf16().collect::<Vec<_>>();
        letters.push(0);
        if !matches!(
            unsafe { GetDriveTypeW(letters.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE
        ) {
            return Err(tr("仅允许本地磁盘").into());
        }
        let root = OpenOptions::new()
            .access_mode(DIRECTORY)
            .share_mode(SHARED)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(&raw[..3])
            .map_err(|e| e.to_string())?;
        no_reparse(&root)?;
        let volume = actual(&root)?;
        if !volume.starts_with(r"\\?\Volume{")
            || !volume.ends_with(r"}\")
            || volume[4..].matches('\\').count() != 1
        {
            return Err(tr("拒绝映射盘符或非本地目录").into());
        }
        let mut dir = Self {
            ids: vec![identity(&root)?],
            chain: vec![root],
            volume: volume.clone(),
            path: volume,
        };
        let mut parts = raw[3..].split('\\').peekable();
        while let Some(name) = parts.next() {
            let create = create_last && parts.peek().is_none();
            let opened = child(
                dir.handle(),
                name,
                DIRECTORY,
                SHARED,
                if create {
                    nt::FILE_OPEN_IF
                } else {
                    nt::FILE_OPEN
                },
                nt::FILE_DIRECTORY_FILE,
            )
            .map_err(|e| tf!("目录不可用或存在路径重定向（{e}）"))?;
            no_reparse(&opened)?;
            if !dir.path.ends_with('\\') {
                dir.path.push('\\');
            }
            dir.path.push_str(name);
            if !actual(&opened)?.eq_ignore_ascii_case(&dir.path) {
                return Err(tr("目录名称不一致，拒绝短名称或重定向路径").into());
            }
            dir.ids.push(identity(&opened)?);
            dir.chain.push(opened);
        }
        Ok(dir)
    }
    pub fn id(&self) -> Identity {
        *self.ids.last().unwrap()
    }
    fn handle(&self) -> &File {
        self.chain.last().unwrap()
    }
    pub fn exists(&self, name: &str) -> Result<bool> {
        match child(
            self.handle(),
            name,
            FILE_READ_ATTRIBUTES,
            SHARED | FILE_SHARE_DELETE,
            nt::FILE_OPEN,
            0,
        ) {
            Ok(f) => {
                no_reparse(&f)?;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(tf!("无法验证目标文件（{e}）")),
        }
    }
    pub fn file(&self, name: &str, mode: Mode) -> Result<File> {
        let (access, share, disposition) = match mode {
            Mode::Metadata => (FILE_READ_ATTRIBUTES, SHARED, nt::FILE_OPEN),
            Mode::Read => (FILE_GENERIC_READ, FILE_SHARE_READ, nt::FILE_OPEN),
            Mode::Source => (FILE_GENERIC_READ | DELETE, 0, nt::FILE_OPEN),
            Mode::Destination => (FILE_GENERIC_READ, 0, nt::FILE_OPEN),
            Mode::Published => (FILE_GENERIC_READ | FILE_GENERIC_WRITE, 0, nt::FILE_OPEN),
            Mode::Stage => (PRIVATE, 0, nt::FILE_OPEN),
            Mode::New => (PRIVATE, 0, nt::FILE_CREATE),
            Mode::Lock => (FILE_READ_DATA | FILE_READ_ATTRIBUTES, 0, nt::FILE_OPEN_IF),
        };
        let file = child(
            self.handle(),
            name,
            access,
            share,
            disposition,
            nt::FILE_NON_DIRECTORY_FILE,
        )
        .map_err(|e| tf!("文件不可用或正被占用（{e}）"))?;
        if matches!(mode, Mode::Metadata) {
            // The user may set read-only after a move. This lookup never
            // requests file data, write or delete access.
            ordinary_file(&file)?;
        } else {
            check_file(&file)?;
        }
        if !actual(&file)?.eq_ignore_ascii_case(&format!("{}\\{}", self.path, name)) {
            return Err(tr("拒绝文件短名称或重定向").into());
        }
        Ok(file)
    }
    pub fn rename(&self, file: &File, name: &str) -> Result<()> {
        if !leaf(name) {
            return Err(tr("非法目标名称").into());
        }
        let utf16 = name.encode_utf16().collect::<Vec<_>>();
        let bytes = utf16.len() * 2;
        let size = size_of::<nt::FILE_RENAME_INFORMATION>() + bytes;
        // Variable-length FILE_RENAME_INFORMATION, aligned for HANDLE.
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<nt::FILE_RENAME_INFORMATION>();
        let mut iosb = IO_STATUS_BLOCK::default();
        // Zero-initialized ReplaceIfExists/Flags always means fail on collision.
        unsafe {
            (*info).RootDirectory = self.handle().as_raw_handle();
            (*info).FileNameLength = bytes as u32;
            ptr::copy_nonoverlapping(
                utf16.as_ptr(),
                (&raw mut (*info).FileName).cast::<u16>(),
                utf16.len(),
            );
            status(nt::NtSetInformationFile(
                file.as_raw_handle(),
                &mut iosb,
                info.cast(),
                size as u32,
                nt::FileRenameInformation,
            ))
            .map_err(|e| tf!("移动失败，目标可能已被占用（{e}）"))
        }
    }
}

pub(super) enum Mode {
    Metadata,
    Read,
    Source,
    Destination,
    Published,
    Stage,
    New,
    Lock,
}

pub(super) fn check_file(file: &File) -> Result<FILE_BASIC_INFO> {
    let info = ordinary_file(file)?;
    if info.FileAttributes & FILE_ATTRIBUTE_READONLY != 0 {
        return Err(tr("拒绝移动只读文件").into());
    }
    Ok(info)
}

fn ordinary_file(file: &File) -> Result<FILE_BASIC_INFO> {
    let info = no_reparse(file)?;
    if info.FileAttributes
        & (FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_ENCRYPTED | FILE_ATTRIBUTE_DIRECTORY)
        != 0
    {
        return Err(tr("拒绝系统文件、目录或加密文件").into());
    }
    let std: FILE_STANDARD_INFO = checked(file, FileStandardInfo)?;
    if std.NumberOfLinks != 1 || std.DeletePending {
        return Err(tr("拒绝硬链接或待删除文件").into());
    }
    Ok(info)
}

// A plain byte stream copy must never drop a Zone.Identifier or other named stream.
pub(super) fn simple_stream(file: &File) -> Result<()> {
    let mut flags = 0;
    if unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut flags,
            ptr::null_mut(),
            0,
        )
    } == 0
    {
        return Err(fail());
    }
    if flags & windows_sys::Win32::System::SystemServices::FILE_SUPPORTS_EXTENDED_ATTRIBUTES != 0 {
        let mut ea = nt::FILE_EA_INFORMATION::default();
        let mut iosb = IO_STATUS_BLOCK::default();
        unsafe {
            status(nt::NtQueryInformationFile(
                file.as_raw_handle(),
                &mut iosb,
                (&raw mut ea).cast(),
                size_of_val(&ea) as u32,
                nt::FileEaInformation,
            ))
            .map_err(|e| tf!("无法核对文件扩展属性（{e}）"))?;
        }
        if ea.EaSize != 0 {
            return Err(tr("跨卷移动不支持带扩展属性的文件").into());
        }
    }
    if flags & FILE_NAMED_STREAMS == 0 {
        return Ok(());
    }
    let mut buf = [0u64; 512];
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStreamInfo,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
        )
    } == 0
    {
        return Err(tf!("无法排除其他文件数据流（{}）", fail()));
    }
    let info = unsafe { &*buf.as_ptr().cast::<FILE_STREAM_INFO>() };
    let offset = offset_of!(FILE_STREAM_INFO, StreamName);
    let len = info.StreamNameLength as usize;
    if info.NextEntryOffset != 0 || len != 14 || offset + len > size_of_val(&buf) {
        return Err(tr("跨卷移动不支持多数据流文件").into());
    }
    let name = unsafe {
        std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(offset).cast::<u16>(), len / 2)
    };
    if !name.iter().copied().eq("::$DATA".encode_utf16()) {
        return Err(tr("跨卷移动不支持多数据流文件").into());
    }
    Ok(())
}

pub(super) fn copy_times(from: &File, to: &File) -> Result<()> {
    let source = check_file(from)?;
    let info = FILE_BASIC_INFO {
        CreationTime: source.CreationTime,
        LastWriteTime: source.LastWriteTime,
        FileAttributes: source.FileAttributes
            & (FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED),
        ..Default::default()
    };
    if unsafe {
        SetFileInformationByHandle(
            to.as_raw_handle(),
            FileBasicInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(fail());
    }
    Ok(())
}

// A zero-share handle protects the default stream, not all named streams
// or metadata writes. Repeat those checks after both long digest reads,
// target first and original last. These Windows queries and disposition
// are separate calls: this narrows, but cannot eliminate, the final race.
pub(super) fn retire(
    source: File,
    original: &Stamp,
    target: &File,
    published: &Stamp,
) -> Result<()> {
    published.check_metadata(target)?;
    simple_stream(target)?;
    original.check_metadata(&source)?;
    simple_stream(&source)?;
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            source.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(tf!("目标已校验，源文件仍保留（{}）", fail()));
    }
    drop(source);
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Stamp {
    pub id: Identity,
    pub len: u64,
    created: i64,
    modified: i64,
    attributes: u32,
    digest: [u8; 32],
}
pub(super) fn stamp(mut file: &File) -> Result<Stamp> {
    use sha2::{Digest, Sha256};
    let info = check_file(file)?;
    file.rewind().map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buf = vec![0u8; 128 * 1024];
    let mut len = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        len += n as u64;
        digest.update(&buf[..n]);
    }
    Ok(Stamp {
        id: identity(file)?,
        len,
        created: info.CreationTime,
        modified: info.LastWriteTime,
        attributes: info.FileAttributes,
        digest: digest.finalize().into(),
    })
}
impl Stamp {
    pub fn check_metadata(&self, file: &File) -> Result<()> {
        let info = check_file(file)?;
        if self.id != identity(file)?
            || self.len != file.metadata().map_err(|e| e.to_string())?.len()
            || self.created != info.CreationTime
            || self.modified != info.LastWriteTime
            || self.attributes != info.FileAttributes
        {
            return Err(tr("文件身份或属性在复核后发生变化，已停止移动").into());
        }
        Ok(())
    }

    pub fn matches_bytes(&self, other: &Self) -> bool {
        self.len == other.len && self.digest == other.digest
    }
}
