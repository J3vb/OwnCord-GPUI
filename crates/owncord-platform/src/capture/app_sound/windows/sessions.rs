//! The apps that have an output open, with the name and the icon in the file
//! they run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2,
    IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, eRender,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{HSTRING, Interface, Result};

use super::super::rules::{Session, file_name, file_stem, grouped};
use super::super::{App, AppId, SoundProblem};
use super::{failed, family, icon, parents, path_of};

fn session(all: &IAudioSessionEnumerator, index: i32) -> Result<Option<Session>> {
    // SAFETY: a live list; an index past its end is an error.
    let control = unsafe { all.GetSession(index) }?;
    // SAFETY: a live session.
    let state = unsafe { control.GetState() }?;
    let control: IAudioSessionControl2 = control.cast()?;
    // SAFETY: a live session.
    let process = unsafe { control.GetProcessId() }?;
    Ok((state != AudioSessionStateExpired).then_some(Session {
        process,
        playing: state == AudioSessionStateActive,
    }))
}

fn sessions_of(output: &IMMDevice) -> Result<Vec<Session>> {
    // SAFETY: a live device; this interface takes no parameters.
    let manager: IAudioSessionManager2 = unsafe { output.Activate(CLSCTX_ALL, None) }?;
    // SAFETY: a live object.
    let all = unsafe { manager.GetSessionEnumerator() }?;
    // SAFETY: a live list.
    let count = unsafe { all.GetCount() }?;
    // One that cannot be asked does not hide the others.
    Ok((0..count)
        .filter_map(|index| session(&all, index).ok().flatten())
        .collect())
}

/// The sessions of every output: an app can be set to play on another one
/// than the default.
fn sessions() -> Result<Vec<Session>> {
    // SAFETY: a plain call on a thread with COM.
    let devices: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    // SAFETY: a live object. A PC without an output gives an empty list.
    let outputs = unsafe { devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }?;
    // SAFETY: a live list.
    let count = unsafe { outputs.GetCount() }?;
    let (mut all, mut failed) = (None, None);
    for index in 0..count {
        // SAFETY: a live list; an index past its end is an error.
        let output = unsafe { outputs.Item(index) };
        match output.and_then(|output| sessions_of(&output)) {
            Ok(sessions) => all.get_or_insert_with(Vec::new).extend(sessions),
            // Such as one that was just unplugged: the others count.
            Err(error) => {
                tracing::info!(target: "owncord_platform", %error, "an output gives no apps");
                failed = Some(error);
            }
        }
    }
    match (all, failed) {
        (None, Some(error)) => Err(error),
        (all, _) => Ok(all.unwrap_or_default()),
    }
}

/// The text at `name` in the version part of a file.
fn value(version: &[u32], name: &str) -> Option<(*const c_void, u32)> {
    let (mut found, mut length) = (std::ptr::null_mut(), 0);
    // SAFETY: a version part Windows filled, and two valid places.
    let known = unsafe {
        VerQueryValueW(
            version.as_ptr().cast(),
            &HSTRING::from(name),
            &raw mut found,
            &raw mut length,
        )
    };
    (known.as_bool() && !found.is_null() && length > 0).then_some((found.cast_const(), length))
}

fn description(version: &[u32], language: u16, page: u16) -> Option<String> {
    let name = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
    let (text, length) = value(version, &name)?;
    let text: Vec<u16> = (0..length as usize)
        .map_while(|index| {
            // SAFETY: inside the text, which is part of `version`.
            let at = unsafe { text.cast::<u16>().add(index) };
            // SAFETY: as above; it may lie at any address.
            let unit = unsafe { at.read_unaligned() };
            (unit != 0).then_some(unit)
        })
        .collect();
    let text = String::from_utf16_lossy(&text).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The languages the version part is written in, each with its code page.
fn languages(version: &[u32]) -> Vec<(u16, u16)> {
    let Some((pairs, bytes)) = value(version, r"\VarFileInfo\Translation") else {
        return Vec::new();
    };
    // SAFETY: Windows gave this many bytes inside `version`.
    let pairs = unsafe { std::slice::from_raw_parts(pairs.cast::<u8>(), bytes as usize) };
    let (pairs, _) = pairs.as_chunks::<4>();
    let pair = |&[a, b, c, d]: &[u8; 4]| (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
    pairs.iter().map(pair).collect()
}

/// What the file calls itself.
fn described(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    // SAFETY: a null-terminated path.
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    // Whole numbers, so that it starts where Windows wants it to.
    let mut version = vec![0_u32; (size as usize).div_ceil(4)];
    // SAFETY: the buffer holds at least `size` bytes.
    unsafe { GetFileVersionInfoW(&path, None, size, version.as_mut_ptr().cast()) }.ok()?;
    // English, as most tools write it, when the file does not say.
    let usual = [(0x0409, 0x04b0), (0x0409, 0x04e4)];
    languages(&version)
        .into_iter()
        .chain(usual)
        .find_map(|(language, page)| description(&version, language, page))
}

pub(super) fn apps() -> core::result::Result<Vec<App>, SoundProblem> {
    let sessions = sessions().map_err(failed("list of apps"))?;
    let parents = parents()?;
    let paths: RefCell<HashMap<u32, Option<String>>> = RefCell::default();
    let path = |process| {
        let mut paths = paths.borrow_mut();
        let path = paths.entry(process).or_insert_with(|| path_of(process));
        path.clone()
    };
    let file = |process| path(process).as_deref().and_then(file_name);
    let apps = grouped(&sessions, &parents, &family(&parents), file);
    let app = |app: Session| {
        let path = path(app.process);
        let path = path.as_deref();
        App {
            name: path
                .and_then(described)
                .or_else(|| path.and_then(file_stem))
                .unwrap_or_else(|| format!("Process {}", app.process)),
            icon: path.and_then(icon::of_file),
            playing: app.playing,
            id: AppId {
                process: app.process,
                program: path.and_then(file_name).unwrap_or_default(),
            },
        }
    };
    Ok(apps.into_iter().map(app).collect())
}
