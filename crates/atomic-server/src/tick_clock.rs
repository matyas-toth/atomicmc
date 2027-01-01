//! When the next tick is due, as in `MinecraftServer.runServer`.

use std::time::Duration;
use tokio::time::Instant;

const TICK: Duration = Duration::from_millis(50);
/// `OVERLOADED_THRESHOLD_NANOS` and 20 ticks. What is later than that is left out.
const MOST_BEHIND: Duration = Duration::from_secs(2);

/// Ticks that are late follow each other without a pause, so that the time of day and everything else that counts
/// ticks keeps up with the clock on the wall.
pub struct TickClock {
    due: Instant,
}

impl TickClock {
    /// The first tick begins now.
    pub fn new(now: Instant) -> Self {
        Self { due: now + TICK }
    }

    /// When the tick after this one begins. `sprints` is only asked if that one is late: the ticks of `/tick sprint` take as long
    /// as they may, which is nothing to catch up on.
    pub fn next(&mut self, now: Instant, sprints: impl FnOnce() -> bool) -> Instant {
        let behind = now.saturating_duration_since(self.due);
        if behind > MOST_BEHIND || (behind >= TICK && sprints()) {
            self.due += TICK * (behind.as_millis() / TICK.as_millis()) as u32;
        }
        let due = self.due;
        self.due += TICK;
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many ticks begin within so many milliseconds, if the one with that index takes longer than the others.
    fn ticks(within: u64, slow: usize, takes: u64, sprints: bool) -> usize {
        let begin = Instant::now();
        let (mut clock, mut now) = (TickClock::new(begin), begin);
        for n in 0.. {
            if now >= begin + Duration::from_millis(within) {
                return n;
            }
            now += Duration::from_millis(if n == slow { takes } else { 1 });
            now = now.max(clock.next(now, || sprints));
        }
        unreachable!()
    }

    #[test]
    fn late_ticks_are_made_up_for() {
        assert_eq!(ticks(5000, usize::MAX, 0, false), 100);
        for takes in [51, 120, 1500, 2000] {
            assert_eq!(ticks(5000, 10, takes, false), 100, "{takes} ms");
        }
    }

    #[test]
    fn a_long_hang_is_left_out() {
        // The tick after it was due 50 ms after its begin, so it is 3950 ms or 79 ticks late.
        assert_eq!(ticks(10_000, 10, 4000, false), 200 - 79);
    }

    #[test]
    fn a_sprint_leaves_nothing_to_catch_up_on() {
        assert_eq!(ticks(5000, 10, 1050, true), 100 - 20);
    }

    #[test]
    fn a_server_that_is_always_too_slow_does_not_pause() {
        let begin = Instant::now();
        let (mut clock, mut now) = (TickClock::new(begin), begin);
        for _ in 0..1000 {
            now += Duration::from_millis(60);
            assert!(clock.next(now, || false) <= now);
        }
    }
}
