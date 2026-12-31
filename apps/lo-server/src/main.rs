use lo_server_core::{Json, ObjectStoreGatewayConfig, Server, ServerConfig};

const SNAPSHOT_FILES: [&str; 10] = [
    "state.db",
    "audit.jsonl",
    "audit-archive.jsonl",
    "admin.token",
    "audit-signing.key",
    "audit-checkpoint.json",
    "audit-keyring.json",
    "events.jsonl",
    "events-archive.jsonl",
    "sessions.json",
];
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
static SHUTDOWN_SIGNALLED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

#[cfg(unix)]
extern "C" fn handle_shutdown_signal(_: i32) {
    SHUTDOWN_SIGNALLED.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_shutdown_signals() {
    // SIGINT and SIGTERM request the same graceful shutdown as Server::shutdown().
    unsafe {
        signal(2, handle_shutdown_signal);
        signal(15, handle_shutdown_signal);
    }
}

#[cfg(unix)]
fn spawn_shutdown_watcher(server: Arc<Server>) {
    std::thread::spawn(move || {
        while !SHUTDOWN_SIGNALLED.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        server.shutdown();
    });
}

fn usage() -> ! {
    eprintln!("usage: lo-server serve --state-dir DIR [--bind HOST:PORT] [--grpc-bind HOST:PORT] [--allow-public] [--trusted-proxy IP|CIDR]... [--tls-cert FILE --tls-key FILE] [--cors-origin ORIGIN]... [--objectstore-target s3://bucket/prefix] [--objectstore-provider aws|r2|oss|cos|compatible] [--objectstore-region REGION] [--objectstore-endpoint URL] [--objectstore-presign-endpoint URL] [--objectstore-path-style|--objectstore-virtual-host] [--objectstore-presign-expires N] [--objectstore-max-presign-expires N] [--audit-anchor FILE] [--audit-worm-url URL] [--audit-worm-retention-secs N] [--audit-worm-auth-env VAR] [--oidc-issuer URL] [--oidc-audience AUD] [--oidc-jwks FILE] [--audit-retention N] [--event-retention N]\n       lo-server verify --state-dir DIR
       lo-server doctor --state-dir DIR
       lo-server snapshot --state-dir DIR --out DIR
       lo-server backup --state-dir DIR --out DIR
       lo-server restore --snapshot DIR --target DIR
       lo-server maintenance --state-dir DIR");
    std::process::exit(2);
}

fn arg_value(args: &[String], i: &mut usize) -> String {
    *i += 1;
    args.get(*i).cloned().unwrap_or_else(|| usage())
}

fn sha256_hex(path: &Path) -> Result<(String, u64), String> {
    let data = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut h = Sha256::new();
    h.update(&data);
    Ok((format!("{:x}", h.finalize()), data.len() as u64))
}

fn set_private_permissions(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|e| format!("set permissions on {}: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

fn validate_state_dir(dir: &Path) -> Result<(), String> {
    for name in ["state.db", "audit.jsonl", "admin.token"] {
        if !dir.join(name).is_file() {
            return Err(format!("missing {name} in {}", dir.display()));
        }
    }
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.to_path_buf());
    Server::new(cfg)
        .map(|_| ())
        .map_err(|e| format!("state/audit verification failed: {e}"))
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    fs::copy(src, dst).map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))?;
    sync_file(dst).map_err(|e| format!("sync {}: {e}", dst.display()))
}

fn sync_file(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

fn sync_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn atomic_write_private(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let mut created = None;
    for attempt in 0..8u32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = parent.join(format!(
            ".{name}.tmp-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp) {
            Ok(file) => {
                created = Some((tmp, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("write {label}: {e}")),
        }
    }
    let Some((tmp, mut f)) = created else {
        return Err(format!("write {label}: could not allocate temporary file"));
    };
    let result = (|| -> Result<(), String> {
        f.write_all(bytes)
            .map_err(|e| format!("write {label}: {e}"))?;
        f.sync_all().map_err(|e| format!("sync {label}: {e}"))?;
        drop(f);
        fs::rename(&tmp, path).map_err(|e| format!("commit {label}: {e}"))?;
        sync_dir(parent).map_err(|e| format!("sync snapshot dir: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn file_entries(dir: &Path) -> Result<Vec<Json>, String> {
    let mut entries = Vec::new();
    for name in SNAPSHOT_FILES {
        if !dir.join(name).is_file() {
            continue;
        }
        let (sha, bytes) = sha256_hex(&dir.join(name))?;
        entries.push(Json::obj(vec![
            ("path", Json::s(name)),
            ("sha256", Json::s(sha)),
            ("bytes", Json::Num(bytes as i64)),
        ]));
    }
    Ok(entries)
}

fn write_manifest(
    out: &Path,
    source: &Path,
    consistency: &str,
    reason: Option<&str>,
) -> Result<(), String> {
    let files = if consistency == "COMPLETE" {
        file_entries(out)?
    } else {
        let mut entries = Vec::new();
        for name in SNAPSHOT_FILES {
            let p = out.join(name);
            if p.is_file() {
                let (sha, bytes) = sha256_hex(&p)?;
                entries.push(Json::obj(vec![
                    ("path", Json::s(name)),
                    ("sha256", Json::s(sha)),
                    ("bytes", Json::Num(bytes as i64)),
                ]));
            }
        }
        entries
    };
    let mut pairs = vec![
        ("schema_version", Json::s("1.0")),
        (
            "snapshot_id",
            Json::s(format!("snap-{}-{}", now_secs(), std::process::id())),
        ),
        ("created_at", Json::Num(now_secs() as i64)),
        ("source_state_dir", Json::s(source.display().to_string())),
        ("service", Json::s("lo-server")),
        (
            "contract_version",
            Json::s(lo_server_core::CONTRACT_VERSION),
        ),
        ("files", Json::Arr(files)),
        ("consistency", Json::s(consistency)),
        (
            "components",
            Json::Arr(vec![
                Json::obj(vec![
                    ("name", Json::s("control-plane")),
                    ("consistency", Json::s(consistency)),
                ]),
                Json::obj(vec![
                    ("name", Json::s("repository-blobs")),
                    ("consistency", Json::s("NOT_INCLUDED")),
                    (
                        "reason",
                        Json::s("V0.1 server does not store repository blobs; no official Lore blob store snapshot API is available"),
                    ),
                ]),
            ]),
        ),
    ];
    if let Some(r) = reason {
        pairs.push(("reason", Json::s(r)));
    }
    let manifest = Json::obj(pairs);
    let p = out.join("backup-manifest.json");
    atomic_write_private(&p, manifest.dump().as_bytes(), "manifest")
}

fn read_manifest(snapshot: &Path) -> Result<Json, String> {
    let raw = fs::read_to_string(snapshot.join("backup-manifest.json"))
        .map_err(|e| format!("read backup manifest: {e}"))?;
    lo_server_core::json::parse(&raw).map_err(|e| format!("parse backup manifest: {e}"))
}

fn verify_backup(snapshot: &Path) -> Result<Json, String> {
    let manifest = read_manifest(snapshot)?;
    let consistency = manifest
        .get_str("consistency")
        .ok_or("manifest missing consistency")?;
    if consistency != "COMPLETE" {
        return Err(format!("snapshot marked {consistency}"));
    }
    let components = manifest
        .get_arr("components")
        .ok_or("manifest missing components")?;
    let control = components
        .iter()
        .find(|c| c.get_str("name") == Some("control-plane"))
        .and_then(|c| c.get_str("consistency"))
        .ok_or("manifest missing control-plane component")?;
    if control != "COMPLETE" {
        return Err(format!("control-plane component is {control}"));
    }
    let files = manifest.get_arr("files").ok_or("manifest missing files")?;
    for name in ["state.db", "audit.jsonl", "admin.token"] {
        if !files.iter().any(|f| f.get_str("path") == Some(name)) {
            return Err(format!("manifest missing {name}"));
        }
    }
    for entry in files {
        let name = entry.get_str("path").ok_or("manifest entry missing path")?;
        if !SNAPSHOT_FILES.contains(&name) {
            return Err(format!("manifest contains unexpected file {name}"));
        }
        let expected_sha = entry
            .get_str("sha256")
            .ok_or("manifest entry missing sha256")?;
        let expected_bytes = entry
            .get_i64("bytes")
            .ok_or("manifest entry missing bytes")?;
        let (actual_sha, actual_bytes) = sha256_hex(&snapshot.join(name))?;
        if actual_sha != expected_sha || actual_bytes as i64 != expected_bytes {
            return Err(format!("checksum/size mismatch for {name}"));
        }
    }
    validate_state_dir(snapshot)?;
    Ok(manifest)
}

fn cmd_verify(state_dir: &Path) -> Result<String, String> {
    validate_state_dir(state_dir)?;
    Ok(Json::obj(vec![
        ("ok", Json::Bool(true)),
        ("state_dir", Json::s(state_dir.display().to_string())),
        ("audit_chain", Json::s("valid")),
    ])
    .dump())
}

fn cmd_snapshot(state_dir: &Path, out: &Path) -> Result<String, String> {
    if out.exists()
        && fs::read_dir(out)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        return Err(format!(
            "snapshot output already exists and is not empty: {}",
            out.display()
        ));
    }
    fs::create_dir_all(out).map_err(|e| format!("create snapshot dir: {e}"))?;
    for name in SNAPSHOT_FILES {
        if name == "state.db" {
            let dest = out.join(name);
            lo_server_core::backup_control_db(state_dir, &dest)?;
            sync_file(&dest).map_err(|e| format!("sync {}: {e}", dest.display()))?;
            continue;
        }
        let src = state_dir.join(name);
        if src.is_file() {
            copy_file(&src, &out.join(name))?;
        }
    }
    let validation = (|| -> Result<(), String> {
        set_private_permissions(out, 0o700)?;
        set_private_permissions(&out.join("admin.token"), 0o600)?;
        validate_state_dir(out)
    })();
    match validation {
        Ok(()) => {
            write_manifest(out, state_dir, "COMPLETE", None)?;
            let manifest = read_manifest(out)?;
            Ok(Json::obj(vec![
                ("snapshot", Json::s(out.display().to_string())),
                (
                    "manifest",
                    Json::s(out.join("backup-manifest.json").display().to_string()),
                ),
                ("consistency", Json::s("COMPLETE")),
                (
                    "snapshot_id",
                    Json::s(manifest.get_str("snapshot_id").unwrap_or("")),
                ),
            ])
            .dump())
        }
        Err(reason) => {
            write_manifest(out, state_dir, "INCOMPLETE", Some(&reason))?;
            Err(format!("snapshot marked INCOMPLETE: {reason}"))
        }
    }
}

fn cmd_restore(snapshot: &Path, target: &Path) -> Result<String, String> {
    let manifest = verify_backup(snapshot)?;
    if target.exists() {
        return Err(format!(
            "restore target already exists: {}",
            target.display()
        ));
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("create target parent: {e}"))?;
    let tmp = parent.join(format!(
        ".{}.restore-{}-{}",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("restore"),
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let staged = (|| -> Result<(), String> {
        fs::create_dir(&tmp).map_err(|e| format!("create restore staging dir: {e}"))?;
        for name in SNAPSHOT_FILES {
            let src = snapshot.join(name);
            if src.is_file() {
                copy_file(&src, &tmp.join(name))?;
            }
        }
        copy_file(
            &snapshot.join("backup-manifest.json"),
            &tmp.join("backup-manifest.json"),
        )?;
        set_private_permissions(&tmp, 0o700)?;
        set_private_permissions(&tmp.join("admin.token"), 0o600)?;
        validate_state_dir(&tmp)?;
        sync_dir(&tmp).map_err(|e| format!("sync restore staging dir: {e}"))?;
        fs::rename(&tmp, target).map_err(|e| format!("atomic switch to target failed: {e}"))?;
        sync_dir(parent).map_err(|e| format!("sync restore target parent: {e}"))?;
        Ok(())
    })();
    if let Err(e) = staged {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(Json::obj(vec![
        ("restored", Json::Bool(true)),
        ("target", Json::s(target.display().to_string())),
        (
            "snapshot_id",
            Json::s(manifest.get_str("snapshot_id").unwrap_or("")),
        ),
        ("verified", Json::Bool(true)),
    ])
    .dump())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    match args[0].as_str() {
        "serve" => serve(&args),
        "verify" | "doctor" => {
            let mut state_dir = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--state-dir" {
                    state_dir = Some(PathBuf::from(arg_value(&args, &mut i)));
                } else {
                    usage();
                }
                i += 1;
            }
            let dir = state_dir.unwrap_or_else(|| usage());
            match cmd_verify(&dir) {
                Ok(out) => println!("{out}"),
                Err(e) => {
                    eprintln!("lo-server verify: {e}");
                    std::process::exit(1);
                }
            }
        }
        "snapshot" | "backup" => {
            let mut state_dir = None;
            let mut out = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--state-dir" => state_dir = Some(PathBuf::from(arg_value(&args, &mut i))),
                    "--out" => out = Some(PathBuf::from(arg_value(&args, &mut i))),
                    _ => usage(),
                }
                i += 1;
            }
            let dir = state_dir.unwrap_or_else(|| usage());
            let out = out.unwrap_or_else(|| usage());
            match cmd_snapshot(&dir, &out) {
                Ok(s) => println!("{s}"),
                Err(e) => {
                    eprintln!("lo-server snapshot: {e}");
                    std::process::exit(1);
                }
            }
        }
        "maintenance" => {
            let mut state_dir = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--state-dir" {
                    state_dir = Some(PathBuf::from(arg_value(&args, &mut i)));
                } else {
                    usage();
                }
                i += 1;
            }
            let dir = state_dir.unwrap_or_else(|| usage());
            match cmd_verify(&dir) {
                Ok(_) => println!("{}", Json::obj(vec![("ok", Json::Bool(true)), ("state_dir", Json::s(dir.display().to_string())), ("mode", Json::s("offline-consistency-check")), ("mutated", Json::Bool(false)), ("note", Json::s("quiesce writes before snapshot; V0.1 performs no online compaction"))]).dump()),
                Err(e) => { eprintln!("lo-server maintenance: {e}"); std::process::exit(1); }
            }
        }
        "restore" => {
            let mut snapshot = None;
            let mut target = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--snapshot" => snapshot = Some(PathBuf::from(arg_value(&args, &mut i))),
                    "--target" => target = Some(PathBuf::from(arg_value(&args, &mut i))),
                    _ => usage(),
                }
                i += 1;
            }
            let snapshot = snapshot.unwrap_or_else(|| usage());
            let target = target.unwrap_or_else(|| usage());
            match cmd_restore(&snapshot, &target) {
                Ok(s) => println!("{s}"),
                Err(e) => {
                    eprintln!("lo-server restore: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => usage(),
    }
}

fn serve(args: &[String]) {
    let mut bind = "127.0.0.1:8787".to_string();
    let mut grpc_bind: Option<String> = None;
    let mut state_dir: Option<PathBuf> = None;
    let mut allow_public = false;
    let mut trusted_proxies = Vec::new();
    let mut tls_cert = None;
    let mut tls_key = None;
    let mut audit_anchor: Option<PathBuf> = None;
    let mut audit_worm_url: Option<String> = None;
    let mut audit_worm_retention_secs: Option<u64> = None;
    let mut audit_worm_auth_env: Option<String> = None;
    let mut audit_retention: usize = 100_000;
    let mut event_retention: usize = 100_000;
    let mut oidc_issuer = None;
    let mut oidc_audience = None;
    let mut oidc_jwks = None;
    let mut objectstore_target = std::env::var("LORE_MESH_OBJECTSTORE_TARGET").ok();
    let mut objectstore_provider = std::env::var("LORE_MESH_AWS_PROVIDER").ok();
    let mut objectstore_region = std::env::var("LORE_MESH_AWS_REGION")
        .ok()
        .or_else(|| std::env::var("AWS_REGION").ok());
    let mut objectstore_endpoint = std::env::var("LORE_MESH_OBJECTSTORE_ENDPOINT").ok();
    let mut objectstore_presign_endpoint =
        std::env::var("LORE_MESH_OBJECTSTORE_PRESIGN_ENDPOINT").ok();
    let mut objectstore_path_style: Option<bool> = None;
    let mut objectstore_presign_expires: Option<u64> = None;
    let mut objectstore_max_presign_expires: Option<u64> = None;
    let mut objectstore_flags_seen = false;
    let mut cors_allow_origins: Vec<String> = std::env::var("LO_SERVER_CORS_ORIGINS")
        .map(|value| {
            value
                .split(',')
                .map(|origin| origin.trim().to_string())
                .filter(|origin| !origin.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                bind = args.get(i).cloned().unwrap_or_else(|| usage());
            }
            "--grpc-bind" => {
                i += 1;
                grpc_bind = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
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
            "--audit-anchor" => {
                i += 1;
                audit_anchor = Some(PathBuf::from(
                    args.get(i).cloned().unwrap_or_else(|| usage()),
                ));
            }
            "--audit-worm-url" => {
                i += 1;
                audit_worm_url = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
            }
            "--audit-worm-retention-secs" => {
                i += 1;
                audit_worm_retention_secs = Some(
                    args.get(i)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or_else(|| usage()),
                );
            }
            "--audit-worm-auth-env" => {
                i += 1;
                audit_worm_auth_env = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
            }
            "--audit-retention" => {
                i += 1;
                audit_retention = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| usage());
            }
            "--event-retention" => {
                i += 1;
                event_retention = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| usage());
            }
            "--oidc-issuer" => {
                i += 1;
                oidc_issuer = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
            }
            "--oidc-audience" => {
                i += 1;
                oidc_audience = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
            }
            "--oidc-jwks" => {
                i += 1;
                oidc_jwks = Some(PathBuf::from(
                    args.get(i).cloned().unwrap_or_else(|| usage()),
                ));
            }
            "--cors-origin" => {
                i += 1;
                cors_allow_origins.push(args.get(i).cloned().unwrap_or_else(|| usage()));
            }
            "--objectstore-target" => {
                i += 1;
                objectstore_target = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
                objectstore_flags_seen = true;
            }
            "--objectstore-provider" => {
                i += 1;
                objectstore_provider = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
                objectstore_flags_seen = true;
            }
            "--objectstore-region" => {
                i += 1;
                objectstore_region = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
                objectstore_flags_seen = true;
            }
            "--objectstore-endpoint" => {
                i += 1;
                objectstore_endpoint = Some(args.get(i).cloned().unwrap_or_else(|| usage()));
                objectstore_flags_seen = true;
            }
            "--objectstore-presign-endpoint" => {
                i += 1;
                objectstore_presign_endpoint =
                    Some(args.get(i).cloned().unwrap_or_else(|| usage()));
                objectstore_flags_seen = true;
            }
            "--objectstore-path-style" => {
                objectstore_path_style = Some(true);
                objectstore_flags_seen = true;
            }
            "--objectstore-virtual-host" => {
                objectstore_path_style = Some(false);
                objectstore_flags_seen = true;
            }
            "--objectstore-presign-expires" => {
                i += 1;
                objectstore_presign_expires = Some(
                    args.get(i)
                        .and_then(|value| value.parse().ok())
                        .unwrap_or_else(|| usage()),
                );
                objectstore_flags_seen = true;
            }
            "--objectstore-max-presign-expires" => {
                i += 1;
                objectstore_max_presign_expires = Some(
                    args.get(i)
                        .and_then(|value| value.parse().ok())
                        .unwrap_or_else(|| usage()),
                );
                objectstore_flags_seen = true;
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
    cfg.grpc_bind = grpc_bind;
    cfg.allow_public = allow_public;
    cfg.trusted_proxies = trusted_proxies;
    cfg.tls_cert = tls_cert;
    cfg.tls_key = tls_key;
    cfg.audit_anchor = audit_anchor;
    cfg.audit_worm_url = audit_worm_url;
    cfg.audit_worm_retention_secs = audit_worm_retention_secs;
    cfg.audit_worm_auth_env = audit_worm_auth_env;
    cfg.audit_retention = audit_retention;
    cfg.event_retention = event_retention;
    cfg.oidc_issuer = oidc_issuer;
    cfg.oidc_audience = oidc_audience;
    cfg.oidc_jwks = oidc_jwks;
    cfg.cors_allow_origins = cors_allow_origins;
    if let Some(target) = objectstore_target {
        let read_env = |primary: &str, fallback: &str| {
            std::env::var(primary)
                .ok()
                .or_else(|| std::env::var(fallback).ok())
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let Some(access_key_id) = read_env("LORE_MESH_AWS_ACCESS_KEY_ID", "AWS_ACCESS_KEY_ID")
        else {
            eprintln!("lo-server: object-store gateway requires LORE_MESH_AWS_ACCESS_KEY_ID or AWS_ACCESS_KEY_ID");
            std::process::exit(1);
        };
        let Some(secret_access_key) =
            read_env("LORE_MESH_AWS_SECRET_ACCESS_KEY", "AWS_SECRET_ACCESS_KEY")
        else {
            eprintln!("lo-server: object-store gateway requires LORE_MESH_AWS_SECRET_ACCESS_KEY or AWS_SECRET_ACCESS_KEY");
            std::process::exit(1);
        };
        let mut gateway = ObjectStoreGatewayConfig::new(target, access_key_id, secret_access_key);
        if let Some(provider) = objectstore_provider {
            gateway.provider = provider;
        }
        if let Some(region) = objectstore_region {
            gateway.region = region;
        }
        gateway.endpoint = objectstore_endpoint;
        gateway.presign_endpoint = objectstore_presign_endpoint;
        gateway.path_style = objectstore_path_style;
        gateway.session_token = read_env("LORE_MESH_AWS_SESSION_TOKEN", "AWS_SESSION_TOKEN");
        if let Some(expires) = objectstore_presign_expires {
            gateway.default_presign_seconds = expires;
        }
        if let Some(expires) = objectstore_max_presign_expires {
            gateway.max_presign_seconds = expires;
        }
        cfg.object_store = Some(gateway);
    } else if objectstore_flags_seen {
        eprintln!("lo-server: --objectstore-target is required when object-store gateway options are set");
        std::process::exit(1);
    }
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
    if let Some(grpc) = &server.config.grpc_bind {
        match server.bind_grpc() {
            Ok(gl) => {
                let g = Arc::clone(&server);
                std::thread::spawn(move || g.serve_grpc(gl));
                eprintln!("lo-server gRPC listening on {grpc}");
            }
            Err(e) => {
                eprintln!("lo-server: {e}");
                std::process::exit(1);
            }
        }
    }
    eprintln!("lo-server listening on http://{}", bind);
    #[cfg(unix)]
    {
        install_shutdown_signals();
        spawn_shutdown_watcher(Arc::clone(&server));
    }
    server.serve(listener);
}
