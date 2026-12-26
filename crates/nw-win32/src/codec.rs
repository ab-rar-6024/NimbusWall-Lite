//! Runtime Media Foundation video decoder detection (H.264, HEVC, VP9, AV1).
//! Reports honest hardware vs. software vs. unavailable status per codec.

use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, MFMediaType_Video, MFTEnumEx, MFVideoFormat_AV1, MFVideoFormat_H264,
    MFVideoFormat_HEVC, MFVideoFormat_VP90, MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ASYNCMFT,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_REGISTER_TYPE_INFO,
};
use windows::Win32::System::Com::CoTaskMemFree;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoderSupport {
    /// Dedicated hardware MFT registered with `MFT_ENUM_FLAG_HARDWARE`.
    Hardware,
    /// Asynchronous / OS Video Extension decoder (may use D3D11/DXVA via `IMFDXGIDeviceManager`).
    DxvaCapable,
    SoftwareOnly,
    Unavailable,
}

impl DecoderSupport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hardware => "Hardware MFT (DXVA)",
            Self::DxvaCapable => "Available (DXVA/D3D11 capable via MediaEngine)",
            Self::SoftwareOnly => "Software only",
            Self::Unavailable => "Unavailable",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CodecCapability {
    pub name: &'static str,
    pub container_hint: &'static str,
    pub support: DecoderSupport,
}

/// Probes Media Foundation transforms at runtime for all target wallpaper codecs.
pub fn detect_video_decoders() -> Vec<CodecCapability> {
    let codecs = [
        ("H.264 (AVC)", "MP4 / MKV", MFVideoFormat_H264),
        ("H.265 (HEVC)", "MP4 / MKV", MFVideoFormat_HEVC),
        ("VP9", "WebM / MP4", MFVideoFormat_VP90),
        ("AV1", "MP4 / WebM / MKV", MFVideoFormat_AV1),
    ];

    codecs
        .into_iter()
        .map(|(name, container_hint, subtype)| CodecCapability {
            name,
            container_hint,
            support: probe_codec(subtype),
        })
        .collect()
}

fn probe_codec(subtype: GUID) -> DecoderSupport {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
    };
    if count_mfts(
        &input,
        (MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0) as u32,
    ) > 0
    {
        return DecoderSupport::Hardware;
    }
    // Modern Windows 11 built-in and Store Video Extension decoders (Intel Iris Xe,
    // NVIDIA, AMD) expose DXVA/D3D11 acceleration via async MFTs + IMFDXGIDeviceManager
    // rather than legacy MFT_ENUM_FLAG_HARDWARE.
    if count_mfts(
        &input,
        (MFT_ENUM_FLAG_ASYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0) as u32,
    ) > 0
    {
        return DecoderSupport::DxvaCapable;
    }
    if count_mfts(
        &input,
        (MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0) as u32,
    ) > 0
    {
        return DecoderSupport::SoftwareOnly;
    }
    DecoderSupport::Unavailable
}

fn count_mfts(input: &MFT_REGISTER_TYPE_INFO, flags: u32) -> u32 {
    let mut activate_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: MFTEnumEx allocates an array of COM pointers via CoTaskMemAlloc;
    // we drop each interface wrapper and free the outer array with CoTaskMemFree.
    let hr = unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG(flags as i32),
            Some(input),
            None,
            &mut activate_ptr,
            &mut count,
        )
    };
    if hr.is_err() || activate_ptr.is_null() {
        return 0;
    }
    unsafe {
        for i in 0..count as usize {
            std::ptr::drop_in_place(activate_ptr.add(i));
        }
        CoTaskMemFree(Some(activate_ptr as *const std::ffi::c_void));
    }
    count
}

/// Checks whether a codec string (e.g., "h264", "hevc", "av1", "vp9") has hardware decode.
pub fn is_codec_hw_accelerated(codec_tag: &str, caps: &[CodecCapability]) -> DecoderSupport {
    let lower = codec_tag.to_ascii_lowercase();
    for cap in caps {
        let matched = (lower.contains("264") || lower.contains("avc"))
            && cap.name.starts_with("H.264")
            || (lower.contains("265") || lower.contains("hevc")) && cap.name.starts_with("H.265")
            || lower.contains("vp9") && cap.name == "VP9"
            || lower.contains("av1") && cap.name == "AV1";
        if matched {
            return cap.support;
        }
    }
    DecoderSupport::Unavailable
}
