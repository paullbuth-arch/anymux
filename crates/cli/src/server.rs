use anyhow::{Context, Result};
use anymux_core::probe::ProbeClient;
use anymux_core::state::AppState;
use anymux_core::store::ModelRec;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::{proxy, ui};

#[derive(serde::Serialize, Clone, Debug)]
pub struct ApplyOutcome {
    pub applied: bool,
    pub path: String,
    pub backup: Option<String>,
    pub note: String,
}

pub struct ProbeJob {
    pub running: bool,
    pub label: String,
    pub done: usize,
    pub total: usize,
    pub ok: usize,
    pub failed: usize,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error: Option<String>,
}

fn job_cell() -> &'static Mutex<ProbeJob> {
    static JOB: OnceLock<Mutex<ProbeJob>> = OnceLock::new();
    JOB.get_or_init(|| {
        Mutex::new(ProbeJob {
            running: false,
            label: String::new(),
            done: 0,
            total: 0,
            ok: 0,
            failed: 0,
            started_at: String::new(),
            finished_at: None,
            error: None,
        })
    })
}

pub fn job_snapshot() -> Value {
    let j = job_cell().lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "running": j.running, "label": j.label, "done": j.done, "total": j.total,
        "ok": j.ok, "failed": j.failed, "started_at": j.started_at,
        "finished_at": j.finished_at, "error": j.error
    })
}

pub fn set_job(label: &str) {
    let mut j = job_cell().lock().unwrap_or_else(|e| e.into_inner());
    *j = ProbeJob {
        running: true,
        label: label.to_string(),
        done: 0,
        total: 0,
        ok: 0,
        failed: 0,
        started_at: anymux_core::capabilities::now_iso(),
        finished_at: None,
        error: None,
    };
}

pub fn update_job(done: usize, total: usize, ok: usize, failed: usize) {
    let mut j = job_cell().lock().unwrap_or_else(|e| e.into_inner());
    j.done = done;
    j.total = total;
    j.ok = ok;
    j.failed = failed;
}

pub fn finish_job(ok: usize, failed: usize, error: Option<String>) {
    let mut j = job_cell().lock().unwrap_or_else(|e| e.into_inner());
    j.running = false;
    j.ok = ok;
    j.failed = failed;
    j.error = error;
    j.finished_at = Some(anymux_core::capabilities::now_iso());
}

pub fn router(app: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/models", get(list_models))
        .route("/v1/messages", post(proxy::handle_messages))
        .route("/v1/messages/count_tokens", post(proxy::handle_messages))
        .route("/v1/chat/completions", post(proxy::handle_chat))
        .route("/v1/responses", post(proxy::handle_responses))
        .route("/ui", get(ui::serve_index))
        .route("/ui/", get(ui::serve_index))
        .route("/ui/assets/{*path}", get(ui::serve_asset))
        .route("/ui/api/bootstrap", get(ui::api_bootstrap))
        .route("/ui/api/status", get(ui::api_status))
        .route("/ui/api/models", get(ui::api_models))
        .route("/ui/api/model/profile", get(ui::api_model_profile))
        .route("/ui/api/model/override", post(ui::api_model_override))
        .route(
            "/ui/api/model/probe-options",
            post(ui::api_model_probe_options),
        )
        .route(
            "/ui/api/providers",
            get(ui::api_providers).post(ui::api_provider_upsert),
        )
        .route("/ui/api/provider/discover", post(ui::api_provider_discover))
        .route(
            "/ui/api/providers/{id}",
            axum::routing::delete(ui::api_provider_delete),
        )
        .route("/ui/api/probe", post(ui::api_probe))
        .route("/ui/api/logs", get(ui::api_logs))
        .route("/ui/api/stats", get(ui::api_stats))
        .route("/ui/api/doctor", get(ui::api_doctor))
        .route("/ui/api/connect", get(ui::api_connect_info))
        .route("/ui/api/connect/apply", post(ui::api_connect_apply))
        .route("/ui/api/playground", post(ui::api_playground))
        .route("/ui/api/learnings", get(ui::api_learnings))
        .route("/ui/api/settings", post(ui::api_settings))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(app)
}

