//! Restrict both endpoints to this Windows user and installed helper image.
use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::PathBuf;
use std::ptr;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
    PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

const PIPE_BUFFER: u32 = 64 * 1024;

/// A LocalAlloc allocation, as returned by the Windows security conversion APIs.
struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: this uniquely owned pointer came from a LocalAlloc-family API.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// This process's own user SID, as an SDDL string.
pub fn current_user_sid() -> io::Result<String> {
    process_sid(unsafe { GetCurrentProcess() })
}
fn process_sid(process: HANDLE) -> io::Result<String> {
    let mut raw_token = ptr::null_mut();
    // SAFETY: the pseudo process handle is valid and raw_token is writable.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw_token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcessToken returned a newly owned, valid handle.
    let token = unsafe { OwnedHandle::from_raw_handle(raw_token) };
    let mut required = 0;
    // SAFETY: a null, zero-sized output buffer requests its required size.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::null_mut(),
            0,
            &mut required,
        );
    }
    if required == 0 {
        return Err(io::Error::last_os_error());
    }
    // TOKEN_USER contains pointers, so the buffer must be pointer-aligned.
    let mut buffer = vec![0_usize; (required as usize).div_ceil(std::mem::size_of::<usize>())];
    // SAFETY: buffer has the alignment and capacity requested by Windows.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            required,
            &mut required,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful TokenUser query initializes TOKEN_USER and its SID,
    // which stays valid until buffer is dropped after this conversion.
    let sid = unsafe { (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    sid_string(sid)
}

fn sid_string(sid: *mut c_void) -> io::Result<String> {
    let mut wide = ptr::null_mut();
    // SAFETY: callers supply a valid SID; the API allocates a NUL-terminated string.
    if unsafe { ConvertSidToStringSidW(sid, &mut wide) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let allocation = LocalAllocation(wide.cast());
    let mut length = 0;
    // SAFETY: ConvertSidToStringSidW produced a NUL-terminated UTF-16 SID string.
    unsafe {
        while *wide.add(length) != 0 {
            length += 1;
        }
        let result = String::from_utf16(std::slice::from_raw_parts(wide, length))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
        drop(allocation);
        result
    }
}

/// The owner-only descriptor: `P` blocks inheritance and the single ACE names
/// this user's SID. The owner is set explicitly, because an elevated token's
/// default owner can be Administrators, which would defeat the exact check.
fn owner_only_descriptor() -> io::Result<LocalAllocation> {
    let sid = current_user_sid()?;
    let sddl: Vec<u16> = format!("O:{sid}D:P(A;;GA;;;{sid})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = ptr::null_mut();
    // SAFETY: sddl is NUL-terminated and descriptor is a writable output pointer.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(LocalAllocation(descriptor))
}

/// One listening instance of the control pipe.
pub struct Listener {
    name: String,
    pending: std::fs::File,
}

impl Listener {
    /// Binds the first instance, so a second helper cannot silently share the
    /// name: Windows refuses a second first-instance on the same pipe name.
    pub fn bind(name: &str) -> io::Result<Self> {
        Ok(Self {
            name: name.to_string(),
            pending: create_instance(name, true)?,
        })
    }

    /// Waits for one connection, verifies who made it, and returns the stream.
    /// Nothing may be read or written on the returned stream before this
    /// function has accepted it.
    pub fn accept(&mut self) -> io::Result<Connection> {
        // SAFETY: pending is a live, listening pipe instance owned by this struct.
        if unsafe { ConnectNamedPipe(self.pending.as_raw_handle() as HANDLE, ptr::null_mut()) } == 0
        {
            let error = io::Error::last_os_error();
            // ERROR_PIPE_CONNECTED: a client connected between creation and here.
            if error.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
                return Err(error);
            }
        }
        let next = create_instance(&self.name, false)?;
        let connected = std::mem::replace(&mut self.pending, next);
        let mut connection = Connection::new(connected);
        connection.verify_peer(false, &[own_image()?])?;
        Ok(connection)
    }
}

fn create_instance(name: &str, first: bool) -> io::Result<std::fs::File> {
    let descriptor = owner_only_descriptor()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(name)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let access = if first {
        FILE_FLAG_FIRST_PIPE_INSTANCE | PIPE_ACCESS_DUPLEX
    } else {
        PIPE_ACCESS_DUPLEX
    };
    // SAFETY: `wide` is NUL-terminated and `attributes` outlives the call;
    // Windows copies the descriptor into the new kernel object before returning.
    let handle = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            access,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            &attributes,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateNamedPipeW returned a newly owned handle.
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}

/// Opens the control pipe and verifies the process on the other end.
pub fn connect(name: &str) -> io::Result<Connection> {
    let mut attempts = 0;
    let file = loop {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            // Identification lets the server name this process without letting
            // it borrow this process's privileges.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name);
        match opened {
            Ok(file) => break file,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && attempts < 200 =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => return Err(error),
        }
    };
    let mut connection = Connection::new(file);
    connection.verify_peer(true, &[own_image()?])?;
    Ok(connection)
}

/// A verified connection. Nothing may be written or read before `verify_peer`.
pub struct Connection {
    file: std::fs::File,
    peer: Option<Peer>,
}

/// Who is on the other end, as Windows itself reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub pid: u32,
    pub image: PathBuf,
}

impl Connection {
    fn new(file: std::fs::File) -> Self {
        Self { file, peer: None }
    }

    #[cfg(test)]
    pub fn peer(&self) -> Option<&Peer> {
        self.peer.as_ref()
    }

    /// Confirms the other end is one of the processes this helper expects, and
    /// that the pipe object itself belongs to this user. `server_side` picks
    /// which Windows call reports the peer's process id.
    fn verify_peer(&mut self, server_side: bool, allowed: &[PathBuf]) -> io::Result<()> {
        let handle = self.file.as_raw_handle() as HANDLE;
        let mut pid = 0u32;
        // SAFETY: handle is a live pipe instance owned by `self`.
        let queried = unsafe {
            if server_side {
                GetNamedPipeServerProcessId(handle, &mut pid)
            } else {
                GetNamedPipeClientProcessId(handle, &mut pid)
            }
        };
        if queried == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cannot identify the process on the other end of the control pipe",
            ));
        }
        let image = process_image(pid)?;
        if !allowed.iter().any(|expected| *expected == image) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the control pipe is held by a program this helper does not answer",
            ));
        }
        // The pipe object's owner must also be this user, which catches a
        // server created before this process could claim the name.
        let owner = pipe_owner(handle)?;
        if owner != current_user_sid()? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the control pipe belongs to another user",
            ));
        }
        self.peer = Some(Peer { pid, image });
        Ok(())
    }
}

