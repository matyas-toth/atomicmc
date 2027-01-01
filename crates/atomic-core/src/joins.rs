//! `[joins]` in `server.toml` or `network.toml`: how fast players may come in.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::net::IpAddr;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// Clients hang up after 30 seconds without a packet. Who gets a place has to have time left for the way in.
const LONGEST_QUEUE: Duration = Duration::from_secs(20);
/// Places in each tick when there is no limit, for those who were waiting when it went.
const UNLIMITED: usize = 1000;

/// 0 is no limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// So long after a login, the next one from the same address is refused.
    pub seconds_per_ip: u32,
    /// The others wait for one of the next ticks.
    pub max_per_tick: u16,
}

impl Default for Limits {
    fn default() -> Self {
        Self { seconds_per_ip: 4, max_per_tick: 5 }
    }
}

impl fmt::Display for Limits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "(seconds_per_ip {}, max_per_tick {})", self.seconds_per_ip, self.max_per_tick)
    }
}

/// When each address last logged in, without those that need not wait any more.
#[derive(Default)]
struct Logins {
    last: HashMap<IpAddr, Instant>,
    tidied: Option<Instant>,
}

/// Who waits for a place. Nobody does while there are any left.
#[derive(Default)]
struct Queue {
    places: usize,
    /// Those a plugin let go first, and everybody else.
    lanes: [VecDeque<oneshot::Sender<()>>; 2],
}

/// Who came in lately, and who waits to come in.
#[derive(Default)]
pub struct Joins {
    logins: Mutex<Logins>,
    queue: Mutex<Queue>,
}

impl Joins {
    /// Lets a login from this address in, or says how many seconds are left to wait. Being refused does not make the wait
    /// longer. Everybody behind a proxy or tunnel on this machine has its address, so that one never waits.
    pub(crate) fn log_in(&self, address: IpAddr, limits: Limits, now: Instant) -> Result<(), u64> {
        let address = address.to_canonical();
        if limits.seconds_per_ip == 0 || address.is_loopback() {
            return Ok(());
        }
        let wait = Duration::from_secs(limits.seconds_per_ip.into());
        let left = |last: Instant| (last + wait).saturating_duration_since(now);
        let mut logins = self.logins.lock();
        if logins.tidied.is_none_or(|tidied| left(tidied).is_zero()) {
            logins.last.retain(|_, last| !left(*last).is_zero());
            logins.tidied = Some(now);
        }
        let left = logins.last.get(&address).map_or(Duration::ZERO, |last| left(*last));
        if left.is_zero() {
            logins.last.insert(address, now);
            return Ok(());
        }
        Err(left.as_millis().div_ceil(1000) as u64)
    }

    /// Waits for a place in one of the next ticks, first come, first served, but behind all those who go `first`. False if
    /// there are too many before.
    pub(crate) async fn place(&self, limits: Limits, first: bool) -> bool {
        if limits.max_per_tick == 0 {
            return true;
        }
        let mut turn = {
            let mut queue = self.queue.lock();
            if let Some(left) = queue.places.checked_sub(1) {
                queue.places = left;
                return true;
            }
            let (place, turn) = oneshot::channel();
            queue.lanes[usize::from(!first)].push_back(place);
            turn
        };
        // It may have come just when the time was over.
        matches!(tokio::time::timeout(LONGEST_QUEUE, &mut turn).await, Ok(Ok(()))) || turn.try_recv().is_ok()
    }

    /// The places of the next tick. Those that nobody took do not add up.
    pub(crate) fn tick(&self, limits: Limits) {
        let places = if limits.max_per_tick == 0 { UNLIMITED } else { limits.max_per_tick.into() };
        let mut queue = self.queue.lock();
        queue.places = places;
        for lane in 0..queue.lanes.len() {
            while queue.places > 0 {
                let Some(next) = queue.lanes[lane].pop_front() else { break };
                // Whoever gave up takes no place.
                if next.send(()).is_ok() {
                    queue.places -= 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { seconds_per_ip: 4, max_per_tick: 2 };

    #[test]
    fn an_address_waits_and_others_do_not() {
        let (joins, start) = (Joins::default(), Instant::now());
        let at = |ip: &str, ms: u64| joins.log_in(ip.parse().unwrap(), LIMITS, start + Duration::from_millis(ms));
        assert_eq!(at("192.0.2.1", 0), Ok(()));
        assert_eq!(at("192.0.2.1", 10), Err(4));
        assert_eq!(at("::ffff:192.0.2.1", 3500), Err(1));
        assert_eq!(at("192.0.2.2", 3500), Ok(()));
        // Having been refused does not count.
        assert_eq!(at("192.0.2.1", 4000), Ok(()));
        assert_eq!(at("192.0.2.1", 7999), Err(1));
        assert_eq!(at("192.0.2.3", 9000), Ok(()));
        assert_eq!(joins.logins.lock().last.len(), 1, "The others are forgotten");
    }

    #[test]
    fn neither_this_machine_nor_a_limit_of_0_waits() {
        let (joins, now) = (Joins::default(), Instant::now());
        let off = Limits { seconds_per_ip: 0, ..LIMITS };
        for _ in 0..3 {
            assert_eq!(joins.log_in("127.0.0.1".parse().unwrap(), LIMITS, now), Ok(()));
            assert_eq!(joins.log_in("192.0.2.1".parse().unwrap(), off, now), Ok(()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn each_tick_has_its_places() {
        let joins = std::sync::Arc::new(Joins::default());
        // Quiet ticks leave no more places than one has.
        (0..10).for_each(|_| joins.tick(LIMITS));
        let mut waiting: Vec<_> = (0..7)
            .map(|_| {
                tokio::spawn({
                    let joins = joins.clone();
                    async move { joins.place(LIMITS, false).await }
                })
            })
            .collect();
        let mut came = Vec::new();
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(1)).await;
            came.push(waiting.iter().filter(|w| w.is_finished()).count());
            joins.tick(LIMITS);
        }
        assert_eq!(came, [2, 4, 6, 7]);
        // Somebody who gave up takes no place.
        joins.tick(LIMITS);
        assert!(joins.place(LIMITS, false).await && joins.place(LIMITS, false).await);
        waiting.push(tokio::spawn({
            let joins = joins.clone();
            async move { joins.place(LIMITS, false).await }
        }));
        tokio::time::sleep(Duration::from_millis(1)).await;
        waiting.pop().unwrap().abort();
        tokio::time::sleep(Duration::from_millis(1)).await;
        joins.tick(LIMITS);
        assert_eq!(joins.queue.lock().places, 2);
        // Without a limit nobody waits, and too long a queue ends.
        assert!(joins.place(LIMITS, false).await && joins.place(LIMITS, false).await);
        assert!(joins.place(Limits { max_per_tick: 0, ..LIMITS }, false).await);
        assert!(!joins.place(LIMITS, false).await);
    }

    #[tokio::test(start_paused = true)]
    async fn some_go_before_all_others() {
        let joins = std::sync::Arc::new(Joins::default());
        let order = std::sync::Arc::new(Mutex::new(Vec::new()));
        for (name, first) in [("a", false), ("b", false), ("c", true), ("d", false), ("e", true)] {
            let (joins, order) = (joins.clone(), order.clone());
            tokio::spawn(async move {
                if joins.place(Limits { max_per_tick: 1, ..LIMITS }, first).await {
                    order.lock().push(name);
                }
            });
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        for _ in 0..5 {
            joins.tick(Limits { max_per_tick: 1, ..LIMITS });
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(*order.lock(), ["c", "e", "a", "b", "d"]);
    }
}
