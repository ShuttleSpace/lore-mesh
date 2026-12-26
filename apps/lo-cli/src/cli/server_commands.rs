use crate::cli::support::Parsed;
use lo_api::{escape, ApiError, ErrorCategory};
use std::env;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn server_data_dir(p: &Parsed) -> PathBuf {
    if let Some(d) = &p.data_dir {
        return PathBuf::from(d);
    }
    if let Some(d) = &p.db {
        return PathBuf::from(d);
    }
    if let Ok(d) = env::var("LO_SERVER_DATA_DIR") {
        if !d.trim().is_empty() {
            return PathBuf::from(d);
        }
    }
    let base = env::var("XDG_STATE_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var("HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(env::temp_dir);
    base.join("lo").join("server")
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let end = after.find('"')?;
    Some(after[..end].to_string())
}

fn server_config_path(p: &Parsed, dir: &Path) -> PathBuf {
    p.config
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("server.json"))
}

fn read_server_bind(p: &Parsed, dir: &Path) -> Result<String, ApiError> {
    if let Some(l) = &p.listen {
        return Ok(l.clone());
    }
    let cfg = server_config_path(p, dir);
    if cfg.exists() {
        let text = fs::read_to_string(&cfg).map_err(|e| {
            ApiError::new(
                "SERVER_CONFIG_IO",
                ErrorCategory::Unavailable,
                e.to_string(),
            )
        })?;
        if let Some(v) =
            json_string_field(&text, "bind").or_else(|| json_string_field(&text, "listen"))
        {
            return Ok(v);
        }
    }
    Ok("127.0.0.1:7443".to_string())
}

fn validate_listen(listen: &str) -> Result<(), ApiError> {
    let addr = listen.parse::<std::net::SocketAddr>().map_err(|_| {
        ApiError::new(
            "INVALID_LISTEN",
            ErrorCategory::Validation,
            format!("invalid listen address: {listen}"),
        )
    })?;
    if addr.port() == 0 {
        return Err(ApiError::new(
            "INVALID_LISTEN",
            ErrorCategory::Validation,
            "port 0 is not stable for server management",
        ));
    }
    Ok(())
}

fn server_binary() -> Result<PathBuf, ApiError> {
    if let Ok(b) = env::var("LO_SERVER_BIN") {
        if !b.trim().is_empty() {
            return Ok(PathBuf::from(b));
        }
    }
    let exe = env::current_exe().map_err(|e| {
        ApiError::new(
            "SERVER_BINARY_NOT_FOUND",
            ErrorCategory::Unavailable,
            e.to_string(),
        )
    })?;
    let candidate = exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("lo-server{}", std::env::consts::EXE_SUFFIX));
    if candidate.exists() {
        return Ok(candidate);
    }
    Err(ApiError::new(
        "SERVER_BINARY_NOT_FOUND",
        ErrorCategory::Unavailable,
        format!(
            "lo-server binary not found next to {} (set LO_SERVER_BIN)",
            exe.display()
        ),
    ))
}

fn init_server_layout(p: &Parsed) -> Result<(PathBuf, PathBuf, String), ApiError> {
    let dir = server_data_dir(p);
    fs::create_dir_all(dir.join("data"))
        .map_err(|e| ApiError::new("SERVER_IO", ErrorCategory::Unavailable, e.to_string()))?;
    fs::create_dir_all(dir.join("logs"))
        .map_err(|e| ApiError::new("SERVER_IO", ErrorCategory::Unavailable, e.to_string()))?;
    let listen = read_server_bind(p, &dir)?;
    validate_listen(&listen)?;
    let cfg = server_config_path(p, &dir);
    if !cfg.exists() {
        let text = format!(
            "{{\n  \"data_dir\": \"{}\",\n  \"bind\": \"{}\"\n}}\n",
            escape(&dir.join("data").display().to_string()),
            escape(&listen)
        );
        fs::write(&cfg, text)
            .map_err(|e| ApiError::new("SERVER_IO", ErrorCategory::Unavailable, e.to_string()))?;
    }
    Ok((dir, cfg, listen))
}

