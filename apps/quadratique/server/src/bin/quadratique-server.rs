use std::process::ExitCode;

use quadratique_server::hosted::{self, HostedConfig, HostedServer};

const HELP: &str = "\
Usage: quadratique-server [OPTIONS]
       quadratique-server healthcheck [OPTIONS]

Run the hosted HTTPS Quadratique server for VPS and Docker deployments.

Options:
  --data-dir <PATH>               Data folder path (env: QUADRATIQUE_HOME)
  --listen <ADDR>                 Bind address (env: QUADRATIQUE_LISTEN)
  --public-origin <URL>           Public origin URL (env: QUADRATIQUE_PUBLIC_ORIGIN)
  --tls-cert <PATH>               TLS certificate PEM file (env: QUADRATIQUE_TLS_CERT)
  --tls-key <PATH>                TLS private key PEM file (env: QUADRATIQUE_TLS_KEY)
  --behind-proxy                  Serve HTTP for a TLS reverse proxy (env: QUADRATIQUE_BEHIND_PROXY)
  --web-dir <PATH>                Web assets directory (env: QUADRATIQUE_WEB)
  --max-connections <N>           Max concurrent connections (env: QUADRATIQUE_MAX_CONNECTIONS)
  --request-timeout-secs <N>      Request receive timeout seconds (env: QUADRATIQUE_REQUEST_TIMEOUT_SECS)
  --reconcile-interval-secs <N>   Forge reconcile interval, 0 disables (env: QUADRATIQUE_RECONCILE_INTERVAL_SECS)
  --allow-token-only              Allow token-only auth without Access/OAuth (env: QUADRATIQUE_ALLOW_TOKEN_ONLY)
  -h, --help                      Print help
  -V, --version                   Print version";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("quadratique-server {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.first().map(String::as_str) == Some("healthcheck") {
        return match hosted::healthcheck_from_env(&args[1..], |k| std::env::var_os(k)).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("quadratique-server healthcheck failed: {error}");
                ExitCode::FAILURE
            }
        };
    }

    let config = match HostedConfig::from_args_and_env(&args, |k| std::env::var_os(k)) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("quadratique-server: {error}");
            return ExitCode::FAILURE;
        }
    };

    let server = match HostedServer::start(config.into_options()).await {
        Ok(server) => server,
        Err(error) => {
            eprintln!("quadratique-server: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mode = if server.is_tls() {
        "tls"
    } else {
        "behind-proxy"
    };
    eprintln!(
        "quadratique-server: pid {}, mode {}, listen {}, origin {}, data {}",
        std::process::id(),
        mode,
        server.address(),
        server.public_origin(),
        server.data_dir().display()
    );
    hosted::until_stopped(server, std::future::pending()).await;
    ExitCode::SUCCESS
}
