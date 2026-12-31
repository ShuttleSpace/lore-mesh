use crate::SCHEMA_VERSION;
use lo_api::recovery::map_store_error;
use lo_api::workspace::ScanReport;
use lo_api::{escape, redact_secrets, ApiError, ErrorCategory, LocalVcs};
use lo_domain::{Branch, BranchId, BranchState, RepoId, Repository, RevisionId, TaskState};
use lo_lore_adapter::{default_lore_binary, CapiLorePort, CliLoreAdapter, LorePort, ProgressEvent};
use lo_state_store::hash_request;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lang {
    En,
    Zh,
}

impl Lang {
    pub(crate) fn zh(self) -> bool {
        self == Lang::Zh
    }
    pub(crate) fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh",
        }
    }
}

pub(crate) fn lang_from_code(code: &str) -> Lang {
    let code = code.trim().to_ascii_lowercase();
    if code == "zh" || code.starts_with("zh-") || code.starts_with("zh_") {
        Lang::Zh
    } else {
        Lang::En
    }
}

pub(crate) fn detect_lang() -> Lang {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let requested = if args[i] == "--lang" {
            i += 1;
            args.get(i).cloned()
        } else {
            args[i].strip_prefix("--lang=").map(str::to_string)
        };
        if let Some(v) = requested {
            let v = v.trim().to_ascii_lowercase();
            if v != "auto" {
                return lang_from_code(&v);
            }
            break;
        }
        i += 1;
    }
    for key in ["LO_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = env::var(key) {
            let v = v.trim().to_ascii_lowercase();
            if !v.is_empty() && v != "auto" {
                return lang_from_code(&v);
            }
        }
    }
    Lang::En
}

pub(crate) fn validate_lang(v: &str) -> Result<(), String> {
    let v = v.trim().to_ascii_lowercase();
    if v == "auto"
        || v == "en"
        || v.starts_with("en-")
        || v.starts_with("en_")
        || v == "zh"
        || v.starts_with("zh-")
        || v.starts_with("zh_")
    {
        Ok(())
    } else {
        Err(format!(
            "unsupported language: {v} (expected auto, en or zh)"
        ))
    }
}

pub(crate) struct Parsed {
    pub(crate) json: bool,
    pub(crate) jsonl: bool,
    pub(crate) non_interactive: bool,
    pub(crate) confirm: bool,
    pub(crate) dry_run: bool,
    pub(crate) offline: bool,
    pub(crate) scan: bool,
    pub(crate) full: bool,
    pub(crate) guarded: bool,
    pub(crate) force: bool,
    pub(crate) repo: Option<String>,
    pub(crate) db: Option<String>,
    pub(crate) operation: Option<String>,
    pub(crate) observed: Option<String>,
    pub(crate) result: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) backup: Option<String>,
    pub(crate) data_dir: Option<String>,
    pub(crate) listen: Option<String>,
    pub(crate) config: Option<String>,
    pub(crate) follow: bool,
    pub(crate) foreground: bool,
    pub(crate) background: bool,
    pub(crate) input: Option<String>,
    pub(crate) output: Option<String>,
    pub(crate) bundle_id: Option<String>,
    pub(crate) objects: Vec<String>,
    pub(crate) expected_head: Option<String>,
    pub(crate) new_head: Option<String>,
    pub(crate) target: Option<String>,
    pub(crate) endpoint: Option<String>,
    pub(crate) region: Option<String>,
    pub(crate) provider: Option<String>,
    pub(crate) replica: Option<String>,
    pub(crate) repo_id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) method: Option<String>,
    pub(crate) expires: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) path_style: Option<bool>,
    pub(crate) command: String,
    pub(crate) args: Vec<String>,
}

pub(crate) fn parse_args() -> Result<Parsed, String> {
    parse_tokens(env::args().skip(1))
}

