mod api;
mod console;
mod layout;
mod log;
mod migrate;
mod plugin;
mod signals;
mod test_host;
mod tick_clock;
mod typing;
mod velocity;

use atomic_core::conn::handle_connection;
use atomic_core::{Hypervisor, HypervisorConfig};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tracing::{error, info};

/// The Minecraft version and the number of the build, which release builds get from CI.
static VERSION: LazyLock<String> =
    LazyLock::new(|| format!("{}-{}", atomic_protocol::MC_VERSION, option_env!("ATOMIC_BUILD").unwrap_or("dev")));

#[derive(Parser, Debug)]
#[command(name = "atomic-server", version = VERSION.as_str(), about = "AtomicMC Multi-Tenant Serverless Minecraft 1.21.8 Hypervisor")]
struct Args {
    /// Directory containing server.toml or network.toml
    #[arg(long, default_value = ".", global = true)]
    root: PathBuf,

    #[command(subcommand)]
    command: Option<Command>,

    /// Minecraft TCP listener address (single port shared by unlimited tenants via SNI hostname)
    #[arg(long)]
    bind: Option<String>,

    /// Lightweight HTTP JSON metrics & control endpoint
    #[arg(long)]
    metrics_bind: Option<String>,

    /// Enable legacy hostname routing with this sharded storage directory
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Number of WAL storage shards (fixed OS FD count for unlimited tenants)
    #[arg(long, default_value_t = 16)]
    storage_shards: usize,

    /// Maximum view distance in chunks (radius)
    #[arg(long)]
    view_distance: Option<i32>,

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

    /// Threads for the ticks of worlds and the chunks they send (0 = half of the CPU, from 2 to 8)
    #[arg(long, default_value_t = 0)]
    tick_threads: usize,

    /// Minimum number of active worlds before using the parallel tick worker pool.
    #[arg(long, default_value_t = 2)]
    parallel_tick_min: usize,

    /// Retain recent per-tick timings for GET /api/v1/tick-profile.
    #[arg(long)]
    profile_ticks: bool,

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
    #[arg(long)]
    level_type: Option<String>,

    /// Finished chunks kept in memory for all worlds together (about 25 KB each)
    #[arg(long, default_value_t = 8192)]
    chunk_cache: usize,

    /// Megabytes of generated chunks to keep on disk, so that worlds wake without generating again
    #[arg(long, default_value_t = 4096)]
    chunk_disk_mb: u64,

    /// Disable ambient mobs per tenant
    #[arg(long, default_value_t = false)]
    no_mobs: bool,

    /// Load plugins anew whenever their files change
    #[arg(long)]
    watch_plugins: bool,