async fn health() -> axum::Json<Value> {
    axum::Json(json!({"ok": true, "service": "anymux", "ts": anymux_core::capabilities::now_iso()}))
}

async fn list_models(
    axum::extract::State(app): axum::extract::State<Arc<AppState>>,
) -> axum::Json<Value> {
    let routes = app.routes();
    let manual = app.manual_snapshot();
    let mut data = Vec::new();
    for r in &routes {
        let profile = app.profile_for(&r.model_id, &r.upstream_model);
        let ctx = manual
            .get(&r.model_id)
            .and_then(|m| m.context_window)
            .or_else(|| profile.context_window.as_ref().map(|f| f.value))
            .or(r.ctx);
        let mut item = json!({
            "id": r.model_id,
            "object": "model",
            "created": 0,
            "owned_by": r.provider_id,
            "display_name": r.upstream_model,
        });
        if let Some(cw) = ctx {
            item["context_window"] = json!(cw);
            item["context_length"] = json!(cw);
        }
        if let Some(mo) = profile.max_output.as_ref().map(|f| f.value) {
            item["max_output_tokens"] = json!(mo);
        }
        if let Some(v) = profile.vision.as_ref().map(|f| f.value) {
            item["supports_vision"] = json!(v);
        }
        if let Some(lv) = profile.supported_levels() {
            item["supported_reasoning_levels"] =
                json!(lv.iter().map(|l| l.as_str()).collect::<Vec<_>>());
        }
        data.push(item);
    }
    axum::Json(json!({"object": "list", "data": data}))
}

pub async fn run_blocking(app: Arc<AppState>, port: Option<u16>, no_open: bool) -> Result<()> {
    let cfg = app.config();
    let host = cfg.server.host.clone();
    let port = port.unwrap_or(cfg.server.port);
    if is_running(&app.home) && health_ok(&host, port) {
        println!("anymux is already running on {host}:{port}");
        announce_console(port, no_open);
        return Ok(());
    }
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .with_context(|| format!("invalid listen address {host}:{port}"))?;
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| {
        format!("bind {addr} failed (is another anymux or service already on this port?)")
    })?;
    let actual = listener.local_addr()?;
    println!("anymux listening on http://{actual}");
    println!("console:  {}", console_url(actual.port()));
    println!("data dir: {}", app.home.display());
    let pid = std::process::id();
    let _ = std::fs::write(app.home.join("anymux.pid"), pid.to_string());
    announce_console(actual.port(), no_open);
    let router = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("server error")?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

pub fn console_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/ui")
}

/// Mirrors DSH's launch behavior: an invocation under SSH cannot reach the local listener,
/// so it prints the URL and leaves browser handoff to the operator.
fn launched_through_ssh() -> bool {
    ["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|k| std::env::var(k).map(|v| !v.is_empty()).unwrap_or(false))
}

fn should_open_browser(no_open: bool) -> bool {
    !no_open && !launched_through_ssh()
}

/// Print the console URL and hand it to the default browser when appropriate.
fn announce_console(port: u16, no_open: bool) {
    let url = console_url(port);
    if launched_through_ssh() && !no_open {
        println!(
            "anymux: SSH session detected; not opening a browser. Open {url} through a tunnel."
        );
        return;
    }
    if !should_open_browser(no_open) {
        return;
    }
    println!("anymux: opening the default browser; pass --no-open to disable");
    if let Err(e) = open_browser(&url) {
        eprintln!("anymux: could not open the default browser ({e}); open {url} manually");
    }
}

pub fn open_browser(url: &str) -> Result<()> {
    let mut cmd = {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "start", "", url]);
            c.creation_flags(CREATE_NO_WINDOW);
            c
        }
        #[cfg(target_os = "macos")]
        {
            let mut c = std::process::Command::new("open");
            c.arg(url);
            c
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut c = std::process::Command::new("xdg-open");
            c.arg(url);
            c
        }
    };
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("spawn browser launcher")?;
    // Keep the launcher alive until it has handed the URL to the OS; a short-lived detached
    // CLI exiting immediately would otherwise let the launcher die with its job object.
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => anyhow::bail!("browser launcher exited with {status}"),
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(e).context("wait browser launcher"),
        }
    }
    Ok(())
}