impl io::Read for Connection {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        io::Read::read(&mut self.file, buffer)
    }
}

impl io::Write for Connection {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        io::Write::write(&mut self.file, buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::Write::flush(&mut self.file)
    }
}

/// This process's own image path, in the form Windows reports for other processes.
pub fn own_image() -> io::Result<PathBuf> {
    process_image(std::process::id())
}

pub fn normalise_image_path(path: &str) -> PathBuf {
    PathBuf::from(
        path.strip_prefix(r"\\?\")
            .unwrap_or(path)
            .to_ascii_lowercase(),
    )
}

// Never trust the PID supplied in JSON alone. Check both parentage and the
// actual pipe, including the opposite endpoint of redirected stdin.
pub fn verify_daemon(pid: u32, expected: &PathBuf) -> io::Result<()> {
    let denied = || io::Error::new(io::ErrorKind::PermissionDenied, "untrusted daemon");
    let input = std::io::stdin();
    let mut server = 0;
    let mut client = 0;
    // SAFETY: stdin is live and both PID buffers are writable.
    unsafe {
        if GetNamedPipeServerProcessId(input.as_raw_handle(), &mut server) == 0
            || GetNamedPipeClientProcessId(input.as_raw_handle(), &mut client) == 0
            || !(server == pid || client == pid)
        {
            return Err(denied());
        }
    }
    // SAFETY: the snapshot is immediately wrapped and the entry size is initialized.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as u32;
        let mut found = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while found != 0 {
            if entry.th32ProcessID == std::process::id() {
                return if entry.th32ParentProcessID == pid && &process_image(pid)? == expected {
                    Ok(())
                } else {
                    Err(denied())
                };
            }
            found = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
    }
    Err(denied())
}

fn process_image(pid: u32) -> io::Result<PathBuf> {
    // SAFETY: a process id from the pipe API is either valid or the call fails.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot open the process on the other end of the control pipe",
        ));
    }
    // SAFETY: OpenProcess returned a newly owned handle.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    if process_sid(process.as_raw_handle())? != current_user_sid()? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "wrong user",
        ));
    }
    let mut buffer = vec![0u16; 32 * 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: buffer has the length Windows is told about.
    if unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle() as HANDLE,
            0,
            buffer.as_mut_ptr(),
            &mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let text = String::from_utf16(&buffer[..length as usize])
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    // Windows paths compare case-insensitively, so compare them that way.
    Ok(normalise_image_path(&text))
}

fn pipe_owner(handle: RawHandle) -> io::Result<String> {
    let mut owner = ptr::null_mut();
    let mut raw_descriptor = ptr::null_mut();
    // SAFETY: callers pass a live pipe handle and both output pointers are valid.
    let status = unsafe {
        GetSecurityInfo(
            handle as HANDLE,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut raw_descriptor,
        )
    };
    let _descriptor = LocalAllocation(raw_descriptor);
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    if owner.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the control pipe has no verifiable owner",
        ));
    }
    sid_string(owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_its_own_image() {
        assert_eq!(own_image().unwrap(), own_image().unwrap());
    }

    #[test]
    fn the_owner_descriptor_names_this_user() {
        let sid = current_user_sid().unwrap();
        assert!(
            sid.starts_with("S-1-"),
            "a SID string starts with S-1-, got {sid}"
        );
        let _descriptor = owner_only_descriptor().unwrap();
    }

    #[test]
    fn a_stranger_is_not_this_image() {
        // The verification is an exact path match, so a different path fails.
        assert_ne!(
            own_image().unwrap(),
            PathBuf::from(r"c:\windows\system32\notepad.exe")
        );
    }

    #[test]
    fn listener_and_connection_round_trip() {
        let name = format!(
            r"\\.\pipe\apex-computer-helper-windows-test-{}",
            std::process::id()
        );
        let mut listener = Listener::bind(&name).unwrap();
        let client = std::thread::spawn({
            let name = name.clone();
            move || connect(&name)
        });
        let mut server = listener.accept().unwrap();
        let mut client = client.join().unwrap().unwrap();
        // Both ends are this very test process, so both verify.
        assert_eq!(server.peer().unwrap().pid, std::process::id());
        assert_eq!(client.peer().unwrap().pid, std::process::id());
        use std::io::{Read, Write};
        client.write_all(b"ping\n").unwrap();
        client.flush().unwrap();
        let mut buffer = [0u8; 5];
        server.read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"ping\n");
    }

    #[test]
    fn a_second_listener_cannot_claim_the_same_name() {
        let name = format!(
            r"\\.\pipe\apex-computer-helper-windows-test-twice-{}",
            std::process::id()
        );
        let _first = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err());
    }
}
