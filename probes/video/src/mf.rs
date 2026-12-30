//! The system's Media Foundation: whatever this Windows can read.

use anyhow::Result;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFSourceReader, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_PD_DURATION, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFCreateMediaType, MFCreateSourceReaderFromURL,
    MFMediaType_Video, MFSTARTUP_FULL, MFStartup, MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG,
    MFT_ENUM_FLAG_ALL, MFT_FRIENDLY_NAME_Attribute, MFTEnumEx, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::core::{HSTRING, PWSTR};

use crate::Report;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

fn start() -> Result<()> {
    // SAFETY: plain start calls of this thread and process.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    Ok(())
}

/// The names of the picture decoders this Windows has.
pub fn list() -> Result<()> {
    start()?;
    let (mut found, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
    let all = MFT_ENUM_FLAG(MFT_ENUM_FLAG_ALL.0);
    // SAFETY: live outputs; the list holds `count` entries that are ours.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            all,
            None,
            None,
            &mut found,
            &mut count,
        )?;
        for one in std::slice::from_raw_parts(found, count as usize)
            .iter()
            .flatten()
        {
            let (mut name, mut length) = (PWSTR::null(), 0);
            one.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name, &mut length)?;
            println!("decoder: {}", name.to_string()?);
            CoTaskMemFree(Some(name.0.cast()));
        }
    }
    Ok(())
}

pub fn run(file: &str, report: &mut Report) -> Result<()> {
    start()?;
    let path = HSTRING::from(std::path::absolute(file)?.as_path());
    // SAFETY: every call takes live interfaces and outputs of this function; a
    // locked buffer is read only up to its length and unlocked after.
    unsafe {
        let reader: IMFSourceReader = MFCreateSourceReaderFromURL(&path, None)?;
        let native = reader.GetNativeMediaType(VIDEO, 0)?;
        let kind = native.GetGUID(&MF_MT_SUBTYPE)?;
        report.codec = String::from_utf8_lossy(&kind.data1.to_le_bytes()).into_owned();
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        (report.width, report.height) = ((size >> 32) as u32, size as u32);
        let length = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        report.seconds = length.to_string().parse::<f64>().unwrap_or_default() / 1e7;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
        report.opened();
        loop {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                report.picture(|| vec![std::slice::from_raw_parts(data, length as usize)]);
                buffer.Unlock()?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(());
            }
        }
    }
}