fn probe_host(host: &str) -> &str {
    match host {
        "" | "0.0.0.0" | "::" => "127.0.0.1",
        other => other,
    }
}

fn health_ok(host: &str, port: u16) -> bool {
    let host = probe_host(host);
    let addr = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let Ok(addr) = addr.parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(250))
    else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    if stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = String::new();
    let _ = stream.read_to_string(&mut buf);
    buf.contains("\"ok\":true") && buf.contains("\"service\":\"anymux\"")
}

fn wait_for_health(host: &str, port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if health_ok(host, port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    false
}

pub fn spawn_detached(app: &AppState, port: Option<u16>, no_open: bool) -> Result<()> {
    let home = app.home.as_path();
    let cfg = app.config();
    let host = cfg.server.host.clone();
    let listen_port = port.unwrap_or(cfg.server.port);
    if is_running(home) {
        let running_port = [listen_port, cfg.server.port]
            .into_iter()
            .find(|p| health_ok(&host, *p));
        match running_port {
            Some(p) => {
                println!("anymux is already running on {host}:{p}");
                announce_console(p, no_open);
            }
            None => println!("anymux is already running"),
        }
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let log = home.join("anymux.log");
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)?;
    let err = out.try_clone()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--home").arg(home).arg("start").arg("--no-open");
    if let Some(p) = port {
        cmd.arg("--port").arg(p.to_string());
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
    }
    // Windows inherits every inheritable handle into the child, including a caller's stdout
    // pipe that the detached server never writes to. Clear inherit on our std handles for the
    // spawn so `anymux | head` style pipelines can reach EOF, then restore them.
    #[cfg(target_os = "windows")]
    let spawned = without_inherited_stdio(|| cmd.spawn());
    #[cfg(not(target_os = "windows"))]
    let spawned = cmd.spawn();
    let child = spawned.context("spawn detached anymux")?;
    if wait_for_health(&host, listen_port, Duration::from_secs(12)) {
        println!(
            "started anymux in background (pid {}), log: {}",
            child.id(),
            log.display()
        );
        println!("console:  {}", console_url(listen_port));
        announce_console(listen_port, no_open);
    } else {
        eprintln!(
            "anymux did not become ready within 12s (pid {}); see log: {}",
            child.id(),
            log.display()
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn without_inherited_stdio<T>(f: impl FnOnce() -> T) -> T {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(std_handle: u32) -> *mut std::ffi::c_void;
        fn SetHandleInformation(h: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 0x1;
    // STD_INPUT_HANDLE (-10), STD_OUTPUT_HANDLE (-11), STD_ERROR_HANDLE (-12)
    let ids: [u32; 3] = [0xFFFF_FFF6, 0xFFFF_FFF5, 0xFFFF_FFF4];
    let mut cleared: Vec<*mut std::ffi::c_void> = Vec::new();
    for id in ids {
        let h = unsafe { GetStdHandle(id) };
        if !h.is_null()
            && h as isize != -1
            && unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) } != 0
        {
            cleared.push(h);
        }
    }
    let out = f();
    for h in cleared {
        unsafe {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        }
    }
    out
}

#[cfg(unix)]
fn libc_setsid() {
    extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        setsid();
    }
}

fn read_pid(home: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(home.join("anymux.pid"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(unix)]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
            || std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
    }
}

pub fn is_running(home: &std::path::Path) -> bool {
    read_pid(home).map(pid_alive).unwrap_or(false)
}

pub fn stop(home: &std::path::Path) -> Result<()> {
    let Some(pid) = read_pid(home) else {
        println!("anymux is not running (no pid file)");
        return Ok(());
    };
    if !pid_alive(pid) {
        let _ = std::fs::remove_file(home.join("anymux.pid"));
        println!("anymux was not running (stale pid {pid})");
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .status();
    }
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
    }
    let _ = std::fs::remove_file(home.join("anymux.pid"));
    println!("stopped anymux (pid {pid})");
    Ok(())
}

pub async fn run(app: Arc<AppState>, port: Option<u16>, no_open: bool) -> Result<()> {
    run_blocking(app, port, no_open).await
}

pub fn status(app: &AppState) -> Result<()> {
    let cfg = app.config();
    let running = is_running(&app.home);
    let routes = app.routes();
    println!("anymux {}", env!("CARGO_PKG_VERSION"));
    println!("running:  {}", if running { "yes" } else { "no" });
    println!(
        "endpoint: http://{}:{}",
        if cfg.server.host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            &cfg.server.host
        },
        cfg.server.port
    );
    println!("console:  http://127.0.0.1:{}/ui", cfg.server.port);
    println!("data dir: {}", app.home.display());
    println!(
        "providers: {}",
        cfg.providers.iter().filter(|p| p.enabled).count()
    );
    println!("models:   {} routed", routes.len());
    let _ = running;
    Ok(())
}

