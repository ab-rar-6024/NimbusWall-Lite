//! Adaptive GPU Budget Controller with rolling averages, hysteresis, and cooldowns.
//!
//! Tracks **max single GPU engine utilization** (never summing unrelated GPU engines together)
//! and never promises a hard OS cap (Windows has no universal per-process hard GPU cap).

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
            Self::WithinBudget => "Within budget",
            Self::Optimizing => "Optimizing",
            Self::ReducedQuality => "Reduced quality",
            Self::BudgetExceeded => "Budget exceeded",
            Self::StaticFallback => "Static fallback",
            Self::Unlimited => "Unlimited quality",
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
            cooldown_down_secs: 15,
            cooldown_up_secs: 45,
        }
    }
}

pub struct GpuBudgetController {
    samples: VecDeque<f32>,
    cap: usize,
    last_change_secs: u64,
    pub status: BudgetStatus,
    pub rolling_avg_pct: f32,
    pub reduced_steps: u32,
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
            last_change_secs: 0,
            status: BudgetStatus::WithinBudget,
            rolling_avg_pct: 0.0,
            reduced_steps: 0,
        }
    }

    pub fn reset(&mut self) {
        self.samples.clear();
        self.rolling_avg_pct = 0.0;
        self.reduced_steps = 0;
        self.last_change_secs = 0;
        self.status = BudgetStatus::WithinBudget;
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
            any = true;
            if v > peak {
                peak = v;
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
            self.rolling_avg_pct = measured_pct;
            return BudgetAction::None;
        };

        if self.samples.len() >= self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back(measured_pct.max(0.0));
        self.rolling_avg_pct = self.samples.iter().sum::<f32>() / self.samples.len() as f32;

        // Require at least 3 samples before acting to ignore startup spikes.
        if self.samples.len() < 3 {
            self.status = BudgetStatus::Optimizing;
            return BudgetAction::None;
        }

        let elapsed = now_secs.saturating_sub(self.last_change_secs);

        // Over budget (with +10% hysteresis margin)
        if self.rolling_avg_pct > limit * 1.10 {
            if elapsed < policy.cooldown_down_secs {
                self.status = BudgetStatus::Optimizing;
                return BudgetAction::None;
            }
            if can_step_down {
                self.last_change_secs = now_secs;
                self.reduced_steps += 1;
                self.status = BudgetStatus::ReducedQuality;
                self.samples.clear();
                return BudgetAction::StepDownVariant;
            }
            if policy.allow_static_fallback && !policy.prefer_animation {
                self.last_change_secs = now_secs;
                self.status = BudgetStatus::StaticFallback;
                return BudgetAction::UseStaticFallback;
            }
            self.status = BudgetStatus::BudgetExceeded;
            return BudgetAction::None;
        }

        // Well below budget (65% hysteresis floor) -> optional controlled recovery
        if policy.adaptive_recovery
            && can_step_up
            && self.reduced_steps > 0
            && self.rolling_avg_pct < limit * 0.65
            && elapsed >= policy.cooldown_up_secs
        {
            self.last_change_secs = now_secs;
            self.reduced_steps = self.reduced_steps.saturating_sub(1);
            self.status = if self.reduced_steps > 0 {
                BudgetStatus::ReducedQuality
            } else {
                BudgetStatus::WithinBudget
            };
            self.samples.clear();
            return BudgetAction::StepUpVariant;
        }

        self.status = if self.reduced_steps > 0 {
            BudgetStatus::ReducedQuality
        } else {
            BudgetStatus::WithinBudget
        };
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
    }

    #[test]
    fn hysteresis_cooldown_and_recovery_work() {
        let mut ctrl = GpuBudgetController::new();
        let policy = BudgetPolicy {
            budget: GpuBudget::P2,
            prefer_animation: false,
            allow_static_fallback: true,
            adaptive_recovery: true,
            cooldown_down_secs: 15,
            cooldown_up_secs: 45,
        };

        assert_eq!(
            ctrl.observe(5.0, 1, policy, true, false),
            BudgetAction::None
        );
        assert_eq!(
            ctrl.observe(5.0, 2, policy, true, false),
            BudgetAction::None
        );
        // Too soon for cooldown (20s >= 15s triggers step down!)
        assert_eq!(
            ctrl.observe(5.0, 20, policy, true, false),
            BudgetAction::StepDownVariant
        );
        assert_eq!(ctrl.status, BudgetStatus::ReducedQuality);

        // Next sustained overload without further step-down falls back to static.
        ctrl.observe(4.0, 30, policy, false, true);
        ctrl.observe(4.0, 32, policy, false, true);
        assert_eq!(
            ctrl.observe(4.0, 40, policy, false, true),
            BudgetAction::UseStaticFallback
        );
        assert_eq!(ctrl.status, BudgetStatus::StaticFallback);

        // Recovery after cooldown when well below 65% of 2% (1.3%).
        ctrl.samples.clear();
        ctrl.observe(0.4, 80, policy, false, true);
        ctrl.observe(0.4, 85, policy, false, true);
        assert_eq!(
            ctrl.observe(0.4, 90, policy, false, true),
            BudgetAction::StepUpVariant
        );
    }
}
