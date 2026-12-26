//! Adaptive GPU Budget Controller with rolling averages, hysteresis, and cooldowns.
//!
//! Tracks **max single GPU engine utilization** as a clearly labeled budget proxy
//! (never summing unrelated GPU engines together) and never promises a hard OS cap
//! (Windows has no universal per-process hard GPU cap).

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuBudget {
    P1,
    #[default]
    P2,
    P3,
    P5,
    P10,
    Unlimited,
}

impl GpuBudget {
    pub const ALL: [Self; 6] = [
        Self::P1,
        Self::P2,
        Self::P3,
        Self::P5,
        Self::P10,
        Self::Unlimited,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::P1 => "1%",
            Self::P2 => "2%",
            Self::P3 => "3%",
            Self::P5 => "5%",
            Self::P10 => "10%",
            Self::Unlimited => "Unlimited",
        }
    }

    pub fn threshold_pct(self) -> Option<f32> {
        match self {
            Self::P1 => Some(1.0),
            Self::P2 => Some(2.0),
            Self::P3 => Some(3.0),
            Self::P5 => Some(5.0),
            Self::P10 => Some(10.0),
            Self::Unlimited => None,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BudgetStatus {
    #[default]
    Measuring,
    WithinBudget,
    Optimizing,
    ReducedQuality,
    BudgetExceeded,
    StaticFallback,
    Unlimited,
}

impl BudgetStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Measuring => "Measuring",
            Self::WithinBudget => "Within budget",
            Self::Optimizing => "Optimizing",
            Self::ReducedQuality => "Reduced quality",
            Self::BudgetExceeded => "Budget exceeded",
            Self::StaticFallback => "Static fallback",
            Self::Unlimited => "Unlimited override",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetAction {
    None,
    StepDownVariant,
    StepUpVariant,
    UseStaticFallback,
}

#[derive(Debug, Clone, Copy)]
pub struct BudgetPolicy {
    pub budget: GpuBudget,
    pub prefer_animation: bool,
    pub allow_static_fallback: bool,
    pub adaptive_recovery: bool,
    pub cooldown_down_secs: u64,
    pub cooldown_up_secs: u64,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        Self {
            budget: GpuBudget::P2,
            prefer_animation: true,
            allow_static_fallback: false,
            adaptive_recovery: true,
            cooldown_down_secs: 12,
            cooldown_up_secs: 45,
        }
    }
}

/// Estimates relative hardware decode + video-processing cost for ranking variants.
///
/// Reflects real-world Intel Iris Xe measurements where HEVC is significantly cheaper
/// than H.264 per pixel-second (e.g., `1920×1200@8 HEVC` < `1280×800@15 H.264`).
pub fn estimated_cost_score(width: u32, height: u32, fps: f64, codec: &str) -> u64 {
    let px = (width.max(1) as u64).saturating_mul(height.max(1) as u64);
    let f = fps.clamp(1.0, 240.0);
    let lower = codec.to_ascii_lowercase();
    let codec_weight = if lower.contains("hevc") || lower.contains("265") || lower.contains("hvc1")
    {
        1.0
    } else if lower.contains("av1") {
        1.10
    } else if lower.contains("vp9") {
        1.25
    } else {
        // H.264 / unknown uses higher weight due to larger DPB and higher decode load at 4K/1080p.
        1.55
    };
    ((px as f64) * f * codec_weight).round() as u64
}

pub struct GpuBudgetController {
    samples: VecDeque<f32>,
    cap: usize,
    last_change_secs: Option<u64>,
    pub status: BudgetStatus,
    pub rolling_avg_pct: Option<f32>,
    pub reduced_steps: u32,
    pub last_reason: Option<String>,
}

impl Default for GpuBudgetController {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuBudgetController {
    pub fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(8),
            cap: 8,
            last_change_secs: None,
            status: BudgetStatus::Measuring,
            rolling_avg_pct: None,
            reduced_steps: 0,
            last_reason: None,
        }
    }

    /// Resets rolling telemetry when switching wallpapers or restarting playback.
    /// Does **not** alter the user's configured global `GpuBudget`!
    pub fn reset(&mut self) {
        self.samples.clear();
        self.rolling_avg_pct = None;
        self.reduced_steps = 0;
        self.last_change_secs = None;
        self.status = BudgetStatus::Measuring;
        self.last_reason = None;
    }

    /// Marks the controller as measuring when PDH counters are unavailable.
    /// Never treats unavailable counters as `0%` ("Within budget").
    pub fn observe_unavailable(&mut self) {
        self.status = BudgetStatus::Measuring;
        self.rolling_avg_pct = None;
        self.last_reason = Some("GPU PDH counters unavailable; waiting for samples".to_string());
    }

    /// Computes process GPU workload strictly as the **max** active engine (VideoDecode,
    /// VideoProcessing, Copy, or 3D) rather than summing distinct engines together.
    pub fn max_engine_pct(
        decode: Option<f32>,
        video_proc: Option<f32>,
        copy: Option<f32>,
        three_d: Option<f32>,
    ) -> Option<f32> {
        let vals = [decode, video_proc, copy, three_d];
        let mut any = false;
        let mut peak = 0.0f32;
        for v in vals.into_iter().flatten() {
            if v.is_finite() {
                any = true;
                if v > peak {
                    peak = v;
                }
            }
        }
        any.then_some(peak)
    }

    /// Feeds one measured sample at monotonic second `now_secs` and returns an adaptive action.
    pub fn observe(
        &mut self,
        measured_pct: f32,
        now_secs: u64,
        policy: BudgetPolicy,
        can_step_down: bool,
        can_step_up: bool,
    ) -> BudgetAction {
        let Some(limit) = policy.budget.threshold_pct() else {
            self.status = BudgetStatus::Unlimited;
            self.rolling_avg_pct = Some(measured_pct.max(0.0));
            self.last_reason = Some("Unlimited override enabled".to_string());
            return BudgetAction::None;
        };

        if !measured_pct.is_finite() {
            self.observe_unavailable();
            return BudgetAction::None;
        }

        if self.samples.len() >= self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back(measured_pct.max(0.0));
        let avg = self.samples.iter().sum::<f32>() / self.samples.len() as f32;
        self.rolling_avg_pct = Some(avg);

        // Require at least 3 samples before acting to ignore startup spikes.
        if self.samples.len() < 3 {
            self.status = BudgetStatus::Measuring;
            self.last_reason = Some(format!(
                "Collecting samples ({}/3) against {}% target",
                self.samples.len(),
                limit
            ));
            return BudgetAction::None;
        }

        let elapsed = self
            .last_change_secs
            .map(|t| now_secs.saturating_sub(t))
            .unwrap_or(u64::MAX);

        // Over budget (with +10% hysteresis margin)
        if avg > limit * 1.10 {
            if elapsed < policy.cooldown_down_secs {
                self.status = BudgetStatus::Optimizing;
                self.last_reason = Some(format!(
                    "Avg {avg:.1}% > {limit:.0}% (cooldown {}s)",
                    policy.cooldown_down_secs.saturating_sub(elapsed)
                ));
                return BudgetAction::None;
            }
            if can_step_down {
                self.last_change_secs = Some(now_secs);
                self.reduced_steps += 1;
                self.status = BudgetStatus::ReducedQuality;
                self.last_reason = Some(format!(
                    "Reduced quality: avg {avg:.1}% exceeded {limit:.0}% budget"
                ));
                self.samples.clear();
                return BudgetAction::StepDownVariant;
            }
            if policy.allow_static_fallback && !policy.prefer_animation {
                self.last_change_secs = Some(now_secs);
                self.status = BudgetStatus::StaticFallback;
                self.last_reason = Some(format!(
                    "Static fallback: no variant met {limit:.0}% budget ({avg:.1}%)"
                ));
                return BudgetAction::UseStaticFallback;
            }
            self.status = BudgetStatus::BudgetExceeded;
            self.last_reason = Some(format!(
                "Budget exceeded: {avg:.1}% vs {limit:.0}% (lowest variant active)"
            ));
            return BudgetAction::None;
        }

        // Well below budget (65% hysteresis floor) -> optional controlled recovery
        if policy.adaptive_recovery
            && can_step_up
            && self.reduced_steps > 0
            && avg < limit * 0.65
            && elapsed >= policy.cooldown_up_secs
        {
            self.last_change_secs = Some(now_secs);
            self.reduced_steps = self.reduced_steps.saturating_sub(1);
            self.status = if self.reduced_steps > 0 {
                BudgetStatus::ReducedQuality
            } else {
                BudgetStatus::WithinBudget
            };
            self.last_reason = Some(format!(
                "Stepping up: avg {avg:.1}% well below {limit:.0}% budget"
            ));
            self.samples.clear();
            return BudgetAction::StepUpVariant;
        }

        self.status = if self.reduced_steps > 0 {
            BudgetStatus::ReducedQuality
        } else {
            BudgetStatus::WithinBudget
        };
        if self.reduced_steps == 0 {
            self.last_reason = Some(format!("Within {limit:.0}% target (avg {avg:.1}%)"));
        }
        BudgetAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_engine_never_sums_engines() {
        assert_eq!(
            GpuBudgetController::max_engine_pct(Some(2.0), Some(3.5), Some(0.0), Some(0.5)),
            Some(3.5)
        );
        assert_eq!(
            GpuBudgetController::max_engine_pct(None, None, None, None),
            None
        );
        assert_eq!(
            GpuBudgetController::max_engine_pct(Some(f32::NAN), None, None, None),
            None
        );
    }

    #[test]
    fn unavailable_counters_stay_measuring_never_zero() {
        let mut ctrl = GpuBudgetController::new();
        assert_eq!(ctrl.status, BudgetStatus::Measuring);
        assert_eq!(ctrl.rolling_avg_pct, None);
        ctrl.observe_unavailable();
        assert_eq!(ctrl.status, BudgetStatus::Measuring);
        assert_eq!(ctrl.rolling_avg_pct, None);
    }

    #[test]
    fn cost_score_ranks_hevc_native_8fps_below_h264_800p_15fps() {
        let hevc_1200_8 = estimated_cost_score(1920, 1200, 8.0, "HEVC");
        let h264_800_15 = estimated_cost_score(1280, 800, 15.0, "H.264");
        assert!(
            hevc_1200_8 < h264_800_15,
            "1200p8 HEVC ({hevc_1200_8}) must rank cheaper than 800p15 H.264 ({h264_800_15})"
        );
        let orig_4k60 = estimated_cost_score(3840, 2160, 60.0, "H.264");
        assert!(h264_800_15 < orig_4k60);
    }

    #[test]
    fn hysteresis_cooldown_and_recovery_work() {
        let mut ctrl = GpuBudgetController::new();
        let policy = BudgetPolicy {
            budget: GpuBudget::P2,
            prefer_animation: false,
            allow_static_fallback: true,
            adaptive_recovery: true,
            cooldown_down_secs: 12,
            cooldown_up_secs: 45,
        };

        assert_eq!(
            ctrl.observe(5.0, 1, policy, true, false),
            BudgetAction::None
        );
        assert_eq!(ctrl.status, BudgetStatus::Measuring);
        assert_eq!(
            ctrl.observe(5.0, 2, policy, true, false),
            BudgetAction::None
        );
        // First step-down after 3 samples is allowed immediately (no stale cooldown).
        assert_eq!(
            ctrl.observe(5.0, 3, policy, true, false),
            BudgetAction::StepDownVariant
        );
        assert_eq!(ctrl.status, BudgetStatus::ReducedQuality);

        // Next overload inside cooldown stays Optimizing without oscillating.
        ctrl.observe(4.0, 6, policy, false, true);
        ctrl.observe(4.0, 8, policy, false, true);
        assert_eq!(
            ctrl.observe(4.0, 10, policy, false, true),
            BudgetAction::None
        );
        assert_eq!(ctrl.status, BudgetStatus::Optimizing);

        // After cooldown expires (20 - 3 = 17s >= 12s), static fallback triggers.
        assert_eq!(
            ctrl.observe(4.0, 20, policy, false, true),
            BudgetAction::UseStaticFallback
        );
        assert_eq!(ctrl.status, BudgetStatus::StaticFallback);

        // Recovery after cooldown when well below 65% of 2% (1.3%).
        ctrl.samples.clear();
        ctrl.observe(0.4, 70, policy, false, true);
        ctrl.observe(0.4, 75, policy, false, true);
        assert_eq!(
            ctrl.observe(0.4, 80, policy, false, true),
            BudgetAction::StepUpVariant
        );
    }

    #[test]
    fn reset_clears_samples_and_keeps_measuring() {
        let mut ctrl = GpuBudgetController::new();
        let policy = BudgetPolicy::default();
        ctrl.observe(1.0, 1, policy, true, false);
        ctrl.observe(1.0, 2, policy, true, false);
        ctrl.observe(1.0, 3, policy, true, false);
        assert_eq!(ctrl.status, BudgetStatus::WithinBudget);
        ctrl.reset();
        assert_eq!(ctrl.status, BudgetStatus::Measuring);
        assert_eq!(ctrl.rolling_avg_pct, None);
        assert_eq!(ctrl.reduced_steps, 0);
    }
}
