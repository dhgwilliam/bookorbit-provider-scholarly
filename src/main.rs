//! `scholarly` — serve the provider, or `scholarly healthcheck` for a
//! Docker health probe that works inside the scratch image (no shell).

use scholarly_provider::{app, config::Config, model::VERSION};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let config = Config::from_env();

    if args.iter().any(|a| a == "healthcheck") {
        std::process::exit(healthcheck(config.port));
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", config.port))
        .await
        .expect("could not bind the port");
    tracing::info!("scholarly-provider {} listening on :{}", VERSION, config.port);
    axum::serve(listener, app::App::new(config).router())
        .await
        .expect("server stopped");
}

fn healthcheck(port: u16) -> i32 {
    use std::io::{Read, Write};
    let addr = format!("127.0.0.1:{port}");
    let mut stream = match std::net::TcpStream::connect(&addr) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let request = format!("GET /healthz HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return 1;
    }
    let mut buf = Vec::new();
    if stream.read_to_end(&mut buf).is_err() {
        return 1;
    }
    let head = String::from_utf8_lossy(&buf);
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        0
    } else {
        1
    }
}
