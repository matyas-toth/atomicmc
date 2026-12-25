mod api;

use atomic_core::conn::handle_connection;
use atomic_core::{Hypervisor, HypervisorConfig};
use clap::Parser;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tracing::{error, info};

#[derive(Parser, Debug)]
#[command(name = "atomic-server", about = "AtomicMC Multi-Tenant Serverless Minecraft 1.21.8 Hypervisor")]
struct Args {
    /// Minecraft TCP listener address (single port shared by unlimited tenants via SNI hostname)
    #[arg(long, default_value = "127.0.0.1:25565")]
    bind: String,

    /// Lightweight HTTP JSON metrics & control endpoint
    #[arg(long, default_value = "127.0.0.1:25580")]
    metrics_bind: String,

    /// Sharded CoW delta storage directory
    #[arg(long, default_value = "./atomic_data")]
    data_dir: PathBuf,

    /// Number of WAL storage shards (fixed OS FD count for unlimited tenants)
    #[arg(long, default_value_t = 16)]
    storage_shards: usize,

    /// Maximum view distance in chunks (radius)
    #[arg(long, default_value_t = 4)]
    view_distance: i32,

    /// Compression threshold bytes (0 disables zlib compression for max throughput)
    #[arg(long, default_value_t = 256)]
    compression: usize,

    /// Ticks to wait with 0 players before hibernating a tenant (20 ticks = 1s)
    #[arg(long, default_value_t = 20)]
    hibernate_ticks: u64,

    /// Global bounded wire-chunk cache entries
    #[arg(long, default_value_t = 4096)]
    wire_cache: usize,

    /// Tokio I/O worker threads (kept bounded for OS headroom)
    #[arg(long, default_value_t = 2)]
    io_threads: usize,

    /// Dedicated 20 TPS simulation tick worker threads (isolated from chunk gen!)
    #[arg(long, default_value_t = 2)]
    tick_threads: usize,

    /// Dedicated chunk generation & Zlib compression worker threads (0 = auto-detect up to 4 cores)
    #[arg(long, default_value_t = 0)]
    chunk_threads: usize,

    /// Pre-provision N dormant persistent Minecraft worlds into Frozen storage on boot
    #[arg(long, default_value_t = 0)]
    provision_tenants: usize,

    /// Optional shared template seed for all auto-created worlds (tests template CoW dedup)
    #[arg(long)]
    shared_seed: Option<u64>,

    /// `level-type` of newly created worlds: normal or flat
    #[arg(long, default_value = "normal")]
    level_type: String,

    /// Finished chunks kept in memory for all worlds together (about 25 KB each)
    #[arg(long, default_value_t = 8192)]
    chunk_cache: usize,

    /// Megabytes of generated chunks to keep on disk, so that worlds wake without generating again
    #[arg(long, default_value_t = 4096)]
    chunk_disk_mb: u64,

    /// Disable ambient mobs per tenant
    #[arg(long, default_value_t = false)]
    no_mobs: bool,

    /// Default gamemode for newly provisioned worlds (0=Survival, 1=Creative)
    #[arg(long, default_value_t = 0)]
    gamemode: u8,

    /// Enable Mojang online-mode authentication (RSA-1024 + AES-128-CFB8)
    #[arg(long, default_value_t = false)]
    online_mode: bool,

    /// Session server URL for online-mode auth (defaults to official Mojang sessionserver)
    #[arg(long, default_value = "https://sessionserver.mojang.com")]
    session_server: String,

    /// Optional Bearer API key for securing the REST v1 Control Plane API
    #[arg(long)]
    api_key: Option<String>,
}

