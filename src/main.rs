mod protocol;
mod router;

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use tokio::net::TcpListener;
use tracing::{error, info};

use router::Router;

#[derive(Parser)]
#[command(name = "splice-bridge", about = "WebSocket router for Splice CAD MCP agents")]
struct Args {
    /// Port to listen on.
    #[arg(short, long, default_value_t = 9876, env = "SPLICE_BRIDGE_PORT")]
    port: u16,

    /// Optional shared secret for authentication.
    #[arg(long, env = "SPLICE_BRIDGE_SECRET")]
    secret: Option<String>,

    /// Path to write bridge info JSON (port, PID, timestamp).
    #[arg(long, default_value_os_t = default_info_path())]
    info_file: PathBuf,
}

fn default_info_path() -> PathBuf {
    home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".splice-bridge.json")
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var("USERPROFILE").ok().map(PathBuf::from)
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var("HOME").ok().map(PathBuf::from)
    }
}

#[derive(serde::Serialize)]
struct BridgeInfo {
    port: u16,
    pid: u32,
    started_at: u64,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "splice_bridge=info".into()),
        )
        .init();

    let args = Args::parse();
    let router = Arc::new(Router::new(args.secret));

    let listener = match TcpListener::bind(("127.0.0.1", args.port)).await {
        Ok(l) => l,
        Err(e) => {
            error!("Failed to bind to port {}: {e}", args.port);
            error!("Is another splice-bridge already running?");
            std::process::exit(1);
        }
    };

    // Write bridge info file.
    let info = BridgeInfo {
        port: args.port,
        pid: std::process::id(),
        started_at: std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    if let Err(e) = write_info_file(&args.info_file, &info) {
        error!("Failed to write info file: {e}");
    }

    // Clean up info file on shutdown (SIGINT or SIGTERM).
    let info_file = args.info_file.clone();
    tokio::spawn(async move {
        let ctrl_c = tokio::signal::ctrl_c();
        #[cfg(unix)]
        {
            let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("failed to register SIGTERM handler");
            tokio::select! {
                _ = ctrl_c => {},
                _ = sigterm.recv() => {},
            }
        }
        #[cfg(not(unix))]
        {
            ctrl_c.await.ok();
        }
        info!("Shutting down...");
        let _ = std::fs::remove_file(&info_file);
        std::process::exit(0);
    });

    info!("splice-bridge listening on 127.0.0.1:{}", args.port);

    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(conn) => conn,
            Err(e) => {
                error!("Failed to accept connection: {e}");
                continue;
            }
        };

        let router = Arc::clone(&router);
        tokio::spawn(async move {
            router.handle_connection(stream, addr).await;
        });
    }
}

fn write_info_file(path: &PathBuf, info: &BridgeInfo) -> Result<(), Box<dyn std::error::Error>> {
    let json = serde_json::to_string_pretty(info)?;
    std::fs::write(path, json)?;
    Ok(())
}
