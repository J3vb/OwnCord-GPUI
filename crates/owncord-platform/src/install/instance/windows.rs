//! Windows single instance: a named mutex per user as the lock and a named
//! pipe per user as the channel. The pipe's DACL allows only this user, it
//! refuses remote clients, and a second launch checks that the pipe's server
//! process runs as this user before it sends anything.

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{EqualSid, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

use super::{InstanceError, InstanceOptions};
use crate::user::{LocalBox, TokenUser};

/// Closes a kernel handle on drop.
#[derive(Debug)]
struct Owned(HANDLE);

// SAFETY: a kernel handle may be used and closed from any thread.
unsafe impl Send for Owned {}
// SAFETY: the handle is only closed in Drop, which takes `&mut self`.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: self.0 is a handle this process opened and closes
            // only here.
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn current_session() -> io::Result<u32> {
    let mut session = 0_u32;
    // SAFETY: GetCurrentProcessId has no preconditions.
    let me = unsafe { GetCurrentProcessId() };
    // SAFETY: `session` is a valid out pointer for the call.
    if unsafe { ProcessIdToSessionId(me, &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(session)
}

fn sid_string(user: &TokenUser) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: the SID points into `user`, which is alive; `text` receives a
    // LocalAlloc'd string freed by LocalBox.
    if unsafe { ConvertSidToStringSidW(user.sid(), &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let guard = LocalBox(text.cast());
    let mut len = 0_usize;
    loop {
        // SAFETY: the string is zero-terminated and `len` has not passed
        // the zero, so `text + len` is inside the allocation.
        let at = unsafe { text.add(len) };
        // SAFETY: `at` points inside the zero-terminated string.
        if unsafe { at.read() } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: `len` u16s from `text` were just read as initialised.
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    drop(guard);
    Ok(s)
}

#[derive(Debug, Clone)]
pub(super) struct Paths {
    mutex: Vec<u16>,
    pipe: String,
    sddl: Vec<u16>,
}

impl Paths {
    pub(super) fn new(options: &InstanceOptions) -> Result<Self, InstanceError> {
        let sid = sid_string(&TokenUser::current()?)?;
        let name = format!("{}.{sid}", options.name);
        // The mutex is per logon session (`Local\`) but pipe names are
        // machine-wide, so the pipe also names the session: a second
        // session of the same user then has its own lock and channel.
        let session = current_session()?;
        Ok(Self {
            mutex: wide(&format!("Local\\{name}")),
            pipe: format!(r"\\.\pipe\{name}.{session}"),
            // Owner this user; protected DACL with one entry: full access
            // for this user only.
            sddl: wide(&format!("O:{sid}D:P(A;;GA;;;{sid})")),
        })
    }
}

/// The named mutex. It exists while this process holds a handle to it.
#[derive(Debug)]
pub(super) struct Lock {
    _mutex: Owned,
}

impl Lock {
    pub(super) fn try_acquire(paths: &Paths) -> Result<Option<Self>, InstanceError> {
        // SAFETY: `paths.mutex` is a zero-terminated UTF-16 name that lives
        // across the call; default security, not initially owned.
        let handle = unsafe { CreateMutexW(null(), 0, paths.mutex.as_ptr()) };
        // SAFETY: no preconditions; read right after the call it reports on.
        let last = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(last as i32).into());
        }
        let owned = Owned(handle);
        if last == ERROR_ALREADY_EXISTS {
            return Ok(None);
        }
        Ok(Some(Self { _mutex: owned }))
    }
}

/// The pipe's security descriptor, freed on drop.
struct Security {
    descriptor: LocalBox,
    attributes: SECURITY_ATTRIBUTES,
}

// SAFETY: `Security` owns the LocalAlloc'd descriptor its attributes point
// to; nothing else aliases it, so moving it to another thread is sound.
unsafe impl Send for Security {}

impl Security {
    fn new(paths: &Paths) -> io::Result<Self> {
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `paths.sddl` is a zero-terminated UTF-16 string alive for
        // the call; `sd` receives a LocalAlloc'd descriptor freed by
        // LocalBox.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                paths.sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            descriptor: LocalBox(sd),
            attributes: SECURITY_ATTRIBUTES {
                nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            },
        })
    }
}

pub(super) struct Listener {
    pipe: String,
    security: Security,
    next: NamedPipeServer,
}

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Listener")
    }
}

impl Listener {
    pub(super) fn bind(paths: &Paths, _lock: &Lock) -> Result<Self, InstanceError> {
        let mut security = Security::new(paths)?;
        let next = create(&paths.pipe, &mut security, true)?;
        Ok(Self {
            pipe: paths.pipe.clone(),
            security,
            next,
        })
    }

    pub(super) async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        self.next.connect().await?;
        let fresh = create(&self.pipe, &mut self.security, false)?;
        Ok(std::mem::replace(&mut self.next, fresh))
    }
}

fn create(pipe: &str, security: &mut Security, first: bool) -> io::Result<NamedPipeServer> {
    let _keep = &security.descriptor;
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true)
        // The busy handlers, the connection that finds every slot taken
        // (accepted, then dropped), and the one waiting for a client.
        .max_instances(super::MAX_CONNECTIONS + 2);
    // SAFETY: the attributes and the descriptor they point to live in
    // `security`, which outlives the call.
    unsafe {
        options.create_with_security_attributes_raw(
            pipe,
            (&raw mut security.attributes).cast::<c_void>(),
        )
    }
}

pub(super) async fn connect(paths: &Paths) -> Result<NamedPipeClient, InstanceError> {
    let client = ClientOptions::new().open(&paths.pipe)?;
    let pid = server_pid(&client)?;
    if !same_user(pid)? {
        return Err(InstanceError::PeerMismatch);
    }
    // The running instance may take the foreground for the window this
    // launch asks for (G-261). Failure only means it may not.
    // SAFETY: AllowSetForegroundWindow takes a process id and has no other
    // preconditions.
    unsafe { AllowSetForegroundWindow(pid) };
    Ok(client)
}

fn server_pid(client: &NamedPipeClient) -> io::Result<u32> {
    use std::os::windows::io::AsRawHandle as _;
    let mut pid = 0_u32;
    // SAFETY: the handle belongs to `client`, alive across the call; `pid`
    // is a valid out pointer.
    let ok = unsafe { GetNamedPipeServerProcessId(client.as_raw_handle(), &mut pid) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(pid)
}

/// Whether process `pid` runs as this user.
fn same_user(pid: u32) -> Result<bool, InstanceError> {
    // SAFETY: OpenProcess takes plain values; a null result is checked.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Ok(false);
    }
    let process = Owned(process);
    let Ok(theirs) = TokenUser::of(process.0) else {
        return Ok(false);
    };
    let mine = TokenUser::current()?;
    // SAFETY: both SIDs point into buffers alive for the call.
    Ok(unsafe { EqualSid(theirs.sid(), mine.sid()) } != 0)
}
