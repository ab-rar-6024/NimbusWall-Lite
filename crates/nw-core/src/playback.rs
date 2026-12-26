//! Playback state machine, user intent separation, pause reasons, and aspect-ratio geometry.

use serde::{Deserialize, Serialize};

/// Explicit user playback intent, kept strictly separate from automatic power/occlusion policies.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserIntent {
    #[default]
    Play,
    Pause,
    Stop,
    DeepSuspend,
}

impl UserIntent {
    pub fn allows_auto_resume(self) -> bool {
        self == Self::Play
    }
}

/// Explicit playback lifecycle states (v1.1.0 state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Stopped,
    Loading,
    Playing,
    #[serde(alias = "paused")]
    UserPaused,
    #[serde(alias = "suspended", alias = "static_fallback")]
    AutoPaused,
    DeepSuspended,
    Error,
    ShuttingDown,
}

impl PlaybackState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Loading => "Loading",
            Self::Playing => "Playing",
            Self::UserPaused => "Paused",
            Self::AutoPaused => "Auto-Paused",
            Self::DeepSuspended => "Deep Suspended",
            Self::Error => "Error",
            Self::ShuttingDown => "Shutting down",
        }
    }

    pub fn is_decoding_active(self) -> bool {
        matches!(self, Self::Playing | Self::Loading)
    }

    pub fn is_terminal_or_stopped(self) -> bool {
        matches!(self, Self::Stopped | Self::ShuttingDown)
    }

    /// Validates whether transitioning from `self` to `next` is well-formed.
    pub fn can_transition_to(self, next: Self) -> bool {
        if self == next {
            return true;
        }
        if next == Self::ShuttingDown {
            return true;
        }
        match self {
            Self::ShuttingDown => false,
            Self::Stopped => matches!(next, Self::Loading | Self::DeepSuspended | Self::Error),
            Self::Loading => matches!(
                next,
                Self::Playing
                    | Self::UserPaused
                    | Self::AutoPaused
                    | Self::DeepSuspended
                    | Self::Stopped
                    | Self::Error
            ),
            Self::Playing => matches!(
                next,
                Self::UserPaused
                    | Self::AutoPaused
                    | Self::DeepSuspended
                    | Self::Stopped
                    | Self::Loading
                    | Self::Error
            ),
            Self::UserPaused => matches!(
                next,
                Self::Playing | Self::DeepSuspended | Self::Stopped | Self::Loading | Self::Error
            ),
            Self::AutoPaused => matches!(
                next,
                Self::Playing
                    | Self::UserPaused
                    | Self::DeepSuspended
                    | Self::Stopped
                    | Self::Loading
                    | Self::Error
            ),
            Self::DeepSuspended => matches!(
                next,
                Self::Loading | Self::Stopped | Self::UserPaused | Self::Error
            ),
            Self::Error => matches!(next, Self::Loading | Self::Stopped | Self::DeepSuspended),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    User,
    DesktopObscured,
    FullscreenApp,
    Gaming,
    ScreenLocked,
    DisplayOff,
    SystemSleep,
    BatterySaver,
    LowMemory,
    NoDecoder,
    IntegrationFallback,
}

impl PauseReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "Paused by user",
            Self::DesktopObscured => "Desktop obscured",
            Self::FullscreenApp => "Fullscreen app active",
            Self::Gaming => "Gaming detected",
            Self::ScreenLocked => "Screen locked",
            Self::DisplayOff => "Display off",
            Self::SystemSleep => "System sleeping",
            Self::BatterySaver => "Battery saver active",
            Self::LowMemory => "Low memory condition",
            Self::NoDecoder => "Decoder unavailable",
            Self::IntegrationFallback => "Desktop integration fallback",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Computes an aspect-preserving destination rect covering `target_w x target_h`
/// (center-crop / fill) so live wallpapers never show distorted stretching.
pub fn compute_aspect_fill_rect(src_w: u32, src_h: u32, target_w: i32, target_h: i32) -> PixelRect {
    if src_w == 0 || src_h == 0 || target_w <= 0 || target_h <= 0 {
        return PixelRect {
            left: 0,
            top: 0,
            right: target_w.max(0),
            bottom: target_h.max(0),
        };
    }
    let src_aspect = src_w as f64 / src_h as f64;
    let dst_aspect = target_w as f64 / target_h as f64;

    if src_aspect > dst_aspect {
        let draw_w = (target_h as f64 * src_aspect).round() as i32;
        let offset_x = (target_w - draw_w) / 2;
        PixelRect {
            left: offset_x,
            top: 0,
            right: offset_x + draw_w,
            bottom: target_h,
        }
    } else {
        let draw_h = (target_w as f64 / src_aspect).round() as i32;
        let offset_y = (target_h - draw_h) / 2;
        PixelRect {
            left: 0,
            top: offset_y,
            right: target_w,
            bottom: offset_y + draw_h,
        }
    }
}

/// Normalized source crop rectangle in `[0.0, 1.0]` for `IMFMediaEngine::TransferVideoFrame`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Computes a normalized `[0.0, 1.0]` source crop rectangle so the video fills
/// `target_w x target_h` with preserved aspect ratio while keeping `pdst` strictly
/// inside the swap-chain back-buffer bounds (required by `TransferVideoFrame`).
pub fn compute_aspect_fill_norm_src(
    src_w: u32,
    src_h: u32,
    target_w: i32,
    target_h: i32,
) -> NormalizedRect {
    if src_w == 0 || src_h == 0 || target_w <= 0 || target_h <= 0 {
        return NormalizedRect {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        };
    }
    let src_aspect = src_w as f64 / src_h as f64;
    let dst_aspect = target_w as f64 / target_h as f64;

    if src_aspect > dst_aspect {
        let visible = (dst_aspect / src_aspect).clamp(0.01, 1.0) as f32;
        let margin = (1.0 - visible) * 0.5;
        NormalizedRect {
            left: margin,
            top: 0.0,
            right: 1.0 - margin,
            bottom: 1.0,
        }
    } else {
        let visible = (src_aspect / dst_aspect).clamp(0.01, 1.0) as f32;
        let margin = (1.0 - visible) * 0.5;
        NormalizedRect {
            left: 0.0,
            top: margin,
            right: 1.0,
            bottom: 1.0 - margin,
        }
    }
}

/// Computes an event-poll tick interval in milliseconds aligned to source FPS.
/// Accounts for Windows' ~15.625 ms default `SetTimer` granularity so e.g. 24 FPS
/// does not snap to ~46.9 ms (~21.3 FPS). Extra ticks are near-free because
/// `OnVideoStreamTick` returns `S_FALSE` when no new frame is due.
pub fn tick_interval_ms(fps: f64) -> u32 {
    if !fps.is_finite() || fps <= 0.0 {
        return 16;
    }
    let ms = (1000.0 / fps * 0.55).round() as u32;
    ms.clamp(15, 120)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_transitions_validate_properly() {
        assert!(PlaybackState::Stopped.can_transition_to(PlaybackState::Loading));
        assert!(PlaybackState::Loading.can_transition_to(PlaybackState::Playing));
        assert!(PlaybackState::Playing.can_transition_to(PlaybackState::UserPaused));
        assert!(PlaybackState::Playing.can_transition_to(PlaybackState::AutoPaused));
        assert!(PlaybackState::Playing.can_transition_to(PlaybackState::ShuttingDown));
        assert!(!PlaybackState::Stopped.can_transition_to(PlaybackState::Playing));
        assert!(!PlaybackState::ShuttingDown.can_transition_to(PlaybackState::Playing));
        assert!(!UserIntent::Stop.allows_auto_resume());
        assert!(!UserIntent::Pause.allows_auto_resume());
        assert!(!UserIntent::DeepSuspend.allows_auto_resume());
        assert!(UserIntent::Play.allows_auto_resume());
    }

    #[test]
    fn aspect_fill_preserves_ratio() {
        let r = compute_aspect_fill_rect(1920, 1080, 1920, 1200);
        assert_eq!(r.top, 0);
        assert_eq!(r.bottom, 1200);
        assert!(r.left < 0);
        assert!(r.right > 1920);
    }

    #[test]
    fn aspect_fill_norm_src_stays_within_unit_bounds() {
        // 16:9 video on 16:10 display -> crop horizontally.
        let n = compute_aspect_fill_norm_src(3840, 2160, 1920, 1200);
        assert!(n.left > 0.0 && n.right < 1.0);
        assert_eq!(n.top, 0.0);
        assert_eq!(n.bottom, 1.0);
    }

    #[test]
    fn tick_interval_scales_with_fps() {
        assert_eq!(tick_interval_ms(60.0), 15);
        assert_eq!(tick_interval_ms(30.0), 18);
        assert_eq!(tick_interval_ms(24.0), 23);
        assert_eq!(tick_interval_ms(15.0), 37);
    }
}
