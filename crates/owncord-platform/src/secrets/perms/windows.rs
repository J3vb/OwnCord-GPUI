//! Windows owner-only permissions: a protected DACL with one allow entry for
//! the current user's SID.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS,
    SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
    GetSecurityDescriptorControl, GetTokenInformation, INHERIT_ONLY_ACE, NO_INHERITANCE,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Most DACL entries inspected; an owner-only DACL has one or two.
const MAX_ACES: u16 = 8;

/// Largest `TOKEN_USER` buffer accepted, in bytes.
const MAX_TOKEN_USER_BYTES: u32 = 1024;

/// Closes a process token on drop.
struct TokenHandle(HANDLE);

impl Drop for TokenHandle {
    fn drop(&mut self) {
        // SAFETY: self.0 is a token handle opened by OpenProcessToken and
        // closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

/// Frees memory the security APIs allocated with `LocalAlloc`.
struct LocalBox(*mut c_void);

impl Drop for LocalBox {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: self.0 was returned by SetEntriesInAclW or
            // GetNamedSecurityInfoW, which allocate with LocalAlloc, and is
            // freed only here.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// The current user's `TOKEN_USER`, in an 8-byte aligned buffer that owns
/// the SID it points into.
struct CurrentUser {
    buf: Vec<u64>,
}

impl CurrentUser {
    fn query() -> io::Result<Self> {
        // SAFETY: GetCurrentProcess has no preconditions and returns a
        // pseudo-handle that needs no closing.
        let process = unsafe { GetCurrentProcess() };
        let mut token: HANDLE = null_mut();
        // SAFETY: `token` is a valid out pointer for the handle.
        let ok = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = TokenHandle(token);

        let mut needed: u32 = 0;
        // SAFETY: a null buffer of length 0 asks for the size only; `needed`
        // is a valid out pointer.
        let ok = unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut needed) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != i32::try_from(ERROR_INSUFFICIENT_BUFFER).ok() {
                return Err(err);
            }
        }
        if needed == 0 || needed > MAX_TOKEN_USER_BYTES {
            return Err(io::Error::other("unexpected TOKEN_USER size"));
        }
        let words = usize::try_from(needed.div_ceil(8)).map_err(io::Error::other)?;
        let mut buf = vec![0u64; words];
        // SAFETY: `buf` is writable for at least `needed` bytes and 8-byte
        // aligned, which satisfies TOKEN_USER's alignment.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { buf })
    }

    fn sid(&self) -> PSID {
        let user: *const TOKEN_USER = self.buf.as_ptr().cast();
        // SAFETY: GetTokenInformation(TokenUser) filled `buf` with a
        // TOKEN_USER whose SID points inside `buf`, which `self` keeps alive.
        unsafe { (*user).User.Sid }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn win32(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(
            i32::try_from(code).unwrap_or(i32::MAX),
        ))
    }
}

pub(super) fn restrict_to_owner(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to change permissions through a symbolic link",
        ));
    }
    let user = CurrentUser::query()?;
    let access = EXPLICIT_ACCESS_W {
        // Specific rights, not GENERIC_ALL: an inheritable generic ACE on a
        // directory is split by Windows into a mapped effective ACE plus an
        // inherit-only generic ACE (G-085); specific rights stay one ACE.
        grfAccessPermissions: FILE_ALL_ACCESS,
        grfAccessMode: SET_ACCESS,
        grfInheritance: if meta.is_dir() {
            SUB_CONTAINERS_AND_OBJECTS_INHERIT
        } else {
            NO_INHERITANCE
        },
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: user.sid().cast(),
        },
    };
    let mut acl: *mut ACL = null_mut();
    // SAFETY: one valid EXPLICIT_ACCESS_W whose SID outlives the call, no
    // old ACL, and a valid out pointer for the new ACL.
    let code = unsafe { SetEntriesInAclW(1, &access, null(), &mut acl) };
    win32(code)?;
    let acl = LocalBox(acl.cast());
    let name = wide(path);
    // SAFETY: `name` is a NUL-terminated UTF-16 path and `acl` a valid ACL
    // built above; owner, group and SACL are left unchanged (null).
    let code = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            acl.0.cast::<ACL>(),
            null(),
        )
    };
    win32(code)
}

/// An entry of a DACL: who it is for and its kind are checked already.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Entry {
    flags: u32,
    rights: u32,
}

pub(super) fn is_owner_only(path: &Path) -> io::Result<bool> {
    // A directory may hold the user's entry twice (an effective one and an
    // inherit-only one for children); at least one must apply to the object
    // itself.
    let entries = owner_entries(path)?;
    Ok(entries.iter().any(|e| e.flags & INHERIT_ONLY_ACE == 0))
}

pub(super) fn is_restricted(path: &Path) -> io::Result<bool> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(false);
    }
    let flags = if meta.is_dir() {
        SUB_CONTAINERS_AND_OBJECTS_INHERIT
    } else {
        NO_INHERITANCE
    };
    let as_set = Entry {
        flags,
        rights: FILE_ALL_ACCESS,
    };
    Ok(owner_entries(path)? == [as_set])
}

/// The entries of `path`'s DACL when it is protected and every one of them
/// allows the current user and nobody else; none otherwise.
fn owner_entries(path: &Path) -> io::Result<Vec<Entry>> {
    let user = CurrentUser::query()?;
    let name = wide(path);
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `name` is a NUL-terminated UTF-16 path; the out pointers are
    // valid; the descriptor is freed by LocalBox and `dacl` points into it.
    let code = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    win32(code)?;
    let descriptor = LocalBox(descriptor);

    let mut control: u16 = 0;
    let mut revision: u32 = 0;
    // SAFETY: `descriptor` is the valid descriptor returned above; the out
    // pointers are valid.
    let ok = unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if control & SE_DACL_PROTECTED == 0 || dacl.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: `dacl` is non-null and points into `descriptor`, alive here.
    let ace_count = unsafe { (*dacl).AceCount };
    if ace_count > MAX_ACES {
        return Ok(Vec::new());
    }
    let mut entries = Vec::with_capacity(usize::from(ace_count));
    for index in 0..u32::from(ace_count) {
        let mut ace: *mut c_void = null_mut();
        // SAFETY: `dacl` is a valid ACL and `index` < AceCount.
        let ok = unsafe { GetAce(dacl, index, &mut ace) };
        if ok == 0 || ace.is_null() {
            return Ok(Vec::new());
        }
        let header: *const ACE_HEADER = ace.cast();
        // SAFETY: every ACE starts with an ACE_HEADER; `ace` points into the
        // live descriptor.
        let head: ACE_HEADER = unsafe { *header };
        let (ace_type, ace_flags) = (head.AceType, head.AceFlags);
        if u32::from(ace_type) != ACCESS_ALLOWED_ACE_TYPE {
            return Ok(Vec::new());
        }
        let allowed: *const ACCESS_ALLOWED_ACE = ace.cast();
        // SAFETY: the ACE is an ACCESS_ALLOWED_ACE (checked above), whose SID
        // starts at SidStart inside the live descriptor; addr_of! reads no
        // bytes.
        let sid_ptr = unsafe { std::ptr::addr_of!((*allowed).SidStart) };
        // SAFETY: both SIDs are valid and alive for the call.
        let same = unsafe { EqualSid(sid_ptr.cast_mut().cast(), user.sid()) };
        if same == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: as above; the rights stand before the SID.
        let rights = unsafe { (*allowed).Mask };
        entries.push(Entry {
            flags: u32::from(ace_flags),
            rights,
        });
    }
    Ok(entries)
}