pub fn doctor(app: &AppState) -> Value {
    let cfg = app.config();
    let routes = app.routes();
    let probes = app.probes_snapshot();
    let mut checks = Vec::new();
    let push =
        |checks: &mut Vec<Value>, name: &str, ok: bool, detail: String, hint: Option<&str>| {
            checks.push(json!({"name": name, "ok": ok, "detail": detail, "hint": hint}));
        };
    push(
        &mut checks,
        "config",
        std::fs::metadata(anymux_core::config::config_path(&app.home)).is_ok(),
        format!("{}", anymux_core::config::config_path(&app.home).display()),
        None,
    );
    push(
        &mut checks,
        "token",
        !cfg.server.token.is_empty(),
        if cfg.server.token.is_empty() {
            "missing".into()
        } else {
            format!(
                "{}… ({} chars)",
                cfg.server.token.chars().take(8).collect::<String>(),
                cfg.server.token.len()
            )
        },
        None,
    );
    push(
        &mut checks,
        "providers",
        !cfg.providers.is_empty(),
        format!(
            "{} configured, {} enabled",
            cfg.providers.len(),
            cfg.providers.iter().filter(|p| p.enabled).count()
        ),
        Some("Add a provider in the console or config.toml"),
    );
    for p in &cfg.providers {
        let has_key = p.resolved_key().is_some();
        push(
            &mut checks,
            &format!("provider:{} key", p.id),
            has_key,
            if has_key {
                "key resolved".into()
            } else {
                "no API key".into()
            },
            Some("Set api_key (or env:VAR) for this provider"),
        );
    }
    push(
        &mut checks,
        "probe",
        !probes.is_empty(),
        format!(
            "{} probe records, {} routed models",
            probes.len(),
            routes.len()
        ),
        Some("Run a probe to discover models"),
    );
    push(
        &mut checks,
        "database",
        app.store.count_requests() >= 0,
        format!("{} requests logged", app.store.count_requests()),
        None,
    );
    let port = cfg.server.port;
    let listening = std::net::TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}")
            .parse()
            .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], port))),
        Duration::from_millis(300),
    )
    .is_ok();
    push(
        &mut checks,
        "listener",
        listening,
        format!(
            "127.0.0.1:{port} {}",
            if listening {
                "reachable"
            } else {
                "not listening (starting from this command is expected)"
            }
        ),
        None,
    );
    json!({"checks": checks, "generated_at": anymux_core::capabilities::now_iso()})
}

