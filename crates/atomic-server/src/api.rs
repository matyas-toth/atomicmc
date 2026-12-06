//! Production REST v1 Control Plane API for AtomicMC (Pterodactyl Parity).
//!
//! Endpoints:
//! - Fleet: /api/v1/metrics, /api/v1/tenants, /api/v1/fleet/{provision,hibernate-all,flush,load-test}
//! - Power & Console: /api/v1/tenants/{host}/{wake,hibernate,restart,command,logs,reset}
//! - Files (Sandboxed): /api/v1/tenants/{host}/files[/{read,write,upload,download,mkdir,rename,copy,bulk-delete}]
//! - Settings & Access: /api/v1/tenants/{host}/{settings,access,aliases,audit}
//! - CoW Backups: /api/v1/tenants/{host}/backups[/{id}[/restore]]
//! - Schedules: /api/v1/tenants/{host}/schedules[/{id}[/run]]

use atomic_core::files;
use atomic_core::panel::{self, AccessLists, ScheduleTask, TenantSettings};
use atomic_core::Hypervisor;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Deserialize)]
struct CreateTenantReq {
    host: String,
    seed: Option<String>,
    gamemode: Option<u8>,
    max_players: Option<u16>,
    motd: Option<String>,
    #[serde(default)]
    wake_now: bool,
}

#[derive(Deserialize)]
struct UpdateTenantReq {
    motd: Option<String>,
    max_players: Option<u16>,
    gamemode: Option<u8>,
}

#[derive(Deserialize)]
struct HibernateReq {
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
struct CommandReq {
    command: String,
}

#[derive(Deserialize)]
struct ProvisionFleetReq {
    #[serde(default = "default_prefix")]
    prefix: String,
    count: usize,
    shared_seed: Option<String>,
    gamemode: Option<u8>,
    max_players: Option<u16>,
}

fn default_prefix() -> String {
    "srv-".into()
}

#[derive(Deserialize)]
struct LoadTestReq {
    #[serde(default = "default_load_tenants")]
    tenants: usize,
    #[serde(default = "default_load_players")]
    players_per_tenant: usize,
    #[serde(default = "default_load_secs")]
    hold_secs: u64,
    #[serde(default = "default_load_prefix")]
    prefix: String,
}

fn default_load_tenants() -> usize { 10 }
fn default_load_players() -> usize { 1 }
fn default_load_secs() -> u64 { 10 }
fn default_load_prefix() -> String { "live-".into() }

#[derive(Deserialize)]
struct WriteFileReq {
    path: String,
    content: String,
}

#[derive(Deserialize)]
struct UploadFileReq {
    path: String,
    content_base64: String,
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
}

#[derive(Deserialize)]
struct RenameCopyReq {
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct BulkDeleteReq {
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct UpdateSettingsReq {
    motd: Option<String>,
    max_players: Option<u16>,
    gamemode: Option<u8>,
    settings: TenantSettings,
}

#[derive(Deserialize)]
struct UpdateAccessReq {
    whitelist_enabled: Option<bool>,
    access: AccessLists,
}

#[derive(Deserialize)]
struct CreateBackupReq {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct AliasReq {
    alias: String,
}

#[derive(Deserialize)]
struct ResetWorldReq {
    seed: Option<String>,
}

enum HttpResponse {
    Json(u16, String),
    Binary { filename: String, bytes: Vec<u8> },
}

pub async fn handle_http(
    mut sock: TcpStream,
    hv: Arc<Hypervisor>,
    api_key: Option<Arc<String>>,
) {
    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];

    let header_end;
    loop {
        let n = match sock.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        raw.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&raw) {
            header_end = pos;
            break;
        }
        if raw.len() > 65_536 {
            let _ = write_json(&mut sock, 413, r#"{"error":"headers too large"}"#).await;
            return;
        }
    }

    let head_str = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut lines = head_str.split("\r\n");
    let first_line = lines.next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let full_target = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut auth_header: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            if kl == "content-length" {
                content_length = v.trim().parse().unwrap_or(0);
            } else if kl == "authorization" {
                auth_header = Some(v.trim().to_string());
            }
        }
    }

    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, PUT, PATCH, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nAccess-Control-Max-Age: 86400\r\nConnection: close\r\n\r\n";
        let _ = sock.write_all(resp.as_bytes()).await;
        return;
    }

