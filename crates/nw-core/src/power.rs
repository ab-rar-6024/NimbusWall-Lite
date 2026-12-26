//! Event-driven power, session, occlusion, and battery policy state machine.

use crate::config::{AppConfig, BatterySaverBehavior, PerformanceMode};
use crate::playback::PauseReason;

/// Point-in-time snapshot collected from Windows power/session notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerSnapshot {
    pub on_ac_power: bool,
    pub battery_percent: Option<u8>,
    pub battery_saver: bool,
    pub display_on: bool,
    pub system_sleeping: bool,
    pub session_locked: bool,
    pub fullscreen_d3d: bool,
    pub gaming_detected: bool,
    pub desktop_obscured_by_maximized: bool,
    pub low_memory: bool,
}

impl Default for PowerSnapshot {
    fn default() -> Self {
        Self {
            on_ac_power: true,
            battery_percent: None,
            battery_saver: false,
            display_on: true,
            system_sleeping: false,
            session_locked: false,
            fullscreen_d3d: false,
            gaming_detected: false,
            desktop_obscured_by_maximized: false,
            low_memory: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerDecision {
    Play,
    Pause(PauseReason),
    Suspend(PauseReason),
    /// Releases IMFMediaEngine, D3D11 device, DXGI swap chain, and video surfaces.
    DeepSuspend(PauseReason),
    StaticFallback(PauseReason),
}

/// Evaluates what playback action should apply right now.
pub fn evaluate_power_policy(
    cfg: &AppConfig,
    snap: &PowerSnapshot,
    user_paused: bool,
) -> PowerDecision {
    let suspend_or_deep = |reason| {
        if cfg.deep_suspend_enabled {
            PowerDecision::DeepSuspend(reason)
        } else {
            PowerDecision::Suspend(reason)
        }
    };

    // Hard system suspension conditions immediately release media/GPU resources.
    if snap.system_sleeping {
        return suspend_or_deep(PauseReason::SystemSleep);
    }
    if snap.session_locked {
        return suspend_or_deep(PauseReason::ScreenLocked);
    }
    if !snap.display_on {
        return suspend_or_deep(PauseReason::DisplayOff);
    }

    // Explicit user pause overrides automatic resume.
    if user_paused {
        return PowerDecision::Pause(PauseReason::User);
    }

    // Low memory condition: release decoder/video surfaces immediately.
    if snap.low_memory {
        return suspend_or_deep(PauseReason::LowMemory);
    }

    // Battery saver handling.
    if snap.battery_saver {
        if matches!(
            cfg.performance_mode,
            PerformanceMode::UltraEco | PerformanceMode::Eco | PerformanceMode::AutoEfficiency
        ) {
            return PowerDecision::StaticFallback(PauseReason::BatterySaver);
        }
        match cfg.battery_saver_behavior {
            BatterySaverBehavior::StaticWallpaper => {
                return PowerDecision::StaticFallback(PauseReason::BatterySaver);
            }
            BatterySaverBehavior::Pause => {
                return suspend_or_deep(PauseReason::BatterySaver);
            }
            BatterySaverBehavior::Continue => {}
        }
    }

    // Gaming / exclusive D3D fullscreen.
    if cfg.pause_during_gaming && snap.gaming_detected {
        return suspend_or_deep(PauseReason::Gaming);
    }
    if cfg.pause_on_fullscreen && snap.fullscreen_d3d {
        return suspend_or_deep(PauseReason::FullscreenApp);
    }

    // Maximized window / obscured desktop: lightweight pause first;
    // AppController promotes to DeepSuspend after `deep_suspend_after_secs`.
    // Respect explicit user settings in every mode (both default to enabled).
    let pause_obscured = cfg.pause_on_maximized || cfg.pause_when_desktop_hidden;
    if pause_obscured && snap.desktop_obscured_by_maximized {
        return PowerDecision::Pause(PauseReason::DesktopObscured);
    }

    PowerDecision::Play
}

/// Prevents rapid pause/resume oscillation on transient focus changes.
/// Immediate transitions (sleep, lock, display off, user pause) bypass debounce.
#[derive(Debug)]
pub struct DebounceGate {
    committed: PowerDecision,
    pending: Option<(PowerDecision, u64)>,
    debounce_ms: u64,
}

impl DebounceGate {
    pub fn new(initial: PowerDecision, debounce_ms: u64) -> Self {
        Self {
            committed: initial,
            pending: None,
            debounce_ms,
        }
    }

    pub fn set_debounce_ms(&mut self, debounce_ms: u64) {
        self.debounce_ms = debounce_ms.clamp(250, 10_000);
    }

    pub fn committed(&self) -> PowerDecision {
        self.committed
    }

    /// Feeds a candidate decision at monotonic timestamp `now_ms`.
    /// Returns `Some(new_decision)` only when the committed decision changes.
    pub fn update(&mut self, candidate: PowerDecision, now_ms: u64) -> Option<PowerDecision> {
        if candidate == self.committed {
            self.pending = None;
            return None;
        }
        // Bypass debounce for critical hardware/user events.
        if is_immediate(candidate) {
            self.committed = candidate;
            self.pending = None;
            return Some(candidate);
        }
        match self.pending {
            Some((p, since_ms)) if p == candidate => {
                if now_ms.saturating_sub(since_ms) >= self.debounce_ms {
                    self.committed = candidate;
                    self.pending = None;
                    Some(candidate)
                } else {
                    None
                }
            }
            _ => {
                self.pending = Some((candidate, now_ms));
                None
            }
        }
    }
}

fn is_immediate(d: PowerDecision) -> bool {
    matches!(
        d,
        PowerDecision::Suspend(
            PauseReason::SystemSleep | PauseReason::ScreenLocked | PauseReason::DisplayOff
        ) | PowerDecision::DeepSuspend(
            PauseReason::SystemSleep | PauseReason::ScreenLocked | PauseReason::DisplayOff
        ) | PowerDecision::Pause(PauseReason::User)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_prioritizes_sleep_lock_battery_and_gaming() {
        let cfg = AppConfig::default();
        let mut snap = PowerSnapshot::default();
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::Play
        );

        snap.desktop_obscured_by_maximized = true;
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::Pause(PauseReason::DesktopObscured)
        );

        snap.fullscreen_d3d = true;
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::DeepSuspend(PauseReason::FullscreenApp)
        );

        snap.battery_saver = true;
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::StaticFallback(PauseReason::BatterySaver)
        );

        snap.session_locked = true;
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::DeepSuspend(PauseReason::ScreenLocked)
        );