pub(crate) fn parse_tokens<I>(iter: I) -> Result<Parsed, String>
where
    I: IntoIterator<Item = String>,
{
    let mut p = Parsed {
        json: false,
        jsonl: false,
        non_interactive: false,
        confirm: false,
        dry_run: false,
        offline: false,
        scan: false,
        full: false,
        guarded: false,
        force: false,
        repo: None,
        db: None,
        operation: None,
        observed: None,
        result: None,
        description: None,
        branch: None,
        backup: None,
        data_dir: None,
        listen: None,
        config: None,
        follow: false,
        foreground: false,
        background: false,
        input: None,
        output: None,
        bundle_id: None,
        objects: Vec::new(),
        expected_head: None,
        new_head: None,
        target: None,
        endpoint: None,
        region: None,
        provider: None,
        replica: None,
        repo_id: None,
        name: None,
        method: None,
        expires: None,
        kind: None,
        path_style: None,
        command: String::new(),
        args: Vec::new(),
    };
    let mut positional = Vec::new();
    let mut iter = iter.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => p.json = true,
            "--jsonl" => {
                p.json = true;
                p.jsonl = true;
            }
            "--non-interactive" => p.non_interactive = true,
            "--yes" | "--confirm" => p.confirm = true,
            "--dry-run" => p.dry_run = true,
            "--scan" => p.scan = true,
            "--full" => p.full = true,
            "--guarded" => p.guarded = true,
            "--force" => p.force = true,
            "--offline" => p.offline = true,
            "--repo" => p.repo = Some(iter.next().ok_or("--repo requires a path")?),
            "--db" => p.db = Some(iter.next().ok_or("--db requires a path")?),
            "--operation" => p.operation = Some(iter.next().ok_or("--operation requires an id")?),
            "--observed" => {
                p.observed = Some(
                    iter.next()
                        .ok_or("--observed requires completed|failed|unknown")?,
                )
            }
            "--result" => p.result = Some(iter.next().ok_or("--result requires a value")?),
            "--description" => {
                p.description = Some(iter.next().ok_or("--description requires a value")?)
            }
            "--branch" => p.branch = Some(iter.next().ok_or("--branch requires a name")?),
            "--backup" => p.backup = Some(iter.next().ok_or("--backup requires a path")?),
            "--data-dir" => p.data_dir = Some(iter.next().ok_or("--data-dir requires a path")?),
            "--listen" => p.listen = Some(iter.next().ok_or("--listen requires HOST:PORT")?),
            "--config" => p.config = Some(iter.next().ok_or("--config requires a path")?),
            "--follow" => p.follow = true,
            "--foreground" => p.foreground = true,
            "--background" => p.background = true,
            "--input" => p.input = Some(iter.next().ok_or("--input requires a path")?),
            "--output" => p.output = Some(iter.next().ok_or("--output requires a path")?),
            "--bundle-id" => p.bundle_id = Some(iter.next().ok_or("--bundle-id requires an id")?),
            "--object" => p
                .objects
                .push(iter.next().ok_or("--object requires ID=PATH")?),
            "--expected-head" => {
                p.expected_head = Some(iter.next().ok_or("--expected-head requires a revision")?)
            }
            "--new-head" => p.new_head = Some(iter.next().ok_or("--new-head requires a revision")?),
            "--target" => p.target = Some(iter.next().ok_or("--target requires a URL")?),
            "--endpoint" => p.endpoint = Some(iter.next().ok_or("--endpoint requires a URL")?),
            "--region" => p.region = Some(iter.next().ok_or("--region requires a name")?),
            "--provider" => p.provider = Some(iter.next().ok_or("--provider requires a name")?),
            "--replica" => p.replica = Some(iter.next().ok_or("--replica requires an id")?),
            "--repo-id" => p.repo_id = Some(iter.next().ok_or("--repo-id requires an id")?),
            "--name" => p.name = Some(iter.next().ok_or("--name requires a value")?),
            "--method" => p.method = Some(iter.next().ok_or("--method requires GET or PUT")?),
            "--expires" => {
                p.expires = Some(iter.next().ok_or("--expires requires a number of seconds")?)
            }
            "--kind" => p.kind = Some(iter.next().ok_or("--kind requires wasm or bundle")?),
            "--path-style" => p.path_style = Some(true),
            "--virtual-host" => p.path_style = Some(false),
            "--lang" => {
                let value = iter.next().ok_or("--lang requires auto|en|zh")?;
                validate_lang(&value)?;
            }
            _ if arg.starts_with("--lang=") => validate_lang(&arg[7..])?,
            "-h" | "--help" => {
                let mut parts = positional.clone();
                if parts.first().map(|s| s == "help").unwrap_or(false) {
                    parts.remove(0);
                }
                return Err(format!("help:{}", parts.join(" ")));
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option: {arg}")),
            _ => positional.push(arg),
        }
    }
    if positional.is_empty() {
        return Err("help:".to_string());
    }
    p.command = positional.remove(0);
    p.args = positional;
    Ok(p)
}