pub fn autostart(home: &std::path::Path, action: &str) -> Result<()> {
    match action {
        "enable" => {
            let exe = std::env::current_exe()?;
            #[cfg(target_os = "windows")]
            {
                let out = std::process::Command::new("schtasks")
                    .args([
                        "/Create",
                        "/F",
                        "/SC",
                        "ONLOGON",
                        "/TN",
                        "anymux",
                        "/TR",
                        &format!(
                            "\"{}\" --home \"{}\" start --no-open",
                            exe.display(),
                            home.display()
                        ),
                    ])
                    .output()?;
                if !out.status.success() {
                    anyhow::bail!("schtasks failed: {}", String::from_utf8_lossy(&out.stderr));
                }
                println!("registered logon task 'anymux'");
            }
            #[cfg(target_os = "macos")]
            {
                let plist = dirs::home_dir()
                    .unwrap()
                    .join("Library/LaunchAgents/com.anymux.app.plist");
                let body = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>com.anymux.app</string>
<key>ProgramArguments</key><array><string>{}</string><string>--home</string><string>{}</string><string>start</string><string>--no-open</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>"#,
                    exe.display(),
                    home.display()
                );
                std::fs::write(&plist, body)?;
                println!("wrote {}", plist.display());
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                let dir = dirs::config_dir().unwrap().join("systemd/user");
                std::fs::create_dir_all(&dir)?;
                let unit = format!("[Unit]\nDescription=anymux gateway\n[Service]\nExecStart={} --home {} start --no-open\n[Install]\nWantedBy=default.target\n", exe.display(), home.display());
                std::fs::write(dir.join("anymux.service"), unit)?;
                println!(
                    "wrote {}/anymux.service — run: systemctl --user enable --now anymux",
                    dir.display()
                );
            }
            Ok(())
        }
        "disable" => {
            #[cfg(target_os = "windows")]
            {
                let _ = std::process::Command::new("schtasks")
                    .args(["/Delete", "/F", "/TN", "anymux"])
                    .status();
                println!("removed logon task 'anymux'");
            }
            #[cfg(target_os = "macos")]
            {
                let _ = std::fs::remove_file(
                    dirs::home_dir()
                        .unwrap()
                        .join("Library/LaunchAgents/com.anymux.app.plist"),
                );
                println!("removed launch agent");
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                let dir = dirs::config_dir().unwrap().join("systemd/user");
                let _ = std::fs::remove_file(dir.join("anymux.service"));
                println!("removed systemd unit");
            }
            Ok(())
        }
        "status" => {
            #[cfg(target_os = "windows")]
            {
                let out = std::process::Command::new("schtasks")
                    .args(["/Query", "/TN", "anymux"])
                    .output()?;
                println!(
                    "{}",
                    if out.status.success() {
                        "enabled"
                    } else {
                        "not enabled"
                    }
                );
            }
            #[cfg(not(target_os = "windows"))]
            {
                println!("check your platform's autostart entry for anymux");
            }
            Ok(())
        }
        other => {
            anyhow::bail!("unknown autostart action: {other} (use enable|disable|status)")
        }
    }
}