fn main() {
    let args = Args::parse();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "atomic_server=info,atomic_core=info".into()),
        )
        .init();

    let boot_t0 = Instant::now();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(args.io_threads.max(1))
        .thread_name("atomic-io")
        .enable_all()
        .build()
        .expect("failed to create tokio runtime");

    rt.block_on(async move {
        let cfg = HypervisorConfig {
            bind_addr: args.bind.clone(),
            data_dir: args.data_dir.clone(),
            storage_shards: args.storage_shards,
            max_view_distance: args.view_distance,
            default_gamemode: args.gamemode,
            default_max_players: 20,
            compression_threshold: if args.compression == 0 {
                None
            } else {
                Some(args.compression)
            },
            hibernate_grace_ticks: args.hibernate_ticks,
            wire_cache_entries: args.wire_cache,
            tick_threads: args.tick_threads,
            chunk_threads: if args.chunk_threads == 0 {
                std::thread::available_parallelism()
                    .map(|n| n.get().saturating_sub(2).clamp(2, 4))
                    .unwrap_or(2)
            } else {
                args.chunk_threads
            },
            spawn_ambient_mobs: !args.no_mobs,
            online_mode: args.online_mode,
            session_server_url: args.session_server.clone(),
            shared_template_seed: args.shared_seed,
            level_type: atomic_world::source::LevelType::from_name(&args.level_type).unwrap_or_else(|| {
                eprintln!("unknown level type {:?}, use normal or flat", args.level_type);
                std::process::exit(2);
            }),
        };

        atomic_world::source::set_chunk_cache_size(args.chunk_cache);
        atomic_world::chunk_store::enable(&std::path::Path::new(&args.data_dir).join("chunks"), args.chunk_disk_mb << 20);
        let hv = Hypervisor::new(cfg).expect("failed to initialize AtomicMC hypervisor");

        if args.provision_tenants > 0 {
            let pt0 = Instant::now();
            let count = hv
                .provision_dormant_tenants("t", args.provision_tenants)
                .expect("failed to provision dormant tenants");
            info!(
                "Provisioned {} dormant persistent worlds in {:.2} ms (disk: {:.2} MB)",
                count,
                pt0.elapsed().as_secs_f64() * 1000.0,
                hv.store.total_disk_bytes() as f64 / (1024.0 * 1024.0)
            );
        }

        // High-backlog TCP listener (4096 backlog vs OS default 128) for burst join storms!
        let bind_sock_addr: std::net::SocketAddr = args
            .bind
            .parse()
            .expect("invalid --bind socket address");
        let mc_sock = tokio::net::TcpSocket::new_v4().expect("failed to create v4 socket");
        let _ = mc_sock.set_reuseaddr(true);
        mc_sock.bind(bind_sock_addr).expect("failed to bind Minecraft TCP socket");
        let mc_listener = mc_sock
            .listen(4096)
            .expect("failed to listen on Minecraft TCP socket");
        let metrics_listener = TcpListener::bind(&args.metrics_bind)
            .await
            .expect("failed to bind metrics TCP listener");

        let boot_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;
        info!(
            "AtomicMC {} (proto {}) ready in {:.2} ms | MC={} | Metrics=http://{}/metrics | KnownTenants={} | SharedAssets={} B",
            atomic_protocol::MC_VERSION,
            atomic_protocol::PROTOCOL_VERSION,
            boot_ms,
            args.bind,
            args.metrics_bind,
            hv.store.known_tenant_count(),
            hv.protocol_assets.total_shared_bytes(),
        );

        // Unified 20 TPS Epoch Tick Loop
        let hv_tick = Arc::clone(&hv);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(50));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                hv_tick.tick_all_active();
            }
        });

        // Vanilla-style server console on stdin (`save-all [flush]`, `stop`).
        let hv_console = Arc::clone(&hv);
        std::thread::Builder::new()
            .name("console".into())
            .spawn(move || {
                use std::io::BufRead;
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    let cmd = line.trim();
                    match cmd.split_whitespace().next() {
                        Some("save-all") => {
                            println!("Saving the game (this may take a moment!)");
                            let n = hv_console.save_all_vanilla();
                            println!("Saved the game ({n} region files)");
                        }
                        Some("stop") => {
                            println!("Stopping the server");
                            hv_console.save_all_vanilla();
                            println!("Saved the game");
                            std::process::exit(0);
                        }
                        Some(_) => println!("Unknown console command: {cmd}"),
                        None => {}
                    }
                }
            })
            .expect("failed to spawn console thread");

        // 5-second background task scheduler sweep for active tenants
        let hv_sched = Arc::clone(&hv);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                hv_sched.sweep_due_schedules();
            }
        });

        // REST v1 Control Plane & Metrics API
        let hv_metrics = Arc::clone(&hv);
        let api_key_arc = args.api_key.map(Arc::new);
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = metrics_listener.accept().await else {
                    continue;
                };
                let hv_req = Arc::clone(&hv_metrics);
                let key_req = api_key_arc.clone();
                tokio::spawn(async move {
                    api::handle_http(sock, hv_req, key_req).await;
                });
            }
        });

        // Single TCP Accept Loop serving unlimited virtual Minecraft servers!
        let hv_accept = Arc::clone(&hv);
        let accept_task = tokio::spawn(async move {
            loop {
                match mc_listener.accept().await {
                    Ok((stream, _peer)) => {
                        let hv_conn = Arc::clone(&hv_accept);
                        tokio::spawn(handle_connection(stream, hv_conn));
                    }
                    Err(e) => {
                        error!("accept error: {e}");
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
            }
        });

        let _ = tokio::signal::ctrl_c().await;
        info!("Shutting down AtomicMC, flushing active tenants...");
        accept_task.abort();
        hv.flush_all_active();
        info!("Shutdown complete.");
    });
}
