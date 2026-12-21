use lo_server_core::ServerConfig;
use std::path::PathBuf;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!("usage: lo-server serve --state-dir DIR [--bind HOST:PORT] [--allow-public] [--trusted-proxy IP|CIDR]... [--tls-cert FILE --tls-key FILE]");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] != "serve" {
        usage();
    }
    let mut bind = "127.0.0.1:8787".to_string();
    let mut state_dir: Option<PathBuf> = None;
    let mut allow_public = false;
    let mut trusted_proxies = Vec::new();
    let mut tls_cert = None;
    let mut tls_key = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                bind = args.get(i).cloned().unwrap_or_else(|| usage());
            }
            "--state-dir" => {
                i += 1;
                state_dir = Some(PathBuf::from(
                    args.get(i).cloned().unwrap_or_else(|| usage()),
                ));
            }
            "--allow-public" => allow_public = true,
            "--trusted-proxy" => {
                i += 1;
                trusted_proxies.push(args.get(i).cloned().unwrap_or_else(|| usage()));
            }
            "--tls-cert" => {
                i += 1;
                tls_cert = Some(PathBuf::from(
                    args.get(i).cloned().unwrap_or_else(|| usage()),
                ));
            }
            "--tls-key" => {
                i += 1;
                tls_key = Some(PathBuf::from(
                    args.get(i).cloned().unwrap_or_else(|| usage()),
                ));
            }
            other => {
                eprintln!("unknown argument {other}");
                usage();
            }
        }
        i += 1;
    }
    let state_dir = state_dir.unwrap_or_else(|| usage());
    let mut cfg = ServerConfig::loopback(&bind, state_dir);
    cfg.allow_public = allow_public;
    cfg.trusted_proxies = trusted_proxies;
    cfg.tls_cert = tls_cert;
    cfg.tls_key = tls_key;
    let server = match lo_server_core::Server::new(cfg) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("lo-server: {e}");
            std::process::exit(1);
        }
    };
    let listener = match server.bind() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("lo-server: {e}");
            std::process::exit(1);
        }
    };
    eprintln!(
        "lo-server listening on http://{} (admin token: {})",
        bind,
        server.admin_token()
    );
    server.serve(listener);
}
