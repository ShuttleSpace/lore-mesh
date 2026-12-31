use crate::cli::support::*;
use lo_api::{escape, redact_secrets, ApiError, ErrorCategory};
use lo_bundle::{BundleLimits, BundleReader};
use lo_remote_objectstore::{
    parse_target, Credentials, ObjectStoreError, ObjectStorePeer, PeerLayout, Provider,
};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn map_store_error(error: ObjectStoreError) -> ApiError {
    let category = match error {
        ObjectStoreError::MissingCredentials => ErrorCategory::Unavailable,
        ObjectStoreError::InvalidConfig(_) | ObjectStoreError::InvalidName(_) => {
            ErrorCategory::Validation
        }
        _ => ErrorCategory::Unavailable,
    };
    ApiError::new("OBJECT_STORE_ERROR", category, redact_secrets(&error.message()))
}

fn credentials_from_env() -> Result<Credentials, ApiError> {
    let read = |primary: &str, fallback: &str| -> Option<String> {
        env::var(primary)
            .ok()
            .or_else(|| env::var(fallback).ok())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let access_key_id = read("LORE_MESH_AWS_ACCESS_KEY_ID", "AWS_ACCESS_KEY_ID");
    let secret_access_key = read("LORE_MESH_AWS_SECRET_ACCESS_KEY", "AWS_SECRET_ACCESS_KEY");
    let (Some(access_key_id), Some(secret_access_key)) = (access_key_id, secret_access_key) else {
        return Err(ApiError::new(
            "MISSING_CREDENTIALS",
            ErrorCategory::Unavailable,
            "object store credentials are required (set LORE_MESH_AWS_ACCESS_KEY_ID and LORE_MESH_AWS_SECRET_ACCESS_KEY, or AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY)",
        ));
    };
    let mut credentials = Credentials::new(access_key_id, secret_access_key);
    if let Some(token) = read("LORE_MESH_AWS_SESSION_TOKEN", "AWS_SESSION_TOKEN") {
        credentials = credentials.with_session_token(token);
    }
    Ok(credentials)
}

fn peer_for(p: &Parsed) -> Result<ObjectStorePeer, ApiError> {
    let target_url = p
        .target
        .clone()
        .or_else(|| p.args.get(1).cloned())
        .ok_or_else(|| {
            ApiError::new(
                "USAGE_ERROR",
                ErrorCategory::Validation,
                "objectstore requires --target s3://bucket/prefix",
            )
        })?;
    let target = parse_target(&target_url).map_err(map_store_error)?;
    let provider_name = p.provider.clone().unwrap_or_else(|| "compatible".to_string());
    let provider = Provider::parse(&provider_name).ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            format!(
                "unknown object store provider {provider_name} (expected aws, r2, oss, cos, cloudnext or compatible)"
            ),
        )
    })?;
    let region = p
        .region
        .clone()
        .or_else(|| env::var("LORE_MESH_AWS_REGION").ok())
        .or_else(|| env::var("AWS_REGION").ok())
        .unwrap_or_else(|| "us-east-1".to_string());
    ObjectStorePeer::from_target(
        &target,
        provider,
        &region,
        p.endpoint.clone(),
        p.path_style,
        credentials_from_env()?,
        PeerLayout::default(),
    )
    .map_err(map_store_error)
}

fn replica_of(p: &Parsed) -> Result<String, ApiError> {
    p.replica.clone().ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "objectstore requires --replica <id>",
        )
    })
}

fn repository_of(p: &Parsed) -> Result<String, ApiError> {
    p.repo_id.clone().ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "objectstore requires --repo-id <id>",
        )
    })
}

fn bundle_name(p: &Parsed, fallback: &str) -> String {
    p.name
        .clone()
        .or_else(|| p.bundle_id.clone())
        .unwrap_or_else(|| fallback.to_string())
}

