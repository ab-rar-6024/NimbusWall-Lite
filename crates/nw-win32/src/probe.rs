//! Native Windows Media Foundation metadata prober (zero FFmpeg runtime dependency).
//! Extracts container, actual video codec (H.264 / HEVC / AV1 / VP9), resolution,
//! source frame rate, and duration from a local video file using `IMFSourceReader`.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, IMFSourceReader, MFCreateSourceReaderFromURL, MFVideoFormat_AV1,
    MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_VP80, MFVideoFormat_VP90,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_SUBTYPE, MF_PD_DURATION,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE,
};

use crate::to_wide_null;

#[derive(Debug, Clone, Default)]
pub struct VideoStreamInfo {
    pub container: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub source_fps: Option<f64>,
    pub duration_secs: Option<f64>,
}

/// Probes a local video file using Media Foundation's native `IMFSourceReader`.
/// Safe, bounded, read-only; drops the temporary reader immediately.
pub fn probe_local_video_info(path: &Path) -> Option<VideoStreamInfo> {
    if !path.exists() {
        return None;
    }
    let container = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4")
        .to_ascii_uppercase();

    let wide = to_wide_null(&path.to_string_lossy());
    // SAFETY: Standard Media Foundation source reader creation inside an MFStartup/COM STA thread.
    let reader: IMFSourceReader =
        unsafe { MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).ok()? };

    let mut info = VideoStreamInfo {
        container,
        codec: "Unknown".to_string(),
        ..Default::default()
    };

    if let Ok(prop) = unsafe {
        reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
    } {
        if let Ok(dur_100ns) = u64::try_from(&prop) {
            if dur_100ns > 0 {
                info.duration_secs = Some(dur_100ns as f64 / 10_000_000.0);
            }
        }
    }

    if let Ok(mt) =
        unsafe { reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0) }
    {
        let mt: IMFMediaType = mt;
        if let Ok(subtype) = unsafe { mt.GetGUID(&MF_MT_SUBTYPE) } {
            info.codec = subtype_to_codec_name(subtype);
        }
        if let Ok(packed_size) = unsafe { mt.GetUINT64(&MF_MT_FRAME_SIZE) } {
            info.width = (packed_size >> 32) as u32;
            info.height = (packed_size & 0xFFFF_FFFF) as u32;
        }
        if let Ok(packed_fps) = unsafe { mt.GetUINT64(&MF_MT_FRAME_RATE) } {
            let num = (packed_fps >> 32) as u32;
            let den = (packed_fps & 0xFFFF_FFFF) as u32;
            if num > 0 && den > 0 {
                let fps = num as f64 / den as f64;
                if fps.is_finite() && (1.0..=240.0).contains(&fps) {
                    info.source_fps = Some(fps);
                }
            }
        }
    }

    Some(info)
}

fn subtype_to_codec_name(subtype: windows::core::GUID) -> String {
    if subtype == MFVideoFormat_H264 {
        "H.264".to_string()
    } else if subtype == MFVideoFormat_HEVC {
        "HEVC".to_string()
    } else if subtype == MFVideoFormat_AV1 {
        "AV1".to_string()
    } else if subtype == MFVideoFormat_VP90 {
        "VP9".to_string()
    } else if subtype == MFVideoFormat_VP80 {
        "VP8".to_string()
    } else {
        let bytes = subtype.data1.to_le_bytes();
        let tag = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
        if tag.contains("hvc") || tag.contains("hev") {
            "HEVC".to_string()
        } else if tag.contains("avc") || tag.contains("h264") {
            "H.264".to_string()
        } else if tag.contains("av01") {
            "AV1".to_string()
        } else if tag.contains("vp09") || tag.contains("vp90") {
            "VP9".to_string()
        } else {
            format!("0x{:08X}", subtype.data1)
        }
    }
}
