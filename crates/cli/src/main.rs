use anyhow::Context;
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

mod connect;
mod proxy;
mod server;
mod ui;

use anymux_core::state::AppState;
use anymux_core::store::Store;

#[derive(Parser)]
#[command(
    name = "anymux",
    version,
    about = "Local universal protocol translator for AI model gateways"
)]
struct Cli {
    /// Override the data directory (default: %APPDATA%/anymux or ~/.config/anymux)
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    /// Token printed with a different port test; not persisted
    #[arg(long, global = true, env = "ANYMUX_PORT")]
    port: Option<u16>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the gateway + web console (foreground). Use --detach to run in background.
    Start {
        #[arg(long)]
        detach: bool,
        #[arg(long)]
        no_open: bool,
    },
    /// Stop a detached gateway started with `start --detach`
    Stop,
    /// Show whether the gateway is running and the endpoint info
    Status,
    /// Probe providers to discover models and their native protocols
    Probe {
        /// Provider id(s), comma separated. Omit to probe all enabled providers.
        #[arg(long)]
        provider: Option<String>,
        /// Ignore cached results and re-probe everything
        #[arg(long)]
        force: bool,
        /// Also probe reasoning-effort levels with real requests
        #[arg(long)]
        effort: bool,
        /// Also probe vision/json_object/json_schema
        #[arg(long)]
        caps: bool,
    },
    /// List models and their routes
    Models,
    /// Generate client configuration (claude | codex | cursor | generic)
    Connect {
        #[arg(default_value = "claude")]
        tool: String,
        /// Print only; do not write any client files
        #[arg(long)]
        print: bool,
    },
    /// Run environment checks
    Doctor,
    /// Register login autostart (Windows Task Scheduler)
    Autostart {
        #[arg(default_value = "status")]
        action: String,
    },
}

fn resolve_home(cli: &Cli) -> PathBuf {
    cli.home
        .clone()
        .unwrap_or_else(anymux_core::config::home_dir)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    // Windows paths passed from git-bash in MSYS form (/e/...) are converted by the OS layer
    // for some APIs but not all; normalize to a native absolute path up front.
    let home = resolve_home(&cli);
    let home = if home.is_relative() {
        std::env::current_dir()?.join(home)
    } else {
        home
    };
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    // Strip the Windows extended-length prefix (\\?\), which SQLite rejects.
    let home = {
        let s = home.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            std::path::PathBuf::from(rest)
        } else {
            home
        }
    };
    std::fs::create_dir_all(&home).with_context(|| format!("create {}", home.display()))?;
    let store = Store::open(&anymux_core::config::db_path(&home))?;
    let app = Arc::new(AppState::new(home.clone(), store)?);

    // Bare `anymux` behaves like `dsh web`: serve in the background when not already
    // running, open the console in the default browser, and return the shell prompt.
    match cli.command.unwrap_or(Commands::Start {
        detach: true,
        no_open: false,
    }) {
        Commands::Start { detach, no_open } => {
            if detach {
                server::spawn_detached(&app, cli.port, no_open)?;
                return Ok(());
            }
            server::run(app, cli.port, no_open).await
        }
        Commands::Stop => server::stop(&home),
        Commands::Status => server::status(&app),
        Commands::Probe {
            provider,
            force,
            effort,
            caps,
        } => {
            let ids: Vec<String> = match provider {
                Some(list) => list
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
                None => app
                    .config()
                    .providers
                    .iter()
                    .filter(|p| p.enabled)
                    .map(|p| p.id.clone())
                    .collect(),
            };
            let summary = server::run_probe_blocking(&app, &ids, force, effort, caps).await?;
            println!("{summary}");
            Ok(())
        }
        Commands::Models => {
            let cfg = app.config();
            let routes = app.routes();
            if routes.is_empty() {
                println!("No probed models yet. Run: anymux probe");
            }
            for r in routes {
                let profile = app.profile_for(&r.model_id, &r.upstream_model);
                let levels = profile
                    .supported_levels()
                    .map(|l| l.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(","))
                    .unwrap_or_else(|| "?".into());
                let def = profile
                    .default_level
                    .map(|f| f.value.as_str().to_string())
                    .unwrap_or_else(|| "?".into());
                println!(
                    "{:<44} {:<22} {:<28} effort=[{}] default={}",
                    r.model_id,
                    r.provider_id,
                    r.native_protocol.label(),
                    levels,
                    def
                );
            }
            let _ = cfg;
            Ok(())
        }
        Commands::Connect { tool, print } => {
            let port = cli.port.unwrap_or(app.config().server.port);
            let output = connect::connect(&app, &tool, port, print)?;
            println!("{output}");
            Ok(())
        }
        Commands::Doctor => {
            let report = server::doctor(&app);
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Commands::Autostart { action } => server::autostart(&home, &action),
    }
}