pub(crate) fn envelope(ok: bool, command: &str, data: String, error: Option<&ApiError>) -> String {
    let error_json = match error {
        Some(e) => {
            let mut clean = e.clone();
            clean.message = redact_secrets(&clean.message);
            clean.to_json()
        }
        None => "null".to_string(),
    };
    let data_json = if data.is_empty() {
        "null".to_string()
    } else {
        data
    };
    format!(
        "{{\"schema_version\":\"{SCHEMA_VERSION}\",\"ok\":{ok},\"command\":\"{}\",\"data\":{data_json},\"error\":{error_json}}}",
        escape(command)
    )
}

pub(crate) fn task_status_data(state: TaskState) -> String {
    format!(
        "{{\"state\":\"{}\",\"terminal\":{},\"must_query_before_retry\":{}}}",
        state.as_str(),
        state.is_terminal(),
        state.must_query_before_retry()
    )
}

pub(crate) fn json_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let rest = json.split_once(&needle)?.1;
    if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"').map(|(value, _)| value)
    } else {
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        Some(&rest[..end])
    }
}

pub(crate) fn local_branch_id(repo_id: &RepoId, name: &str) -> Result<BranchId, ApiError> {
    let safe_id: String = format!("{}-{name}", repo_id.as_str())
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '@') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    BranchId::parse(safe_id)
        .map_err(|e| ApiError::new("BRANCH_STATE", ErrorCategory::Internal, e.to_string()))
}

pub(crate) fn record_branch_aggregate(
    p: &Parsed,
    name: &str,
    target: BranchState,
) -> Result<(), ApiError> {
    let repo_id = record_repository_aggregate(p, &default_repo(p))?;
    let repo_key = repo_id.as_str().to_string();
    let branch_id = local_branch_id(&repo_id, name)?;
    let key = format!("{repo_key}/{name}");
    let mut store = crate::cli::operation_commands::open_store(p)?;
    let existing = store
        .get_aggregate("branch", &key)
        .map_err(map_store_error)?;
    let mut expected = 0u64;
    let mut branch = Branch::new(branch_id, repo_id, name)
        .map_err(|e| ApiError::new("BRANCH_STATE", ErrorCategory::Internal, e.to_string()))?;
    if let Some(rec) = existing {
        expected = rec.version;
        let state = json_field(&rec.state_json, "state")
            .and_then(BranchState::parse)
            .ok_or_else(|| {
                ApiError::new(
                    "BRANCH_STATE",
                    ErrorCategory::Internal,
                    "stored branch aggregate has invalid state",
                )
            })?;
        branch.state = state;
        branch.generation = json_field(&rec.state_json, "generation")
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| {
                ApiError::new(
                    "BRANCH_STATE",
                    ErrorCategory::Internal,
                    "stored branch aggregate has invalid generation",
                )
            })?;
        branch.head = match json_field(&rec.state_json, "head") {
            Some("null") | None => None,
            Some(head) => Some(RevisionId::parse(head).map_err(|e| {
                ApiError::new("BRANCH_STATE", ErrorCategory::Internal, e.to_string())
            })?),
        };
    }
    if branch.state == target && expected > 0 {
        return Ok(());
    }
    if branch.state != target {
        branch
            .apply_if(branch.generation, target)
            .map_err(|e| ApiError::new("BRANCH_STATE", ErrorCategory::Conflict, e.to_string()))?;
    }
    let head = match &branch.head {
        Some(h) => json_str(h.as_str()),
        None => "null".to_string(),
    };
    let json = format!(
        "{{\"branch_id\":{},\"repository_id\":{},\"name\":{},\"state\":{},\"generation\":{},\"head\":{}}}",
        json_str(&format!("{repo_key}:{name}")),
        json_str(&repo_key),
        json_str(name),
        json_str(target.as_str()),
        branch.generation,
        head,
    );
    store
        .save_aggregate("branch", &key, expected, &json)
        .map_err(map_store_error)?;
    Ok(())
}

pub(crate) fn json_str(s: &str) -> String {
    format!("\"{}\"", escape(s))
}