fn server_pid_path(dir: &Path) -> PathBuf {
    dir.join("server.pid")
}

fn read_pid(dir: &Path) -> Option<u32> {
    fs::read_to_string(server_pid_path(dir))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn pid_alive(pid: u32) -> bool {
    Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn pid_identity_ok(pid: u32, dir: &Path) -> bool {
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output();
    match out {
        Ok(o) => {
            let cmd = String::from_utf8_lossy(&o.stdout);
            let state_dir = dir.join("data").display().to_string();
            cmd.contains("lo-server") && cmd.contains("--state-dir") && cmd.contains(&state_dir)
        }
        Err(_) => false,
    }
}

fn connectable(listen: &str) -> String {
    match listen.parse::<std::net::SocketAddr>() {
        Ok(addr) if addr.ip().is_unspecified() => format!("127.0.0.1:{}", addr.port()),
        _ => listen.to_string(),
    }
}

fn server_wait_ready(listen: &str, timeout: Duration) -> bool {
    let addr = connectable(listen);
    let deadline = Instant::now() + timeout;
    loop {
        if TcpStream::connect_timeout(
            &addr
                .parse()
                .unwrap_or_else(|_| "127.0.0.1:1".parse().unwrap()),
            Duration::from_millis(150),
        )
        .is_ok()
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) fn server_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "init" => {
            let (dir, cfg, listen) = init_server_layout(p)?;
            Ok(format!("{{\"initialized\":true,\"data_dir\":\"{}\",\"state_dir\":\"{}\",\"config\":\"{}\",\"bind\":\"{}\"}}",
                escape(&dir.display().to_string()), escape(&dir.join("data").display().to_string()), escape(&cfg.display().to_string()), escape(&listen)))
        }
        "config" => {
            let action = p.args.get(1).map(|s| s.as_str()).unwrap_or("show");
            let dir = server_data_dir(p);
            let cfg = server_config_path(p, &dir);
            if action == "validate" {
                let text = fs::read_to_string(&cfg).map_err(|e| ApiError::new("SERVER_CONFIG_IO", ErrorCategory::Unavailable, e.to_string()))?;
                let bind = json_string_field(&text, "bind").or_else(|| json_string_field(&text, "listen"))
                    .ok_or_else(|| ApiError::new("INVALID_CONFIG", ErrorCategory::Validation, "config must define bind or listen"))?;
                validate_listen(&bind)?;
                let loopback = connectable(&bind).starts_with("127.0.0.1:") || connectable(&bind).starts_with("[::1]:");
                Ok(format!("{{\"valid\":true,\"config\":\"{}\",\"bind\":\"{}\",\"loopback\":{}}}", escape(&cfg.display().to_string()), escape(&bind), loopback))
            } else if action == "show" {
                let text = fs::read_to_string(&cfg).map_err(|e| ApiError::new("SERVER_CONFIG_IO", ErrorCategory::Unavailable, e.to_string()))?;
                Ok(format!("{{\"config\":\"{}\",\"content\":\"{}\"}}", escape(&cfg.display().to_string()), escape(&text)))
            } else {
                Err(ApiError::new("USAGE_ERROR", ErrorCategory::Validation, "server config requires validate|show"))
            }
        }
        "start" => {
            let (dir, _cfg, listen) = init_server_layout(p)?;
            if let Some(pid) = read_pid(&dir) {
                if pid_alive(pid) && pid_identity_ok(pid, &dir) {
                    return Err(ApiError::new("SERVER_ALREADY_RUNNING", ErrorCategory::Conflict, format!("server pid {pid} is already running for {}", dir.display())));
                }
                let _ = fs::remove_file(server_pid_path(&dir));
            }
            let bin = server_binary()?;
            let log_path = dir.join("logs").join("server.log");
            let log = fs::OpenOptions::new().create(true).append(true).open(&log_path)
                .map_err(|e| ApiError::new("SERVER_IO", ErrorCategory::Unavailable, e.to_string()))?;
            let log_err = log.try_clone().map_err(|e| ApiError::new("SERVER_IO", ErrorCategory::Unavailable, e.to_string()))?;
            let state_dir = dir.join("data");
            let child = Command::new(&bin).arg("serve").arg("--state-dir").arg(&state_dir).arg("--bind").arg(&listen)
                .stdin(std::process::Stdio::null()).stdout(log).stderr(log_err).spawn()
                .map_err(|e| ApiError::new("SERVER_SPAWN_FAILED", ErrorCategory::Unavailable, e.to_string()))?;
            let pid = child.id();
            fs::write(server_pid_path(&dir), pid.to_string()).map_err(|e| ApiError::new("SERVER_IO", ErrorCategory::Unavailable, e.to_string()))?;
            if !server_wait_ready(&listen, Duration::from_secs(5)) {
                let tail = fs::read_to_string(&log_path).unwrap_or_default();
                let _ = Command::new("kill").arg("-TERM").arg(pid.to_string()).status();
                let _ = fs::remove_file(server_pid_path(&dir));
                return Err(ApiError::new("SERVER_START_FAILED", ErrorCategory::Unavailable,
                    format!("server did not become ready on {listen}; log: {}", tail.chars().rev().take(1000).collect::<String>().chars().rev().collect::<String>())));
            }
            Ok(format!("{{\"started\":true,\"pid\":{pid},\"data_dir\":\"{}\",\"state_dir\":\"{}\",\"bind\":\"{}\",\"log\":\"{}\"}}",
                escape(&dir.display().to_string()), escape(&state_dir.display().to_string()), escape(&listen), escape(&log_path.display().to_string())))
        }
        "status" => {
            let dir = server_data_dir(p);
            let listen = read_server_bind(p, &dir).unwrap_or_else(|_| "127.0.0.1:7443".into());
            match read_pid(&dir) {
                Some(pid) if pid_alive(pid) && pid_identity_ok(pid, &dir) => {
                    let addr = connectable(&listen);
                    let reachable = TcpStream::connect_timeout(&addr.parse().unwrap_or_else(|_| "127.0.0.1:1".parse().unwrap()), Duration::from_millis(200)).is_ok();
                    Ok(format!("{{\"running\":true,\"pid\":{pid},\"data_dir\":\"{}\",\"bind\":\"{}\",\"reachable\":{reachable}}}",
                        escape(&dir.display().to_string()), escape(&listen)))
                }
                Some(pid) if pid_alive(pid) => Ok(format!("{{\"running\":false,\"pid\":{pid},\"identity_verified\":false,\"reason\":\"pid does not belong to this lo-server data dir\",\"data_dir\":\"{}\"}}", escape(&dir.display().to_string()))),
                _ => Ok(format!("{{\"running\":false,\"data_dir\":\"{}\"}}", escape(&dir.display().to_string()))),
            }
        }
        "stop" => {
            let dir = server_data_dir(p);
            let Some(pid) = read_pid(&dir) else { return Ok(format!("{{\"stopped\":false,\"running\":false,\"data_dir\":\"{}\"}}", escape(&dir.display().to_string()))); };
            if !pid_alive(pid) {
                let _ = fs::remove_file(server_pid_path(&dir));
                return Ok(format!("{{\"stopped\":false,\"running\":false,\"stale_pid\":{pid},\"data_dir\":\"{}\"}}", escape(&dir.display().to_string())));
            }
            if !pid_identity_ok(pid, &dir) {
                return Err(ApiError::new("PID_IDENTITY_MISMATCH", ErrorCategory::Conflict, format!("refusing to stop pid {pid}: process identity does not match lo-server for {}", dir.display())));
            }
            let _ = Command::new("kill").arg("-TERM").arg(pid.to_string()).status();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && pid_alive(pid) { std::thread::sleep(Duration::from_millis(50)); }
            if pid_alive(pid) { let _ = Command::new("kill").arg("-KILL").arg(pid.to_string()).status(); std::thread::sleep(Duration::from_millis(100)); }
            let _ = fs::remove_file(server_pid_path(&dir));
            Ok(format!("{{\"stopped\":true,\"pid\":{pid},\"data_dir\":\"{}\"}}", escape(&dir.display().to_string())))
        }
        "logs" => {
            let dir = server_data_dir(p);
            let log_path = dir.join("logs").join("server.log");
            let content = fs::read_to_string(&log_path).unwrap_or_default();
            if p.follow {
                use std::io::Write;
                print!("{content}");
                let _ = std::io::stdout().flush();
                let mut offset = content.len();
                loop {
                    std::thread::sleep(Duration::from_millis(200));
                    if let Ok(text) = fs::read_to_string(&log_path) {
                        if text.len() > offset { print!("{}", &text[offset..]); let _ = std::io::stdout().flush(); offset = text.len(); }
                    }
                }
            }
            Ok(format!("{{\"log_path\":\"{}\",\"content\":\"{}\"}}", escape(&log_path.display().to_string()), escape(&content)))
        }
        "doctor" => {
            let dir = server_data_dir(p);
            let bin = server_binary();
            let cfg = server_config_path(p, &dir);
            let config_ok = cfg.exists() && fs::read_to_string(&cfg).ok().and_then(|t| json_string_field(&t, "bind").or_else(|| json_string_field(&t, "listen"))).and_then(|b| validate_listen(&b).ok()).is_some();
            let writable = fs::create_dir_all(dir.join("logs")).is_ok();
            let listen = read_server_bind(p, &dir).unwrap_or_else(|_| "127.0.0.1:7443".into());
            let bind_available = TcpListener::bind(&connectable(&listen)).is_ok();
            let pid_state = match read_pid(&dir) { Some(pid) if pid_alive(pid) && pid_identity_ok(pid, &dir) => format!("{{\"running\":true,\"pid\":{pid}}}"), _ => "{\"running\":false}".to_string() };
            let ok = bin.is_ok() && writable;
            Ok(format!("{{\"ok\":{ok},\"binary\":{},\"config_ok\":{config_ok},\"data_dir_writable\":{writable},\"bind\":\"{}\",\"bind_available\":{bind_available},\"server\":{pid_state}}}",
                match &bin { Ok(b) => format!("{{\"path\":\"{}\",\"present\":true}}", escape(&b.display().to_string())), Err(e) => format!("{{\"present\":false,\"error\":\"{}\"}}", escape(&e.message)) }, escape(&listen)))
        }
        "run" => {
            if !p.foreground { return Err(ApiError::new("USAGE_ERROR", ErrorCategory::Validation, "server run requires --foreground")); }
            let (dir, _cfg, listen) = init_server_layout(p)?;
            let bin = server_binary()?;
            let state_dir = dir.join("data");
            let mut cmd = Command::new(&bin);
            cmd.arg("serve").arg("--state-dir").arg(&state_dir).arg("--bind").arg(&listen);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                let err = cmd.exec();
                return Err(ApiError::new("SERVER_EXEC_FAILED", ErrorCategory::Unavailable, err.to_string()));
            }
            #[allow(unreachable_code)]
            {
                let status = cmd.status().map_err(|e| ApiError::new("SERVER_EXEC_FAILED", ErrorCategory::Unavailable, e.to_string()))?;
                Ok(format!("{{\"foreground\":true,\"exit_code\":{}}}", status.code().unwrap_or(1)))
            }
        }
        other => Err(ApiError::new("USAGE_ERROR", ErrorCategory::Validation,
            format!("server requires init|start|stop|status|logs|doctor|run --foreground|config validate|show (got {other})"))),
    }
}