pub(crate) fn objectstore_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    match sub {
        "push" | "publish" => {
            let input = p.input.clone().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "objectstore push requires --input <bundle file>",
                )
            })?;
            let bytes = fs::read(&input).map_err(|e| {
                ApiError::new(
                    "OBJECT_STORE_IO",
                    ErrorCategory::Unavailable,
                    format!("{input}: {e}"),
                )
            })?;
            let peer = peer_for(p)?;
            let repository = repository_of(p)?;
            let replica = replica_of(p)?;
            let fallback = Path::new(&input)
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "bundle".to_string());
            let name = bundle_name(p, &fallback);
            let published = peer
                .publish_bundle(&repository, &replica, &name, &bytes)
                .map_err(map_store_error)?;
            Ok(format!(
                "{{\"published\":true,\"repo_id\":\"{}\",\"replica\":\"{}\",\"name\":\"{}\",\"key\":\"{}\",\"size\":{},\"content_sha256\":\"{}\"}}",
                escape(&repository),
                escape(&replica),
                escape(&name),
                escape(&published.key),
                published.size,
                escape(&published.content_sha256)
            ))
        }
        "list" | "ls" => {
            let peer = peer_for(p)?;
            let repository = repository_of(p)?;
            let replica = replica_of(p)?;
            let entries = peer
                .list_bundles(&repository, &replica)
                .map_err(map_store_error)?;
            let items = entries
                .iter()
                .map(|entry| {
                    format!(
                        "{{\"key\":\"{}\",\"size\":{}}}",
                        escape(&entry.key),
                        entry.size
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            Ok(format!(
                "{{\"repo_id\":\"{}\",\"replica\":\"{}\",\"count\":{},\"objects\":[{}]}}",
                escape(&repository),
                escape(&replica),
                entries.len(),
                items
            ))
        }
        "pull" | "fetch" => {
            let output = p.output.clone().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "objectstore pull requires --output <directory>",
                )
            })?;
            let peer = peer_for(p)?;
            let repository = repository_of(p)?;
            let replica = replica_of(p)?;
            let mut names: Vec<String> = Vec::new();
            if let Some(name) = p.name.clone() {
                names.push(name);
            } else {
                for entry in peer
                    .list_bundles(&repository, &replica)
                    .map_err(map_store_error)?
                {
                    let file = entry
                        .key
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .to_string();
                    names.push(file);
                }
            }
            if names.is_empty() {
                return Ok(format!(
                    "{{\"pulled\":0,\"repo_id\":\"{}\",\"replica\":\"{}\",\"files\":[]}}",
                    escape(&repository),
                    escape(&replica)
                ));
            }
            let directory = PathBuf::from(&output);
            fs::create_dir_all(&directory).map_err(|e| {
                ApiError::new(
                    "OBJECT_STORE_IO",
                    ErrorCategory::Unavailable,
                    format!("{output}: {e}"),
                )
            })?;
            let mut files = Vec::new();
            for name in &names {
                let fetched = peer
                    .fetch_bundle(&repository, &replica, name)
                    .map_err(map_store_error)?;
                let path = directory.join(name);
                fs::write(&path, &fetched.bytes).map_err(|e| {
                    ApiError::new(
                        "OBJECT_STORE_IO",
                        ErrorCategory::Unavailable,
                        format!("{}: {e}", path.display()),
                    )
                })?;
                let verified = verify_bundle(&path)?;
                files.push(format!(
                    "{{\"name\":\"{}\",\"path\":\"{}\",\"size\":{},\"content_sha256\":\"{}\",\"bundle_verified\":{}}}",
                    escape(name),
                    escape(&path.display().to_string()),
                    fetched.bytes.len(),
                    escape(&fetched.content_sha256),
                    verified
                ));
            }
            Ok(format!(
                "{{\"pulled\":{},\"repo_id\":\"{}\",\"replica\":\"{}\",\"files\":[{}]}}",
                files.len(),
                escape(&repository),
                escape(&replica),
                files.join(",")
            ))
        }
        "presign" | "sign" => {
            let peer = peer_for(p)?;
            let repository = repository_of(p)?;
            let replica = replica_of(p)?;
            let name = p.name.clone().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "objectstore presign requires --name <bundle name>",
                )
            })?;
            let method = p
                .method
                .clone()
                .unwrap_or_else(|| "get".to_string())
                .trim()
                .to_ascii_uppercase();
            if method != "GET" && method != "PUT" {
                return Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "objectstore presign --method must be GET or PUT",
                ));
            }
            let expires: u64 = match &p.expires {
                Some(raw) => raw.parse().map_err(|_| {
                    ApiError::new(
                        "USAGE_ERROR",
                        ErrorCategory::Validation,
                        "objectstore presign --expires must be an integer number of seconds",
                    )
                })?,
                None => 3600,
            };
            if expires == 0 || expires > 604_800 {
                return Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "objectstore presign --expires must be between 1 and 604800 seconds",
                ));
            }
            let kind = p
                .kind
                .clone()
                .unwrap_or_else(|| "wasm".to_string())
                .trim()
                .to_ascii_lowercase();
            let key = match kind.as_str() {
                "wasm" | "wasm-bundle" | "lmb" => {
                    peer.layout().wasm_bundle_key(&repository, &replica, &name)
                }
                "bundle" | "lore" => peer.layout().bundle_key(&repository, &replica, &name),
                _ => {
                    return Err(ApiError::new(
                        "USAGE_ERROR",
                        ErrorCategory::Validation,
                        "objectstore presign --kind must be wasm or bundle",
                    ))
                }
            }
            .map_err(map_store_error)?;
            let url = peer
                .client()
                .presign_object_url(&method, &key, expires)
                .map_err(map_store_error)?;
            Ok(format!(
                "{{\"method\":\"{}\",\"kind\":\"{}\",\"repo_id\":\"{}\",\"replica\":\"{}\",\"name\":\"{}\",\"key\":\"{}\",\"expires_in\":{},\"url\":\"{}\"}}",
                escape(&method),
                escape(&kind),
                escape(&repository),
                escape(&replica),
                escape(&name),
                escape(&key),
                expires,
                escape(&url)
            ))
        }
        _ => Err(ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "objectstore requires a subcommand: push, list, pull or presign",
        )),
    }
}

fn verify_bundle(path: &Path) -> Result<bool, ApiError> {
    let reader = BundleReader::open(path, BundleLimits::default()).map_err(|e| {
        ApiError::new(
            "BUNDLE_ERROR",
            ErrorCategory::Validation,
            redact_secrets(&e.to_string()),
        )
    })?;
    reader.verify_all().map_err(|e| {
        ApiError::new(
            "BUNDLE_ERROR",
            ErrorCategory::Validation,
            redact_secrets(&e.to_string()),
        )
    })?;
    Ok(true)
}