    /// Default gamemode for newly provisioned worlds (0=Survival, 1=Creative)
    #[arg(long)]
    gamemode: Option<u8>,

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

#[derive(Subcommand, Debug)]
enum Command {
    /// Upgrade a stopped standalone server to a Network with survival/main as its entry
    Upgrade {
        /// Describe the upgrade without moving any server data
        #[arg(long)]
        preview: bool,
    },
    /// Turn lists of operators into ranks now, instead of with the next start
    Migrate {
        /// Describe what would happen without changing anything
        #[arg(long)]
        preview: bool,
        /// Also make this player an admin of the whole Network. May be given several times
        #[arg(long, value_name = "PLAYER")]
        admin: Vec<String>,
    },
    /// Make a player an admin of the whole Network while the server is stopped
    Op { player: String },
    /// Create and check plugins
    #[command(subcommand)]
    Plugin(plugin::Command),
    /// Run a server for tests that is driven by JSON lines on stdin. See docs/sdk/testing.md
    TestHost,
}

fn main() {
    let args = Args::parse();
    let result = match args.command {
        Some(Command::Plugin(command)) => plugin::run(command),
        Some(Command::TestHost) => test_host::run(),
        _ => run(args),
    };
    if let Err(error) = result {
        eprintln!("AtomicMC: {error}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let has_layout = args.root.join("server.toml").try_exists()?
        || args.root.join("network.toml").try_exists()?
        || args.root.join("state/upgrade-in-progress").try_exists()?;
    let legacy_dir = args.root.join("atomic_data");
    let explicit_legacy = args.data_dir.is_some();
    let legacy = explicit_legacy || (args.command.is_none() && !has_layout && legacy_dir.try_exists()?);
    if legacy && args.command.is_some() {
        return Err("This command expects a server with server.toml or network.toml in --root. Omit --data-dir.".into());
    }
    let _layout_lock = if legacy { None } else { Some(layout::lock(&args.root)?) };
    match args.command {
        Some(Command::Upgrade { preview }) => return layout::upgrade(&args.root, preview),
        Some(Command::Migrate { preview, admin }) => return migrate::run(&args.root, preview, &admin),
        Some(Command::Op { player }) => return migrate::run(&args.root, false, &[player]),
        _ => {}
    }
    if !legacy && args.provision_tenants != 0 {
        return Err("--provision-tenants requires --data-dir and legacy hostname routing.".into());
    }
    let managed = if legacy { None } else { Some(layout::load(&args.root)?) };
    let data_dir = args.data_dir.unwrap_or_else(|| if legacy { legacy_dir } else { args.root.join("state") });
    let bind = args
        .bind
        .clone()
        .unwrap_or_else(|| managed.as_ref().map_or_else(|| "127.0.0.1:25565".into(), |layout| layout.bind.to_string()));
    let metrics_bind = args.metrics_bind.clone().unwrap_or_else(|| {
        managed.as_ref().map_or_else(|| "127.0.0.1:25580".into(), |layout| layout.metrics_bind.to_string())
    });
    let online_mode = args.online_mode || managed.as_ref().is_some_and(|layout| layout.online_mode);
    let velocity = managed.as_ref().and_then(|layout| layout.velocity.as_ref());
    velocity::check(velocity, online_mode)?;
    let velocity = velocity.map(|velocity| velocity.secret(&args.root)).transpose()?;
    let level_type = args
        .level_type
        .as_deref()
        .map(|name| atomic_world::source::LevelType::from_name(name).ok_or("level type must be normal or flat"))
        .transpose()?;
    if args.view_distance.is_some_and(|vd| !(2..=32).contains(&vd)) || args.gamemode.is_some_and(|mode| mode > 3) {
        return Err("view distance must be 2–32 and gamemode must be 0–3".into());
    }
    let (view_distance, gamemode, shared_seed) = (args.view_distance, args.gamemode, args.shared_seed);
    let listeners = (args.online_mode, bind.parse().ok(), metrics_bind.parse().ok());
    let (own_bind, own_metrics) = (args.bind.is_some(), args.metrics_bind.is_some());
    let instance = Box::new(move |instance: &mut atomic_core::layout::Instance| {
        if let Some(vd) = view_distance {
            instance.settings.view_distance = vd;
        }
        if let Some(mode) = gamemode {
            instance.commanded.lock().override_gamemode(mode);
        }
        if let Some(level) = level_type {
            instance.level_type = level;
        }
        if let Some(seed) = shared_seed {
            instance.seed = Some(seed);
        }
    });
    let server = Box::new(move |loaded: &mut layout::Loaded| {
        loaded.online_mode |= listeners.0;
        if let Some(bind) = listeners.1.filter(|_| own_bind) {
            loaded.bind = bind;
        }
        if let Some(bind) = listeners.2.filter(|_| own_metrics) {
            loaded.metrics_bind = bind;
        }
    });
    let adjust = layout::Adjust { instance, server };
    // Instances of a Network have limits of their own, which can change while the server runs.
    let max_view_distance = if managed.is_some() { 32 } else { args.view_distance.unwrap_or(4) };

    let _log = match &managed {
        Some(loaded) => Some(log::start(&args.root.join("logs"), loaded.logs, loaded.network)?),
        None => {
            let lines = log::Lines { time: true };
            tracing_subscriber::fmt().with_env_filter(log::filter()).event_format(lines).init();
            None
        }
    };
    let topology = managed
        .map(|mut loaded| {
            adjust.apply(&mut loaded);
            loaded.open(&args.root, adjust)
        })
        .transpose()
        .inspect_err(|e| log::only_in_file(tracing::Level::ERROR, "atomic_server", &format!("Could not start: {e}")))?;

    let boot_t0 = Instant::now();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(args.io_threads.max(1))
        .thread_name("atomic-io")
        .enable_all()
        .build()
        .expect("failed to create tokio runtime");

    rt.block_on(async move {
        let cfg = HypervisorConfig {
            bind_addr: bind.clone(),
            data_dir: data_dir.clone(),
            storage_shards: args.storage_shards,
            max_view_distance,
            default_gamemode: args.gamemode.unwrap_or(0),
            default_max_players: 20,
            compression_threshold: if args.compression == 0 {
                None
            } else {
                Some(args.compression)
            },
            hibernate_grace_ticks: args.hibernate_ticks,
            wire_cache_entries: args.wire_cache,
            tick_threads: if args.tick_threads == 0 {
                std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8))
            } else {
                args.tick_threads
            },
            parallel_tick_min: args.parallel_tick_min.max(1),
            profile_ticks: args.profile_ticks,
            chunk_threads: if args.chunk_threads == 0 {
                std::thread::available_parallelism()
                    .map(|n| n.get().saturating_sub(2).clamp(2, 4))
                    .unwrap_or(2)
            } else {
                args.chunk_threads
            },
            spawn_ambient_mobs: !args.no_mobs,
            online_mode,
            velocity,
            session_server_url: args.session_server.clone(),
            shared_template_seed: args.shared_seed,
            level_type: level_type.unwrap_or(atomic_world::source::LevelType::Normal),
        };

        atomic_world::source::set_chunk_cache_size(args.chunk_cache);
        atomic_world::chunk_store::enable(&data_dir.join("chunks"), args.chunk_disk_mb << 20);
        atomic_world::chunk_store::keep_in(&data_dir.join("pregenerated"));
        let hv = Hypervisor::with_layout(cfg, topology).expect("failed to initialize AtomicMC hypervisor");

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
        let bind_sock_addr: std::net::SocketAddr = bind.parse()
            .expect("invalid --bind socket address");
        let mc_sock = tokio::net::TcpSocket::new_v4().expect("failed to create v4 socket");
        let _ = mc_sock.set_reuseaddr(true);
        mc_sock.bind(bind_sock_addr).expect("failed to bind Minecraft TCP socket");
        let mc_listener = mc_sock
            .listen(4096)
            .expect("failed to listen on Minecraft TCP socket");
        let metrics_listener = TcpListener::bind(&metrics_bind)
            .await
            .expect("failed to bind metrics TCP listener");

        // Before it says that it is ready and shows a prompt: whoever sees that may stop it right away.
        let stopped = signals::stop();
        let boot_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;
        info!(
            "AtomicMC {} (proto {}) ready in {:.2} ms | MC={} | Metrics=http://{}/metrics | KnownTenants={} | SharedAssets={} B",
            *VERSION,
            atomic_protocol::PROTOCOL_VERSION,
            boot_ms,
            bind,
            metrics_bind,
            hv.store.known_tenant_count(),
            hv.protocol_assets.total_shared_bytes(),
        );

        // Unified 20 TPS Epoch Tick Loop
        let hv_tick = Arc::clone(&hv);
        tokio::spawn(async move {
            let mut clock = tick_clock::TickClock::new(tokio::time::Instant::now());
            let mut due = tokio::time::Instant::now();
            loop {
                tokio::time::sleep_until(due).await;
                // It writes files as well, which can take seconds on a busy disk. What else this thread has to do,
                // such as answering `/metrics`, goes on in another one.
                due = tokio::task::block_in_place(|| {
                    hv_tick.tick_all_active();
                    clock.next(tokio::time::Instant::now(), || hv_tick.sprints())
                });
            }
        });

        if let Some(layout) = hv.layout.clone().filter(|_| args.watch_plugins) {
            std::thread::Builder::new()
                .name("plugin-watch".into())
                .spawn(move || plugin::watch(&layout))
                .expect("failed to spawn a thread");
        }

        // Vanilla-style server console on stdin.
        let hv_console = Arc::clone(&hv);
        std::thread::Builder::new()
            .name("console".into())
            .spawn(move || {
                use std::io::{BufRead, Read};
                let run = |line: &str| {
                    let line = line.trim();
                    if !line.is_empty() {
                        log::only_in_file(tracing::Level::INFO, "console", &format!("> {line}"));
                    }
                    let said = console::run(&hv_console, line);
                    said.lines.iter().for_each(|line| log::answer(line));
                    if said.stop {
                        log::flush();
                        typing::restore();
                        std::process::exit(0);
                    }
                };
                let stdin = std::io::stdin();
                if !log::started() || !typing::begin() {
                    stdin.lock().lines().map_while(Result::ok).for_each(|line| run(&line));
                    return;
                }
                let mut editor = typing::Editor::default();
                let (mut stdin, mut bytes) = (stdin.lock(), [0; 1024]);
                loop {
                    log::typed(Some(editor.line.clone()));
                    let n = match stdin.read(&mut bytes) {
                        Ok(n) if n != 0 => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        // The terminal is gone.
                        _ => break,
                    };
                    for byte in &bytes[..n] {
                        if let Some(line) = editor.byte(*byte) {
                            log::entered(&line);
                            run(&line);
                        }
                    }
                }
                log::typed(None);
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

        let why = stopped.await;
        log::typed(None);
        info!("Shutting down AtomicMC ({why}), flushing active tenants...");
        accept_task.abort();
        hv.stop();
        info!("Shutdown complete.");
        log::flush();
        typing::restore();
    });
    Ok(())
}