        snap.system_sleeping = true;
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::DeepSuspend(PauseReason::SystemSleep)
        );
    }

    #[test]
    fn user_pause_overrides_play_even_on_clear_desktop() {
        let cfg = AppConfig::default();
        let snap = PowerSnapshot::default();
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, true),
            PowerDecision::Pause(PauseReason::User)
        );
    }

    #[test]
    fn debounce_blocks_flapping_and_allows_immediate_lock() {
        let mut gate = DebounceGate::new(PowerDecision::Play, 1000);
        let obscured = PowerDecision::Pause(PauseReason::DesktopObscured);
        assert_eq!(gate.update(obscured, 0), None);
        assert_eq!(gate.update(obscured, 500), None);
        assert_eq!(gate.update(PowerDecision::Play, 700), None);
        assert_eq!(gate.update(obscured, 800), None);
        assert_eq!(gate.update(obscured, 1800), Some(obscured));

        let locked = PowerDecision::DeepSuspend(PauseReason::ScreenLocked);
        assert_eq!(gate.update(locked, 1850), Some(locked));
    }

    #[test]
    fn efficiency_modes_respect_explicit_user_occlusion_toggles() {
        let mut cfg = AppConfig {
            performance_mode: PerformanceMode::AutoEfficiency,
            pause_on_maximized: false,
            pause_when_desktop_hidden: false,
            ..AppConfig::default()
        };
        let snap = PowerSnapshot {
            desktop_obscured_by_maximized: true,
            ..PowerSnapshot::default()
        };
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::Play
        );
        cfg.pause_on_maximized = true;
        assert_eq!(
            evaluate_power_policy(&cfg, &snap, false),
            PowerDecision::Pause(PauseReason::DesktopObscured)
        );
    }
}
