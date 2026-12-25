//! Where the ticks go: server_profile <port> <data dir> <seconds> <normal|flat> [depth]
//! Serves like `atomic-server`, with all worlds ticking on one thread that is sampled for the
//! last part of the time. Connect players with `atomic-bench density`.
#[cfg(windows)]
#[path = "../../atomic-world/examples/common/sampler.rs"]
mod sampler;

#[cfg(windows)]
fn main() {
    use atomic_core::hypervisor::{Hypervisor, HypervisorConfig};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seconds: u64 = a[2].parse().unwrap();
    let cfg = HypervisorConfig {
        data_dir: a[1].clone().into(),
        level_type: atomic_world::source::LevelType::from_name(&a[3]).unwrap(),
        max_view_distance: 4,
        ..Default::default()
    };
    atomic_world::chunk_store::enable(&cfg.data_dir.join("chunks"), 4 << 30);
    let hv = Hypervisor::new(cfg).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let port = a[0].clone();
    let h = hv.clone();
    rt.spawn(async move {
        let l = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await.unwrap();
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(atomic_core::conn::handle_connection(s, h.clone()));
        }
    });
    let done = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let mut watch = None;
    let (mut spent, mut ticks) = (Duration::ZERO, 0);
    while start.elapsed().as_secs() < seconds {
        if watch.is_none() && start.elapsed().as_secs() >= seconds * 2 / 3 {
            watch = Some(sampler::watch(sampler::this_thread(), done.clone()));
        }
        let t = Instant::now();
        hv.tick_all_active();
        if watch.is_some() {
            (spent, ticks) = (spent + t.elapsed(), ticks + 1);
        }
        std::thread::sleep(Duration::from_millis(50).saturating_sub(t.elapsed()));
    }
    done.store(true, Ordering::Relaxed);
    let l = watch.unwrap().join().unwrap();
    println!("{:.2} ms per tick, {} worlds", spent.as_secs_f64() * 1e3 / ticks as f64, hv.active_tenants.len());
    for t in hv.active_tenants.iter().take(3) {
        let g = t.inner.lock();
        let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
        g.mobs.iter().for_each(|m| *kinds.entry(m.def().name).or_default() += 1);
        println!("{} players, {} mobs {kinds:?}", g.players.len(), g.mobs.len());
    }
    sampler::report(&l, a.get(4).map_or(2, |d| d.parse().unwrap()));
    std::process::exit(0);
}

#[cfg(not(windows))]
fn main() {}
