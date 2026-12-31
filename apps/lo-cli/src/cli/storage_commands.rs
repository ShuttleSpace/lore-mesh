use crate::cli::support::*;
use lo_api::{ApiError, ErrorCategory};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct Measure {
    files: u64,
    bytes: u64,
}

struct StateMeasure {
    measure: Measure,
    db_path: PathBuf,
    scope: &'static str,
    included_in_total: bool,
    note: &'static str,
}

fn io_error(action: &str, path: &Path, error: std::io::Error) -> ApiError {
    ApiError::new(
        "STORAGE_IO",
        ErrorCategory::Unavailable,
        format!("{action} {}: {error}", path.display()),
    )
}

fn walk_directory(
    directory: &Path,
    at_root: bool,
    exclude_top: Option<&str>,
    measure: &mut Measure,
) -> Result<(), ApiError> {
    let entries = fs::read_dir(directory).map_err(|error| io_error("read directory", directory, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| io_error("read directory entry", directory, error))?;
        let name = entry.file_name();
        if at_root && exclude_top == name.to_str() {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|error| io_error("inspect", &path, error))?;
        if metadata.file_type().is_dir() {
            walk_directory(&path, false, None, measure)?;
        } else {
            measure.files = measure.files.saturating_add(1);
            measure.bytes = measure.bytes.saturating_add(metadata.len());
        }
    }
    Ok(())
}

fn measure_directory(
    directory: &Path,
    exclude_top: Option<&str>,
) -> Result<(Measure, bool), ApiError> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            let mut measure = Measure::default();
            walk_directory(directory, true, exclude_top, &mut measure)?;
            Ok((measure, true))
        }
        Ok(_) => Err(ApiError::new(
            "INVALID_REPOSITORY",
            ErrorCategory::Validation,
            format!("{} is not a directory", directory.display()),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok((Measure::default(), false))
        }
        Err(error) => Err(io_error("inspect", directory, error)),
    }
}

fn sqlite_sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn measure_sqlite_files(db: &Path) -> Result<Measure, ApiError> {
    let mut measure = Measure::default();
    for path in [db.to_path_buf(), sqlite_sidecar(db, "-wal"), sqlite_sidecar(db, "-shm")] {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.file_type().is_dir() => {
                measure.files = measure.files.saturating_add(1);
                measure.bytes = measure.bytes.saturating_add(metadata.len());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error("inspect", &path, error)),
        }
    }
    Ok(measure)
}

fn measure_control_state(p: &Parsed, repo: &Path) -> Result<StateMeasure, ApiError> {
    let db_path = default_db_for(p, repo);
    let explicit_db = p.db.is_some()
        || env::var("LO_STATE_DB")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
    if explicit_db {
        return Ok(StateMeasure {
            measure: measure_sqlite_files(&db_path)?,
            db_path,
            scope: "custom",
            included_in_total: true,
            note: "explicit state database files supplied with --db or LO_STATE_DB",
        });
    }
    let shared_state_dir = env::var("LO_STATE_DIR")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    if shared_state_dir {
        return Ok(StateMeasure {
            measure: measure_sqlite_files(&db_path)?,
            db_path,
            scope: "shared",
            included_in_total: false,
            note: "LO_STATE_DIR is shared by repositories; its database bytes cannot be attributed to one repository",
        });
    }
    let state_dir = repo_state_dir(repo);
    let (measure, _) = measure_directory(&state_dir, None)?;
    Ok(StateMeasure {
        measure,
        db_path,
        scope: "repository",
        included_in_total: true,
        note: "per-repository Lo state directory including control database and cache",
    })
}

fn measure_json(measure: &Measure) -> String {
    format!(
        "{{\"files\":{},\"bytes\":{}}}",
        measure.files, measure.bytes
    )
}

pub(crate) fn storage_cmd(p: &Parsed) -> Result<String, ApiError> {
    let repo_arg = p
        .args
        .first()
        .map(|value| path_from_arg(value))
        .unwrap_or_else(|| default_repo(p));
    let metadata = fs::metadata(&repo_arg).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ApiError::new(
                "REPOSITORY_NOT_FOUND",
                ErrorCategory::Validation,
                format!("repository path does not exist: {}", repo_arg.display()),
            )
        } else {
            io_error("inspect repository", &repo_arg, error)
        }
    })?;
    if !metadata.is_dir() {
        return Err(ApiError::new(
            "INVALID_REPOSITORY",
            ErrorCategory::Validation,
            format!("repository path is not a directory: {}", repo_arg.display()),
        ));
    }
    let lore_dir = repo_arg.join(".lore");
    let (lore, lore_present) = measure_directory(&lore_dir, None)?;
    if !lore_present {
        return Err(ApiError::new(
            "INVALID_REPOSITORY",
            ErrorCategory::Validation,
            format!("{} has no .lore directory", repo_arg.display()),
        ));
    }
    let (worktree, _) = measure_directory(&repo_arg, Some(".lore"))?;
    let repo_id = record_repository_aggregate(p, &repo_arg)?;
    let control = measure_control_state(p, &repo_arg)?;
    let included_state_bytes = if control.included_in_total {
        control.measure.bytes
    } else {
        0
    };
    let local_total_bytes = lore
        .bytes
        .saturating_add(worktree.bytes)
        .saturating_add(included_state_bytes);
    let canonical = fs::canonicalize(&repo_arg).unwrap_or_else(|_| repo_arg.clone());
    let captured_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0);
    let usage_json = format!(
        "{{\"measurement\":\"logical-file-bytes\",\"repo_id\":{},\"path\":{},\"lore\":{{\"present\":true,\"files\":{},\"bytes\":{}}},\"worktree\":{},\"control_state\":{{\"db_path\":{},\"scope\":{},\"files\":{},\"bytes\":{},\"included_in_total\":{},\"note\":{}}},\"local_total_bytes\":{},\"captured_at_ms\":{}}}",
        json_str(repo_id.as_str()),
        json_str(&canonical.display().to_string()),
        lore.files,
        lore.bytes,
        measure_json(&worktree),
        json_str(&control.db_path.display().to_string()),
        json_str(control.scope),
        control.measure.files,
        control.measure.bytes,
        control.included_in_total,
        json_str(control.note),
        local_total_bytes,
        captured_at_ms,
    );
    let aggregate_version = record_repository_storage_usage(p, &repo_arg, &usage_json)?;
    let mut data = usage_json;
    let insert_at = data.len().saturating_sub(1);
    data.insert_str(
        insert_at,
        &format!(
            ",\"metadata\":{{\"kind\":\"repository\",\"property\":\"storage_usage\",\"aggregate_version\":{aggregate_version}}}"
        ),
    );
    Ok(data)
}