pub(crate) fn emit_progress(p: &Parsed, op: &str, e: &ProgressEvent) {
    if p.jsonl {
        eprintln!(
            "{{\"type\":\"progress\",\"operation\":\"{}\",\"phase\":\"{}\",\"detail\":\"{}\"}}",
            escape(op),
            escape(&e.phase),
            escape(&e.detail)
        );
    }
}

pub(crate) fn default_repo(p: &Parsed) -> PathBuf {
    p.repo
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub(crate) fn repo_state_dir(repo: &Path) -> PathBuf {
    if let Ok(dir) = env::var("LO_STATE_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let canonical = fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
    let key = hash_request(canonical.to_string_lossy().as_bytes());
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
    base.join("lo").join(&key[..16])
}

pub(crate) fn default_db_for(p: &Parsed, repo: &Path) -> PathBuf {
    if let Some(db) = &p.db {
        return PathBuf::from(db);
    }
    if let Ok(db) = env::var("LO_STATE_DB") {
        if !db.trim().is_empty() {
            return PathBuf::from(db);
        }
    }
    repo_state_dir(repo).join("state.sqlite")
}

pub(crate) fn default_db(p: &Parsed) -> PathBuf {
    default_db_for(p, &default_repo(p))
}

pub(crate) fn local_repo_id(repo: &Path) -> Result<RepoId, ApiError> {
    let canonical = fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
    let hash = hash_request(canonical.to_string_lossy().as_bytes());
    RepoId::parse(format!("local-{}", &hash[..24]))
        .map_err(|e| ApiError::new("REPOSITORY_STATE", ErrorCategory::Internal, e.to_string()))
}

pub(crate) fn record_repository_aggregate(p: &Parsed, repo: &Path) -> Result<RepoId, ApiError> {
    let repo_id = local_repo_id(repo)?;
    let key = repo_id.as_str().to_string();
    let mut store = crate::cli::operation_commands::open_store_at(p, repo)?;
    if store
        .get_aggregate("repository", &key)
        .map_err(map_store_error)?
        .is_some()
    {
        return Ok(repo_id);
    }
    let name = repo
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("local-repository")
        .chars()
        .take(200)
        .collect::<String>();
    let dom = Repository::new(repo_id.clone(), name)
        .map_err(|e| ApiError::new("REPOSITORY_STATE", ErrorCategory::Internal, e.to_string()))?;
    let json = format!(
        "{{\"repo_id\":{},\"name\":{},\"state\":\"{}\",\"generation\":{},\"origin\":\"NATIVE\"}}",
        json_str(dom.id.as_str()),
        json_str(&dom.name),
        dom.state.as_str(),
        dom.generation,
    );
    store
        .save_aggregate("repository", &key, 0, &json)
        .map_err(map_store_error)?;
    Ok(repo_id)
}

fn upsert_top_level_json_field(
    json: &str,
    key: &str,
    value_json: &str,
) -> Result<String, ApiError> {
    let chars: Vec<char> = json.trim().chars().collect();
    if chars.first() != Some(&'{') || chars.last() != Some(&'}') {
        return Err(ApiError::new(
            "REPOSITORY_STATE",
            ErrorCategory::Internal,
            "stored repository aggregate is not a JSON object",
        ));
    }
    let mut position = 1usize;
    let end_object = chars.len() - 1;
    let mut members = Vec::new();
    while position < end_object {
        while position < end_object && chars[position].is_whitespace() {
            position += 1;
        }
        if position >= end_object {
            break;
        }
        let start = position;
        if chars[position] != '"' {
            return Err(ApiError::new(
                "REPOSITORY_STATE",
                ErrorCategory::Internal,
                "stored repository aggregate contains an invalid field name",
            ));
        }
        position += 1;
        let mut escaped = false;
        while position < chars.len() {
            let current = chars[position];
            position += 1;
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == '"' {
                break;
            }
        }
        let raw_key: String = chars[start + 1..position - 1].iter().collect();
        while position < chars.len() && chars[position].is_whitespace() {
            position += 1;
        }
        if chars.get(position) != Some(&':') {
            return Err(ApiError::new(
                "REPOSITORY_STATE",
                ErrorCategory::Internal,
                "stored repository aggregate field is missing ':'",
            ));
        }
        position += 1;
        while position < chars.len() && chars[position].is_whitespace() {
            position += 1;
        }
        let mut depth = 0usize;
        let mut in_string = false;
        let mut in_escape = false;
        while position < chars.len() {
            let current = chars[position];
            if in_string {
                if in_escape {
                    in_escape = false;
                } else if current == '\\' {
                    in_escape = true;
                } else if current == '"' {
                    in_string = false;
                }
                position += 1;
                continue;
            }
            match current {
                '"' => {
                    in_string = true;
                    position += 1;
                }
                '{' | '[' => {
                    depth += 1;
                    position += 1;
                }
                '}' | ']' if depth == 0 => break,
                '}' | ']' => {
                    depth -= 1;
                    position += 1;
                }
                ',' if depth == 0 => break,
                _ => position += 1,
            }
        }
        let mut member_end = position;
        while member_end > start && chars[member_end - 1].is_whitespace() {
            member_end -= 1;
        }
        if raw_key != key {
            members.push(chars[start..member_end].iter().collect::<String>());
        }
        while position < chars.len() && chars[position].is_whitespace() {
            position += 1;
        }
        if chars.get(position) == Some(&',') {
            position += 1;
            continue;
        }
        break;
    }
    members.push(format!("\"{}\":{value_json}", escape(key)));
    Ok(format!("{{{}}}", members.join(",")))
}

pub(crate) fn record_repository_storage_usage(
    p: &Parsed,
    repo: &Path,
    usage_json: &str,
) -> Result<u64, ApiError> {
    let repo_id = record_repository_aggregate(p, repo)?;
    let key = repo_id.as_str();
    let mut store = crate::cli::operation_commands::open_store_at(p, repo)?;
    let record = store
        .get_aggregate("repository", key)
        .map_err(map_store_error)?
        .ok_or_else(|| {
            ApiError::new(
                "REPOSITORY_STATE",
                ErrorCategory::Internal,
                "repository aggregate was not created",
            )
        })?;
    let merged = upsert_top_level_json_field(&record.state_json, "storage_usage", usage_json)?;
    store
        .save_aggregate("repository", key, record.version, &merged)
        .map_err(map_store_error)
}

pub(crate) fn index_cache_path(repo: &Path) -> PathBuf {
    repo_state_dir(repo).join("cache/workspace-index.txt")
}

pub(crate) fn make_vcs(offline: bool) -> LocalVcs {
    let cli = CliLoreAdapter::new(default_lore_binary()).with_offline(offline);
    let use_capi = std::env::var("LO_LORE_BACKEND")
        .map(|v| v.eq_ignore_ascii_case("capi"))
        .unwrap_or(false);
    let adapter: Arc<dyn LorePort> = if use_capi {
        Arc::new(CapiLorePort::new(cli))
    } else {
        Arc::new(cli)
    };
    LocalVcs::new(adapter)
}

pub(crate) fn scan_json(report: &ScanReport) -> String {
    let entries: Vec<String> = report
        .entries
        .iter()
        .map(|e| {
            format!(
                "{{\"path\":\"{}\",\"kind\":\"{}\",\"size\":{},\"modified_ns\":{}}}",
                escape(&e.path),
                e.kind.as_str(),
                e.size,
                e.modified_ns
            )
        })
        .collect();
    let issues: Vec<String> = report
        .issues
        .iter()
        .map(|i| {
            format!(
                "{{\"path\":\"{}\",\"kind\":\"{}\",\"message\":\"{}\"}}",
                escape(&i.path),
                format!("{:?}", i.kind),
                escape(&i.message)
            )
        })
        .collect();
    format!(
        "{{\"generation\":{},\"full_scan\":{},\"persisted\":{},\"storage_degraded\":{},\"rebuilt\":{},\"entries\":[{}],\"issues\":[{}]}}",
        report.generation, report.full_scan, report.persisted, report.storage_degraded, report.rebuilt,
        entries.join(","), issues.join(",")
    )
}

pub(crate) fn vcs_data(stdout: &str, stderr: &str, exit_code: i32) -> String {
    format!(
        "{{\"stdout\":\"{}\",\"stderr\":\"{}\",\"exit_code\":{}}}",
        escape(stdout),
        escape(stderr),
        exit_code
    )
}

pub(crate) fn path_from_arg(s: &str) -> PathBuf {
    PathBuf::from(s)
}

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}