/// Run probe synchronously (used by CLI `probe`). Also used by UI API in background with same logic.
pub async fn run_probe_blocking(
    app: &Arc<AppState>,
    ids: &[String],
    force: bool,
    probe_effort: bool,
    probe_caps: bool,
) -> Result<String> {
    let cfg = app.config();
    let client = ProbeClient::new(Duration::from_secs(30));
    let mut all_recs = app.probes_snapshot();
    let mut lines = Vec::new();
    for pid in ids {
        let Some(provider) = cfg.providers.iter().find(|p| p.id == *pid) else {
            lines.push(format!("[skip] provider not found: {pid}"));
            continue;
        };
        if provider.resolved_key().is_none() {
            lines.push(format!("[skip] {pid}: missing API key"));
            continue;
        }
        eprintln!("[probe] {pid}: fetching /v1/models ...");
        let live = match tokio::time::timeout(
            Duration::from_secs(20),
            client.fetch_models(provider),
        )
        .await
        {
            Ok(v) => v,
            Err(_) => {
                lines.push(format!("[warn] {pid}: /v1/models timed out after 20s"));
                None
            }
        };
        eprintln!(
            "[probe] {pid}: live list = {}",
            live.as_ref().map(|v| v.len()).unwrap_or(0)
        );
        let mut models: Vec<(String, Option<u32>, Vec<String>)> = Vec::new();
        if let Some(list) = live {
            models = list;
            if !provider.models_whitelist {
                for m in &provider.models {
                    if !models.iter().any(|(n, _, _)| n == m) {
                        models.push((m.clone(), None, vec![]));
                    }
                }
            }
        } else if !provider.models.is_empty() {
            for m in &provider.models {
                models.push((m.clone(), None, vec![]));
            }
        }
        if provider.models_whitelist && !provider.models.is_empty() {
            models.retain(|(n, _, _)| provider.models.iter().any(|m| m == n));
            if models.is_empty() {
                lines.push(format!(
                    "[skip] {pid}: model whitelist hides every discovered model"
                ));
                continue;
            }
        }
        if models.is_empty() {
            lines.push(format!(
                "[skip] {pid}: no models (provide a model list or a reachable /v1/models)"
            ));
            continue;
        }
        // Respect previously probed results when not forcing.
        let existing: Vec<ModelRec> = all_recs
            .iter()
            .filter(|r| r.provider_id == *pid)
            .cloned()
            .collect();
        eprintln!(
            "[probe] {pid}: {} models, {} cached records",
            models.len(),
            existing.len()
        );
        let total_models = models.len();
        let semaphore = Arc::new(tokio::sync::Semaphore::new(8));
        let done_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ok_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for (model, ctx, _hints) in models.iter().cloned() {
            let prev = existing.iter().find(|r| r.model == model).cloned();
            let fresh = prev
                .as_ref()
                .map(|p| {
                    !force
                        && p.ok
                        && chrono::DateTime::parse_from_rfc3339(&p.checked_at)
                            .map(|t| {
                                (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_hours()
                                    < 24
                            })
                            .unwrap_or(false)
                })
                .unwrap_or(false);
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            let provider = provider.clone();
            let client = ProbeClient::new(Duration::from_secs(30));
            let app = Arc::clone(app);
            let done_count = done_count.clone();
            let ok_count = ok_count.clone();
            let pid_owned = pid.clone();
            tasks.push(tokio::spawn(async move {
                let _permit = permit;
                let mut rec = if fresh {
                    prev.unwrap()
                } else {
                    client.probe_model_full(&provider, &model).await
                };
                if rec.ctx.is_none() {
                    rec.ctx = ctx;
                }
                let id = rec
                    .protocol
                    .as_deref()
                    .and_then(anyymux_proto)
                    .map(|proto| format!("{}{}/{}", provider.prefix(), proto.suffix(), model));
                if probe_effort && rec.ok {
                    if let Some(proto) = rec.protocol.as_deref().and_then(anyymux_proto) {
                        let baseline = anymux_core::capabilities::family_baseline(&model);
                        let (levels, default) = anymux_core::probe::probe_effort_levels(
                            &client,
                            &provider,
                            &proto,
                            &model,
                            &baseline.levels,
                        )
                        .await;
                        if !levels.is_empty() {
                            if let Some(id) = &id {
                                let mut profile = app.profile_for(id, &model);
                                profile.levels = Some(anymux_core::capabilities::Field::new(
                                    levels,
                                    anymux_core::capabilities::Source::Probe,
                                    0.85,
                                ));
                                if let Some(d) = default {
                                    profile.default_level =
                                        Some(anymux_core::capabilities::Field::new(
                                            d,
                                            anymux_core::capabilities::Source::Probe,
                                            0.8,
                                        ));
                                }
                                let _ = app.set_capability(id, &profile);
                            }
                        }
                    }
                }
                if probe_caps && rec.ok {
                    if let Some(proto) = rec.protocol.as_deref().and_then(anyymux_proto) {
                        let caps = anymux_core::probe::probe_capabilities(
                            &client, &provider, &proto, &model,
                        )
                        .await;
                        if let Some(id) = &id {
                            let mut profile = app.profile_for(id, &model);
                            if let Some(ok) = caps.pointer("/vision/ok").and_then(Value::as_bool) {
                                profile.vision = Some(anymux_core::capabilities::Field::new(
                                    ok,
                                    anymux_core::capabilities::Source::Probe,
                                    0.8,
                                ));
                            }
                            if let Some(ok) =
                                caps.pointer("/json_object/ok").and_then(Value::as_bool)
                            {
                                profile.json_object = Some(anymux_core::capabilities::Field::new(
                                    ok,
                                    anymux_core::capabilities::Source::Probe,
                                    0.8,
                                ));
                            }
                            if let Some(ok) =
                                caps.pointer("/json_schema/ok").and_then(Value::as_bool)
                            {
                                profile.json_schema = Some(anymux_core::capabilities::Field::new(
                                    ok,
                                    anymux_core::capabilities::Source::Probe,
                                    0.8,
                                ));
                            }
                            let _ = app.set_capability(id, &profile);
                        }
                    }
                }
                let d = done_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if rec.ok {
                    ok_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                update_job(
                    d,
                    total_models,
                    ok_count.load(std::sync::atomic::Ordering::SeqCst),
                    d.saturating_sub(ok_count.load(std::sync::atomic::Ordering::SeqCst)),
                );
                let line = if rec.ok {
                    format!(
                        "[ok]   {}/{model} -> {} ({}ms)",
                        pid_owned,
                        rec.protocol.clone().unwrap_or_default(),
                        rec.latency_ms
                    )
                } else {
                    format!(
                        "[fail] {}/{} -> {}",
                        pid_owned,
                        model,
                        rec.error.clone().unwrap_or_default()
                    )
                };
                (rec, line)
            }));
        }
        let mut recs: Vec<ModelRec> = Vec::new();
        for t in tasks {
            if let Ok((rec, line)) = t.await {
                lines.push(line);
                recs.push(rec);
            }
        }

        // Keep old records for models that disappeared? Replace with current list, preserving old cached results not re-probed was already merged.
        let _ = app.store.replace_probe_results(pid, &recs);
        all_recs.retain(|r| r.provider_id != *pid);
        all_recs.extend(recs);
    }
    app.replace_probes(all_recs);
    // Refresh stored upstream hinted ctx for routes without probe ctx
    let ok = app.probes_snapshot().iter().filter(|r| r.ok).count();
    let total = app.probes_snapshot().len();
    Ok(format!(
        "{}\nprobe finished: {ok} ok / {total} total",
        lines.join("\n")
    ))
}

fn anyymux_proto(s: &str) -> Option<anymux_core::config::Protocol> {
    anymux_core::config::Protocol::parse(s)
}

pub fn spawn_probe(app: Arc<AppState>, ids: Vec<String>, force: bool, effort: bool, caps: bool) {
    let label = if force { "full re-probe" } else { "probe" };
    set_job(label);
    tokio::spawn(async move {
        match run_probe_blocking(&app, &ids, force, effort, caps).await {
            Ok(summary) => {
                let ok = app.probes_snapshot().iter().filter(|r| r.ok).count();
                let total = app.probes_snapshot().len();
                finish_job(ok, total.saturating_sub(ok), None);
                let _ = summary;
            }
            Err(e) => finish_job(0, 0, Some(e.to_string())),
        }
    });
}

/// Small helper for UI: all route model rows including capabilities summary.
pub fn model_rows(app: &AppState) -> Vec<Value> {
    let routes = app.routes();
    let manual = app.manual_snapshot();
    let stored = app.capabilities_snapshot();
    let cfg = app.config();
    let mut rows = Vec::new();
    for r in &routes {
        let id = &r.model_id;
        let profile = app.profile_for(id, &r.upstream_model);
        let ov = manual.get(id);
        let provider = cfg.providers.iter().find(|p| p.id == r.provider_id);
        let provider_name = provider
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| r.provider_id.clone());
        let probed_tried = app
            .probes_snapshot()
            .into_iter()
            .find(|p| p.provider_id == r.provider_id && p.model == r.upstream_model)
            .map(|p| p.tried)
            .unwrap_or_default();
        let protocol_matrix = |p: &str| -> &'static str {
            if r.native_protocol.as_str() == p
                || probed_tried.iter().any(|t| t.ok && t.protocol == p)
            {
                "native"
            } else {
                "translate"
            }
        };
        rows.push(json!({
            "model_id": id,
            "provider_id": r.provider_id,
            "provider_name": provider_name,
            "upstream_model": r.upstream_model,
            "prefix": r.prefix,
            "native_protocol": r.native_protocol.as_str(),
            "protocols": {
                "anthropic_messages": protocol_matrix("anthropic_messages"),
                "openai_chat_completions": protocol_matrix("openai_chat_completions"),
                "openai_responses": protocol_matrix("openai_responses"),
            },
            "tried": probed_tried,
            "latency_ms": r.latency_ms,
            "checked_at": r.checked_at,
            "ctx": profile.context_window.as_ref().map(|f| f.value).or(r.ctx),
            "profile": profile,
            "has_override": ov.is_some(),
            "has_stored": stored.contains_key(id),
        }));
    }
    rows
}
