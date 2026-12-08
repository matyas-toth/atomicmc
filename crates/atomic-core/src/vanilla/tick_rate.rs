//! Tenant-scoped port of vanilla `TickRateManager` / `ServerTickRateManager`.
//!
//! Each tenant owns its own tick rate, freeze flag, step budget and sprint state, so `/tick` in one
//! world never affects another. The hypervisor drives every active tenant from one shared 20 Hz
//! loop; a tenant whose rate differs from 20 TPS runs `rate / 20` simulation ticks per global tick
//! through a fractional accumulator. At the default rate this is exactly one run per global tick,
//! so default and dormant tenants pay nothing extra.

/// Upper bound of simulation runs a single tenant may execute inside one 50 ms global tick.
/// (`/tick rate 10000` or sprinting would otherwise starve every other tenant on the pool.)
pub const MAX_RUNS_PER_GLOBAL_TICK: u32 = 64;

#[derive(Debug, Clone)]
pub struct TickRateState {
    /// Target ticks per second (vanilla `tickrate`, clamped to >= 1).
    pub tickrate: f32,
    /// `isFrozen`
    pub frozen: bool,
    /// `frozenTicksToRun`
    pub frozen_ticks_to_run: i32,
    /// `runGameElements` for the current simulation run.
    pub run_game_elements: bool,
    /// Sprint bookkeeping (`remainingSprintTicks`, `scheduledCurrentSprintTicks`, `previousIsFrozen`).
    pub remaining_sprint_ticks: i64,
    pub scheduled_sprint_ticks: i64,
    pub previous_is_frozen: bool,
    /// Simulation runs executed so far (vanilla `MinecraftServer.tickCount`; advances while frozen).
    pub server_ticks: u64,
    /// Fractional run accumulator for non-default rates.
    budget: f32,
}

impl Default for TickRateState {
    fn default() -> Self {
        Self {
            tickrate: 20.0,
            frozen: false,
            frozen_ticks_to_run: 0,
            run_game_elements: true,
            remaining_sprint_ticks: 0,
            scheduled_sprint_ticks: 0,
            previous_is_frozen: false,
            server_ticks: 0,
            budget: 0.0,
        }
    }
}

impl TickRateState {
    /// Vanilla `setTickRate`: `max(rate, 1.0)`.
    pub fn set_tick_rate(&mut self, rate: f32) {
        self.tickrate = rate.max(1.0);
    }

    pub fn nanoseconds_per_tick(&self) -> u64 {
        (1_000_000_000.0f64 / self.tickrate as f64) as u64
    }

    pub fn milliseconds_per_tick(&self) -> f32 {
        self.nanoseconds_per_tick() as f32 / 1_000_000.0
    }

    #[inline]
    pub fn runs_normally(&self) -> bool {
        self.run_game_elements
    }

    #[inline]
    pub fn is_stepping_forward(&self) -> bool {
        self.frozen_ticks_to_run > 0
    }

    #[inline]
    pub fn is_sprinting(&self) -> bool {
        self.scheduled_sprint_ticks > 0
    }

    /// Vanilla `TickRateManager.tick()`: decide whether this run advances the world.
    pub fn begin_run(&mut self) -> bool {
        self.server_ticks += 1;
        self.run_game_elements = !self.frozen || self.frozen_ticks_to_run > 0;
        if self.frozen_ticks_to_run > 0 {
            self.frozen_ticks_to_run -= 1;
        }
        self.run_game_elements
    }

    /// `stepGameIfPaused`
    pub fn step_game_if_paused(&mut self, ticks: i32) -> bool {
        if !self.frozen {
            return false;
        }
        self.frozen_ticks_to_run = ticks;
        true
    }

    /// `stopStepping`
    pub fn stop_stepping(&mut self) -> bool {
        if self.frozen_ticks_to_run > 0 {
            self.frozen_ticks_to_run = 0;
            true
        } else {
            false
        }
    }

    /// `requestGameToSprint`: returns whether a sprint was already running.
    pub fn request_sprint(&mut self, ticks: i64) -> bool {
        let was = self.remaining_sprint_ticks > 0;
        self.scheduled_sprint_ticks = ticks;
        self.remaining_sprint_ticks = ticks;
        self.previous_is_frozen = self.frozen;
        self.frozen = false;
        was
    }

    /// `finishTickSprint` (state only): returns ticks actually sprinted.
    pub fn finish_sprint(&mut self) -> i64 {
        let done = self.scheduled_sprint_ticks - self.remaining_sprint_ticks;
        self.scheduled_sprint_ticks = 0;
        self.remaining_sprint_ticks = 0;
        self.frozen = self.previous_is_frozen;
        done
    }

    /// `stopSprinting`
    pub fn stop_sprinting(&mut self) -> Option<i64> {
        (self.remaining_sprint_ticks > 0).then(|| self.finish_sprint())
    }

    /// Number of simulation runs this tenant performs during one 50 ms global tick.
    pub fn runs_for_global_tick(&mut self) -> u32 {
        if self.is_sprinting() {
            // Sprint: run as fast as the budget allows (vanilla skips sleeping between ticks).
            return MAX_RUNS_PER_GLOBAL_TICK;
        }
        if self.tickrate == 20.0 {
            self.budget = 0.0;
            return 1;
        }
        self.budget += self.tickrate / 20.0;
        let n = self.budget.floor();
        self.budget -= n;
        (n as u32).min(MAX_RUNS_PER_GLOBAL_TICK)
    }

    /// Sprint accounting for one run (`checkShouldSprintThisTick`). Returns `Some(ticks)` when the
    /// sprint just finished and a report should be sent.
    pub fn sprint_after_run(&mut self) -> Option<i64> {
        if !self.is_sprinting() || !self.run_game_elements {
            return None;
        }
        if self.remaining_sprint_ticks > 0 {
            self.remaining_sprint_ticks -= 1;
            None
        } else {
            Some(self.finish_sprint())
        }
    }
}

/// Parse a vanilla `TimeArgument` (`<n>`, `<n>t`, `<n>s`, `<n>d`, float allowed) into ticks.
pub fn parse_time_argument(s: &str, min: i32) -> Option<i32> {
    let (num, mul) = match s.chars().last()? {
        't' => (&s[..s.len() - 1], 1.0f32),
        's' => (&s[..s.len() - 1], 20.0),
        'd' => (&s[..s.len() - 1], 24000.0),
        _ => (s, 1.0),
    };
    let v: f32 = num.parse().ok()?;
    let ticks = (v * mul).round() as i32;
    (ticks >= min).then_some(ticks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_runs_exact_count_while_frozen() {
        let mut t = TickRateState::default();
        t.frozen = true;
        assert!(t.step_game_if_paused(3));
        let ran: u32 = (0..10).map(|_| t.begin_run() as u32).sum();
        assert_eq!(ran, 3);
    }

    #[test]
    fn rate_accumulator() {
        let mut t = TickRateState::default();
        t.set_tick_rate(200.0);
        assert_eq!((0..20).map(|_| t.runs_for_global_tick()).sum::<u32>(), 200);
        t.set_tick_rate(10.0);
        assert_eq!((0..20).map(|_| t.runs_for_global_tick()).sum::<u32>(), 10);
    }

    #[test]
    fn time_argument() {
        assert_eq!(parse_time_argument("5", 1), Some(5));
        assert_eq!(parse_time_argument("2s", 1), Some(40));
        assert_eq!(parse_time_argument("1d", 1), Some(24000));
        assert_eq!(parse_time_argument("0", 1), None);
    }
}
