mod handlers;
mod parser;
mod response;
mod router;
mod server;

use std::{net::SocketAddr, sync::Arc};

use parking_lot::RwLock;
use tokio::{net::TcpListener, signal};

use search::InvertedIndex;

#[derive(Clone)]
pub struct AppState {
    pub index: Arc<InvertedIndex>,
    pub stats: Arc<RwLock<Stats>>,
}

#[derive(Default)]
pub struct Stats {
    pub connections: u64,
    pub requests: u64,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let addr: SocketAddr = parse_listen_arg();
    let listener = TcpListener::bind(addr).await?;
    eprintln!("listening on http://{addr}");

    let state = AppState {
        index: Arc::new(InvertedIndex::new()),
        stats: Arc::new(RwLock::new(Stats::default())),
    };

    let shutdown = async {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            let mut sigterm = signal(SignalKind::terminate()).unwrap_or_else(|e| {
                eprintln!("Warning: could not register SIGTERM handler: {e}. Ctrl-C only.");
                std::process::exit(1);
            });
            tokio::select! {
                _ = signal::ctrl_c() => {}
                _ = sigterm.recv() => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = signal::ctrl_c().await;
        }
    };

    server::serve(listener, state, shutdown).await;
    Ok(())
}

fn parse_listen_arg() -> SocketAddr {
    let mut listen = "127.0.0.1:8080".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--listen" {
            if let Some(v) = args.next() {
                listen = v;
            }
        }
    }
    listen.parse().unwrap_or_else(|e| {
        eprintln!("Error: invalid --listen address '{}': {}", listen, e);
        eprintln!("Expected format: <ip>:<port>, e.g. 127.0.0.1:8080");
        std::process::exit(1);
    })
}
