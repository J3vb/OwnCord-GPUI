//! The apps that have an output open, with the name and the icon in the file
//! they run.

use std::cell::RefCell;
use std::collections::HashMap;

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

use super::super::rules::{Session, file_name, file_stem, grouped, part};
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

/// What is at `name` in the version part of a file, which counts in `unit`
/// bytes. The length is what the file says, so it ends where the part does.
fn value<'a>(version: &'a [u8], name: &str, unit: usize) -> Option<&'a [u8]> {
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
    let start = found.addr().checked_sub(version.as_ptr().addr())?;
    (known.as_bool() && length > 0).then(|| part(version, start, length as usize * unit))
}

fn description(version: &[u8], language: u16, page: u16) -> Option<String> {
    let name = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
    let (units, _) = value(version, &name, 2)?.as_chunks::<2>();
    let units = units.iter().map(|&unit| u16::from_le_bytes(unit));
    let text: Vec<u16> = units.take_while(|&unit| unit != 0).collect();
    let text = String::from_utf16_lossy(&text).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The languages the version part is written in, each with its code page.
fn languages(version: &[u8]) -> Vec<(u16, u16)> {
    let pairs = value(version, r"\VarFileInfo\Translation", 1).unwrap_or_default();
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
    // SAFETY: the buffer holds at least this many bytes, all of them set.
    let version = unsafe { std::slice::from_raw_parts(version.as_ptr().cast(), size as usize) };
    // English, as most tools write it, when the file does not say.
    let usual = [(0x0409, 0x04b0), (0x0409, 0x04e4)];
    languages(version)
        .into_iter()
        .chain(usual)
        .find_map(|(language, page)| description(version, language, page))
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