    let body_start = header_end + 4;
    if content_length > 24 * 1024 * 1024 {
        let _ = write_json(&mut sock, 413, r#"{"error":"body too large (max 24 MB)"}"#).await;
        return;
    }
    while raw.len() < body_start + content_length {
        let n = match sock.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        raw.extend_from_slice(&chunk[..n]);
    }
    let body = if raw.len() >= body_start {
        &raw[body_start..(body_start + content_length).min(raw.len())]
    } else {
        &[]
    };

    if let Some(expected) = &api_key {
        let ok = auth_header
            .as_deref()
            .and_then(|h| h.strip_prefix("Bearer "))
            .map(|t| t == expected.as_str())
            .unwrap_or(false);
        if !ok {
            let _ = write_json(&mut sock, 401, r#"{"error":"unauthorized"}"#).await;
            return;
        }
    }

    let (path, query_str) = full_target
        .split_once('?')
        .map(|(p, q)| (p, q))
        .unwrap_or((full_target, ""));
    let query = parse_query(query_str);

    match route(method, path, &query, body, &hv).await {
        HttpResponse::Json(status, json_body) => {
            let _ = write_json(&mut sock, status, &json_body).await;
        }
        HttpResponse::Binary { filename, bytes } => {
            let _ = write_binary(&mut sock, &filename, &bytes).await;
        }
    }
}

async fn route(
    method: &str,
    path: &str,
    query: &HashMap<String, String>,
    body: &[u8],
    hv: &Arc<Hypervisor>,
) -> HttpResponse {
    let ok_json = |val: serde_json::Value| HttpResponse::Json(200, val.to_string());
    let err_json = |code: u16, msg: &str| {
        HttpResponse::Json(code, serde_json::json!({"error": msg}).to_string())
    };

    match (method, path) {
        ("GET", "/health") | ("GET", "/api/v1/health") => {
            return HttpResponse::Json(200, r#"{"ok":true,"engine":"AtomicMC"}"#.into());
        }
        ("GET", "/metrics") | ("GET", "/api/v1/metrics") => {
            let m = hv.metrics();
            return HttpResponse::Json(200, serde_json::to_string(&m).unwrap_or_else(|_| "{}".into()));
        }
        ("POST", "/flush") | ("POST", "/api/v1/fleet/flush") => {
            hv.flush_all_active();
            return HttpResponse::Json(200, r#"{"ok":true,"action":"flushed"}"#.into());
        }
        ("POST", "/provision") => {
            let count = query.get("count").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1000);
            let t0 = Instant::now();
            return match hv.provision_dormant_tenants("p", count) {
                Ok(n) => ok_json(serde_json::json!({
                    "ok": true,
                    "provisioned": n,
                    "elapsed_ms": t0.elapsed().as_secs_f64() * 1000.0,
                    "total_known_tenants": hv.store.known_tenant_count(),
                    "disk_bytes": hv.store.total_disk_bytes()
                })),
                Err(e) => err_json(500, &e.to_string()),
            };
        }
        ("POST", "/api/v1/fleet/provision") => {
            let req: ProvisionFleetReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return err_json(400, &e.to_string()),
            };
            let seed = req.shared_seed.as_deref().filter(|s| !s.trim().is_empty()).map(parse_seed_str);
            let t0 = Instant::now();
            return match hv.provision_fleet(&req.prefix, req.count, seed, req.gamemode, req.max_players) {
                Ok(n) => ok_json(serde_json::json!({
                    "ok": true,
                    "provisioned": n,
                    "elapsed_ms": (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
                    "total_known_tenants": hv.store.known_tenant_count(),
                    "disk_bytes": hv.store.total_disk_bytes()
                })),
                Err(e) => err_json(500, &e.to_string()),
            };
        }
        ("POST", "/api/v1/fleet/hibernate-all") => {
            let req: HibernateReq = serde_json::from_slice(body).unwrap_or(HibernateReq { force: true });
            let n = hv.hibernate_all(req.force);
            return ok_json(serde_json::json!({ "ok": true, "hibernated": n }));
        }
        ("POST", "/api/v1/fleet/load-test") => {
            let req: LoadTestReq = serde_json::from_slice(body).unwrap_or(LoadTestReq {
                tenants: 10,
                players_per_tenant: 1,
                hold_secs: 10,
                prefix: "live-".into(),
            });
            let tenants = req.tenants.clamp(1, 500);
            let ppt = req.players_per_tenant.clamp(1, 10);
            let hold = req.hold_secs.clamp(2, 30);
            let bind_addr = hv.config.bind_addr.clone();
            let bench_exe = std::env::current_exe().ok().and_then(|p| {
                let name = if cfg!(windows) { "atomic-bench.exe" } else { "atomic-bench" };
                let candidate = p.parent()?.join(name);
                candidate.exists().then_some(candidate)
            });
            return if let Some(exe) = bench_exe {
                let _ = std::process::Command::new(exe)
                    .args([
                        "density",
                        "--addr", &bind_addr,
                        "--tenants", &tenants.to_string(),
                        "--players-per-tenant", &ppt.to_string(),
                        "--view-distance", "4",
                        "--hold-secs", &hold.to_string(),
                        "--join-concurrency", "64",
                        "--prefix", &req.prefix,
                    ])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                HttpResponse::Json(
                    202,
                    serde_json::json!({
                        "ok": true,
                        "started": true,
                        "tenants": tenants,
                        "players_per_tenant": ppt,
                        "hold_secs": hold,
                        "prefix": req.prefix
                    })
                    .to_string(),
                )
            } else {
                err_json(404, "atomic-bench binary not found alongside atomic-server")
            };
        }
        ("GET", "/api/v1/tenants") => {
            let state = query.get("state").map(|s| s.as_str()).unwrap_or("all");
            let search = query.get("search").map(|s| s.as_str()).unwrap_or("");
            let offset = query.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
            let limit = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
            let page = hv.list_tenants(state, search, offset, limit);
            return HttpResponse::Json(200, serde_json::to_string(&page).unwrap_or_else(|_| "{}".into()));
        }
        ("POST", "/api/v1/tenants") => {
            let req: CreateTenantReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return err_json(400, &e.to_string()),
            };
            let seed = req.seed.as_deref().filter(|s| !s.trim().is_empty()).map(parse_seed_str);
            return match hv.create_tenant(&req.host, seed, req.gamemode, req.max_players, req.motd, req.wake_now) {
                Ok(summary) => HttpResponse::Json(201, serde_json::to_string(&summary).unwrap_or_else(|_| "{}".into())),
                Err(e) => err_json(500, &e.to_string()),
            };
        }
        _ => {}
    }

    // Parameterized `/api/v1/tenants/{host}[/...]`
    if let Some(rest) = path.strip_prefix("/api/v1/tenants/") {
        let mut segs = rest.splitn(2, '/');
        let raw_host = url_decode(segs.next().unwrap_or(""));
        let sub = segs.next();

        if raw_host.is_empty() {
            return err_json(400, "missing host");
        }

        match (method, sub) {
            // Core tenant CRUD & power
            ("GET", None) => {
                return match hv.get_tenant_detail(&raw_host) {
                    Some(detail) => HttpResponse::Json(200, serde_json::to_string(&detail).unwrap_or_else(|_| "{}".into())),
                    None => err_json(404, "tenant not found"),
                };
            }
            ("PATCH", None) => {
                let req: UpdateTenantReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                return match hv.update_tenant(&raw_host, req.motd, req.max_players, req.gamemode) {
                    Some(summary) => HttpResponse::Json(200, serde_json::to_string(&summary).unwrap_or_else(|_| "{}".into())),
                    None => err_json(404, "tenant not found"),
                };
            }
            ("DELETE", None) => {
                return match hv.delete_tenant(&raw_host) {
                    Ok(existed) => ok_json(serde_json::json!({ "ok": true, "deleted": existed, "host": raw_host })),
                    Err(e) => err_json(500, &e.to_string()),
                };
            }
            ("POST", Some("wake")) => {
                let t0 = Instant::now();
                let detail = hv.wake_tenant_pinned(&raw_host);
                let wake_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
                panel::append_audit(&hv.config.data_dir, &raw_host, "power.wake", &format!("{wake_ms} ms"));
                return ok_json(serde_json::json!({ "ok": true, "wake_ms": wake_ms, "tenant": detail }));
            }
            ("POST", Some("hibernate")) => {
                let req: HibernateReq = serde_json::from_slice(body).unwrap_or(HibernateReq { force: true });
                return match hv.hibernate_tenant(&raw_host, req.force) {
                    Ok(was_hot) => {
                        if was_hot {
                            panel::append_audit(&hv.config.data_dir, &raw_host, "power.hibernate", "Hibernated to 0 B RAM");
                        }
                        ok_json(serde_json::json!({ "ok": true, "hibernated": was_hot, "host": raw_host }))
                    }
                    Err(msg) => err_json(409, msg),
                };
            }
            ("POST", Some("restart")) => {
                let detail = hv.restart_tenant(&raw_host);
                return ok_json(serde_json::json!({ "ok": true, "tenant": detail }));
            }
            ("POST", Some("reset")) => {
                let req: ResetWorldReq = serde_json::from_slice(body).unwrap_or(ResetWorldReq { seed: None });
                let seed = req.seed.as_deref().filter(|s| !s.trim().is_empty()).map(parse_seed_str);
                return match hv.reset_world(&raw_host, seed) {
                    Ok(summary) => ok_json(serde_json::json!({ "ok": true, "tenant": summary })),
                    Err(e) => err_json(404, &e),
                };
            }
            ("POST", Some("command")) => {
                let req: CommandReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let output = hv.execute_console_command(&raw_host, &req.command);
                panel::append_audit(&hv.config.data_dir, &raw_host, "console.cmd", &req.command);
                return ok_json(serde_json::json!({
                    "ok": true,
                    "host": raw_host,
                    "command": req.command,
                    "output": output
                }));
            }
            ("GET", Some("logs")) => {
                let logs = hv.get_console_logs(&raw_host);
                return ok_json(serde_json::json!({ "host": raw_host, "logs": logs }));
            }

            // ======================== FILE MANAGER ========================
            ("GET", Some("files")) => {
                let rel = query.get("path").map(|s| s.as_str()).unwrap_or("");
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::list_directory(&root, rel) {
                    Ok(listing) => HttpResponse::Json(200, serde_json::to_string(&listing).unwrap_or_else(|_| "{}".into())),
                    Err(e) => err_json(400, &e),
                };
            }
            ("GET", Some("files/read")) => {
                let rel = query.get("path").map(|s| s.as_str()).unwrap_or("");
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::read_text_file(&root, rel) {
                    Ok(fc) => HttpResponse::Json(200, serde_json::to_string(&fc).unwrap_or_else(|_| "{}".into())),
                    Err(e) => err_json(400, &e),
                };
            }
            ("GET", Some("files/download")) => {
                let rel = query.get("path").map(|s| s.as_str()).unwrap_or("");
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::read_raw_file(&root, rel) {
                    Ok((filename, bytes)) => HttpResponse::Binary { filename, bytes },
                    Err(e) => err_json(404, &e),
                };
            }
            ("PUT", Some("files/write")) | ("POST", Some("files/write")) => {
                let req: WriteFileReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::write_text_file(&root, &req.path, &req.content) {
                    Ok(clean_path) => {
                        hv.on_tenant_file_edited(&raw_host, &clean_path, &req.content);
                        ok_json(serde_json::json!({ "ok": true, "path": clean_path }))
                    }
                    Err(e) => err_json(400, &e),
                };
            }
            ("POST", Some("files/upload")) => {
                let req: UploadFileReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::write_binary_file_b64(&root, &req.path, &req.content_base64) {
                    Ok((clean_path, bytes)) => {
                        panel::append_audit(&hv.config.data_dir, &raw_host, "file.upload", &format!("{clean_path} ({bytes} B)"));
                        ok_json(serde_json::json!({ "ok": true, "path": clean_path, "size": bytes }))
                    }
                    Err(e) => err_json(400, &e),
                };
            }
            ("POST", Some("files/mkdir")) => {
                let req: MkdirReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::create_directory(&root, &req.path) {
                    Ok(clean_path) => {
                        panel::append_audit(&hv.config.data_dir, &raw_host, "file.mkdir", &clean_path);
                        ok_json(serde_json::json!({ "ok": true, "path": clean_path }))
                    }
                    Err(e) => err_json(400, &e),
                };
            }
            ("POST", Some("files/rename")) => {
                let req: RenameCopyReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::rename_entry(&root, &req.from, &req.to) {
                    Ok((from, to)) => {
                        panel::append_audit(&hv.config.data_dir, &raw_host, "file.rename", &format!("{from} -> {to}"));
                        ok_json(serde_json::json!({ "ok": true, "from": from, "to": to }))
                    }
                    Err(e) => err_json(400, &e),
                };
            }
            ("POST", Some("files/copy")) => {
                let req: RenameCopyReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::copy_entry(&root, &req.from, &req.to) {
                    Ok((from, to)) => {
                        panel::append_audit(&hv.config.data_dir, &raw_host, "file.copy", &format!("{from} -> {to}"));
                        ok_json(serde_json::json!({ "ok": true, "from": from, "to": to }))
                    }
                    Err(e) => err_json(400, &e),
                };
            }
            ("DELETE", Some("files")) => {
                let rel = query.get("path").map(|s| s.as_str()).unwrap_or("");
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                return match files::delete_entry(&root, rel) {
                    Ok(clean) => {
                        panel::append_audit(&hv.config.data_dir, &raw_host, "file.delete", &clean);
                        ok_json(serde_json::json!({ "ok": true, "deleted": clean }))
                    }
                    Err(e) => err_json(400, &e),
                };
            }
            ("POST", Some("files/bulk-delete")) => {
                let req: BulkDeleteReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                let root = match hv.ensure_tenant_files_root(&raw_host) {
                    Ok(r) => r,
                    Err(e) => return err_json(404, &e),
                };
                let mut deleted = Vec::new();
                for p in &req.paths {
                    if let Ok(clean) = files::delete_entry(&root, p) {
                        deleted.push(clean);
                    }
                }
                panel::append_audit(
                    &hv.config.data_dir,
                    &raw_host,
                    "file.bulk_delete",
                    &format!("{} item(s)", deleted.len()),
                );
                return ok_json(serde_json::json!({ "ok": true, "deleted": deleted }));
            }

            // ======================== SETTINGS & ACCESS ========================
            ("GET", Some("settings")) => {
                let (meta_opt, settings) = hv.get_tenant_settings(&raw_host);
                let Some(meta) = meta_opt else {
                    return err_json(404, "tenant not found");
                };
                return ok_json(serde_json::json!({
                    "host": meta.host,
                    "motd": meta.motd,
                    "max_players": meta.max_players,
                    "gamemode": meta.gamemode,
                    "seed": meta.seed.to_string(),
                    "settings": settings
                }));
            }
            ("PUT", Some("settings")) | ("PATCH", Some("settings")) => {
                let req: UpdateSettingsReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                return match hv.update_tenant_settings(&raw_host, req.motd, req.max_players, req.gamemode, req.settings) {
                    Some((meta, settings)) => ok_json(serde_json::json!({
                        "ok": true,
                        "motd": meta.motd,
                        "max_players": meta.max_players,
                        "gamemode": meta.gamemode,
                        "settings": settings
                    })),
                    None => err_json(404, "tenant not found"),
                };
            }
            ("GET", Some("access")) => {
                let (whitelist_enabled, access) = hv.get_access_lists(&raw_host);
                return ok_json(serde_json::json!({
                    "whitelist_enabled": whitelist_enabled,
                    "access": access
                }));
            }
            ("PUT", Some("access")) => {
                let req: UpdateAccessReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                return match hv.update_access_lists(&raw_host, req.whitelist_enabled, req.access) {
                    Ok((wl, access)) => ok_json(serde_json::json!({
                        "ok": true,
                        "whitelist_enabled": wl,
                        "access": access
                    })),
                    Err(e) => err_json(400, &e),
                };
            }

            // ======================== BACKUPS ========================
            ("GET", Some("backups")) => {
                let backups = hv.list_backups(&raw_host);
                return ok_json(serde_json::json!({ "backups": backups }));
            }
            ("POST", Some("backups")) => {
                let req: CreateBackupReq = serde_json::from_slice(body).unwrap_or(CreateBackupReq { name: String::new() });
                return match hv.create_backup(&raw_host, req.name) {
                    Ok(b) => HttpResponse::Json(201, serde_json::to_string(&b).unwrap_or_else(|_| "{}".into())),
                    Err(e) => err_json(400, &e),
                };
            }

            // ======================== SCHEDULES ========================
            ("GET", Some("schedules")) => {
                let schedules = hv.list_schedules(&raw_host);
                return ok_json(serde_json::json!({ "schedules": schedules }));
            }
            ("POST", Some("schedules")) => {
                let task: ScheduleTask = match serde_json::from_slice(body) {
                    Ok(t) => t,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                return match hv.upsert_schedule(&raw_host, task) {
                    Ok(saved) => HttpResponse::Json(201, serde_json::to_string(&saved).unwrap_or_else(|_| "{}".into())),
                    Err(e) => err_json(400, &e),
                };
            }

            // ======================== ALIASES & AUDIT ========================
            ("GET", Some("aliases")) => {
                let aliases = hv.list_aliases_for(&raw_host);
                return ok_json(serde_json::json!({ "primary": raw_host, "aliases": aliases }));
            }
            ("POST", Some("aliases")) => {
                let req: AliasReq = match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return err_json(400, &e.to_string()),
                };
                return match hv.add_alias(&raw_host, &req.alias) {
                    Ok(alias) => HttpResponse::Json(201, serde_json::json!({ "ok": true, "alias": alias }).to_string()),
                    Err(e) => err_json(400, &e),
                };
            }
            ("GET", Some("audit")) => {
                let limit = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
                let events = hv.get_audit_log(&raw_host, limit);
                return ok_json(serde_json::json!({ "events": events }));
            }

            // Nested `/backups/{id}[/restore]`, `/schedules/{id}[/run]`, `/aliases/{alias}`
            (_, Some(nested)) => {
                if let Some(b_rest) = nested.strip_prefix("backups/") {
                    if let Some(id) = b_rest.strip_suffix("/restore") {
                        if method == "POST" {
                            return match hv.restore_backup(&raw_host, id) {
                                Ok(summary) => ok_json(serde_json::json!({ "ok": true, "tenant": summary })),
                                Err(e) => err_json(404, &e),
                            };
                        }
                    } else if method == "DELETE" {
                        return match hv.delete_backup(&raw_host, b_rest) {
                            Ok(del) => ok_json(serde_json::json!({ "ok": true, "deleted": del })),
                            Err(e) => err_json(400, &e),
                        };
                    }
                } else if let Some(s_rest) = nested.strip_prefix("schedules/") {
                    if let Some(id) = s_rest.strip_suffix("/run") {
                        if method == "POST" {
                            return match hv.run_schedule_now(&raw_host, id) {
                                Ok(task) => HttpResponse::Json(200, serde_json::to_string(&task).unwrap_or_else(|_| "{}".into())),
                                Err(e) => err_json(404, &e),
                            };
                        }
                    } else if method == "DELETE" {
                        return match hv.delete_schedule(&raw_host, s_rest) {
                            Ok(del) => ok_json(serde_json::json!({ "ok": true, "deleted": del })),
                            Err(e) => err_json(400, &e),
                        };
                    }
                } else if let Some(alias) = nested.strip_prefix("aliases/") {
                    if method == "DELETE" {
                        let dec = url_decode(alias);
                        return match hv.remove_alias(&raw_host, &dec) {
                            Ok(del) => ok_json(serde_json::json!({ "ok": true, "deleted": del })),
                            Err(e) => err_json(400, &e),
                        };
                    }
                }
            }
            _ => {}
        }
    }

    err_json(404, "not found")
}

fn parse_seed_str(s: &str) -> u64 {
    let trimmed = s.trim();
    if let Ok(v) = trimmed.parse::<u64>() {
        return v;
    }
    if let Ok(v) = trimmed.parse::<i64>() {
        return v as u64;
    }
    atomic_storage::AtomicStore::tenant_hash(trimmed)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if q.is_empty() {
        return map;
    }
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(url_decode(k), url_decode(v));
        }
    }
    map
}

fn url_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn write_json(sock: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        _ => "Internal Server Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, PUT, PATCH, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    sock.write_all(resp.as_bytes()).await
}

async fn write_binary(sock: &mut TcpStream, filename: &str, bytes: &[u8]) -> std::io::Result<()> {
    let safe_name: String = filename
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{}\"\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        if safe_name.is_empty() { "file.bin" } else { &safe_name },
        bytes.len()
    );
    sock.write_all(hdr.as_bytes()).await?;
    sock.write_all(bytes).await
}
