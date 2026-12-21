use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lo_api::recovery::{acquire_layer_lock, map_store_error, reconcile_operation, RecoveryReport};
use lo_api::workspace::{PathIssueKind, ScanReport, WorkspaceIndex};
use lo_api::{escape, exit_code_for_error, redact_secrets, ApiError, ErrorCategory, LocalVcs};
use lo_bundle::{
    BundleImporter, BundleLimits, BundleManifest, BundleObject, BundleReader, BundleRevision,
    BundleWriter, ManifestObject, RefUpdate,
};
use lo_domain::TaskState;
use lo_lore_adapter::{default_lore_binary, CancelToken, CliLoreAdapter, LorePort, ProgressEvent};
use lo_state_store::{hash_request, ProbeOutcome, Store};

const SCHEMA_VERSION: &str = "1.0";
const CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    En,
    Zh,
}

impl Lang {
    fn zh(self) -> bool {
        self == Lang::Zh
    }
    fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh",
        }
    }
}

fn lang_from_code(code: &str) -> Lang {
    let code = code.trim().to_ascii_lowercase();
    if code == "zh" || code.starts_with("zh-") || code.starts_with("zh_") {
        Lang::Zh
    } else {
        Lang::En
    }
}

fn detect_lang() -> Lang {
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

fn validate_lang(v: &str) -> Result<(), String> {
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

struct Parsed {
    json: bool,
    jsonl: bool,
    non_interactive: bool,
    confirm: bool,
    dry_run: bool,
    scan: bool,
    full: bool,
    guarded: bool,
    force: bool,
    repo: Option<String>,
    db: Option<String>,
    operation: Option<String>,
    observed: Option<String>,
    result: Option<String>,
    description: Option<String>,
    branch: Option<String>,
    backup: Option<String>,
    data_dir: Option<String>,
    listen: Option<String>,
    config: Option<String>,
    follow: bool,
    foreground: bool,
    input: Option<String>,
    output: Option<String>,
    bundle_id: Option<String>,
    objects: Vec<String>,
    expected_head: Option<String>,
    new_head: Option<String>,
    command: String,
    args: Vec<String>,
}

fn parse_args() -> Result<Parsed, String> {
    let mut p = Parsed {
        json: false,
        jsonl: false,
        non_interactive: false,
        confirm: false,
        dry_run: false,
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
        input: None,
        output: None,
        bundle_id: None,
        objects: Vec::new(),
        expected_head: None,
        new_head: None,
        command: String::new(),
        args: Vec::new(),
    };
    let mut positional = Vec::new();
    let mut iter = env::args().skip(1);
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
            "--offline" => {}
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

fn envelope(ok: bool, command: &str, data: String, error: Option<&ApiError>) -> String {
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

fn task_status_data(state: TaskState) -> String {
    format!(
        "{{\"state\":\"{}\",\"terminal\":{},\"must_query_before_retry\":{}}}",
        state.as_str(),
        state.is_terminal(),
        state.must_query_before_retry()
    )
}

#[derive(Clone, Copy)]
enum HelpGroup {
    Start,
    Change,
    History,
    Collaborate,
    Inspect,
    Server,
}

struct HelpCommand {
    name: &'static str,
    group: HelpGroup,
    en: &'static str,
    zh: &'static str,
    usage: &'static str,
}

const HELP_COMMANDS: &[HelpCommand] = &[
    HelpCommand {
        name: "init",
        group: HelpGroup::Start,
        en: "Create a local Lo repository (or initialize from a remote URL)",
        zh: "创建一个本地 Lo 仓库（或从远端 URL 初始化）",
        usage: "lo init [path] [--description <text>]",
    },
    HelpCommand {
        name: "open",
        group: HelpGroup::Start,
        en: "Open an existing repository",
        zh: "打开现有仓库",
        usage: "lo open [path]",
    },
    HelpCommand {
        name: "clone",
        group: HelpGroup::Start,
        en: "Clone a repository into a new directory",
        zh: "将仓库克隆到新目录",
        usage: "lo clone <url> <path> [--branch <name>]",
    },
    HelpCommand {
        name: "status",
        group: HelpGroup::Change,
        en: "Show working tree and repository status",
        zh: "显示工作区与仓库状态",
        usage: "lo status [path] [--scan]",
    },
    HelpCommand {
        name: "scan",
        group: HelpGroup::Change,
        en: "Scan the working tree and refresh the index",
        zh: "扫描工作树并刷新索引",
        usage: "lo scan [path] [--full]",
    },
    HelpCommand {
        name: "add",
        group: HelpGroup::Change,
        en: "Add file contents to the index",
        zh: "将文件内容添加到索引",
        usage: "lo add [path...]",
    },
    HelpCommand {
        name: "stage",
        group: HelpGroup::Change,
        en: "Alias for add",
        zh: "add 的别名",
        usage: "lo stage [path...]",
    },
    HelpCommand {
        name: "commit",
        group: HelpGroup::Change,
        en: "Record staged changes to the repository",
        zh: "将暂存更改记录到仓库",
        usage: "lo commit <message> [--guarded] [--operation <id>]",
    },
    HelpCommand {
        name: "diff",
        group: HelpGroup::Change,
        en: "Show changes in the working tree",
        zh: "显示工作区中的更改",
        usage: "lo diff",
    },
    HelpCommand {
        name: "log",
        group: HelpGroup::History,
        en: "Show recent revision history",
        zh: "显示最近修订历史",
        usage: "lo log",
    },
    HelpCommand {
        name: "show",
        group: HelpGroup::History,
        en: "Show a file at a revision",
        zh: "显示某个修订中的文件内容",
        usage: "lo show <revision> <file>",
    },
    HelpCommand {
        name: "branch",
        group: HelpGroup::History,
        en: "List, create, switch, archive, rename, copy or delete branches",
        zh: "列出、创建、切换、归档、重命名、复制或删除分支",
        usage: "lo branch <command> [args...]",
    },
    HelpCommand {
        name: "merge",
        group: HelpGroup::History,
        en: "Merge another revision into the current branch",
        zh: "将另一个修订合并到当前分支",
        usage: "lo merge <revision>",
    },
    HelpCommand {
        name: "rebase",
        group: HelpGroup::History,
        en: "Reapply commits on top of another revision",
        zh: "在另一个修订之上重新应用提交",
        usage: "lo rebase <revision>",
    },
    HelpCommand {
        name: "cherry-pick",
        group: HelpGroup::History,
        en: "Apply a revision on top of the current branch",
        zh: "将某个修订应用到当前分支之上",
        usage: "lo cherry-pick <revision>",
    },
    HelpCommand {
        name: "revert",
        group: HelpGroup::History,
        en: "Create a new revision that undoes an earlier one",
        zh: "创建一个撤销此前修订的新修订",
        usage: "lo revert <revision>",
    },
    HelpCommand {
        name: "push",
        group: HelpGroup::Collaborate,
        en: "Upload local revisions to the remote",
        zh: "将本地修订上传到远端",
        usage: "lo push",
    },
    HelpCommand {
        name: "sync",
        group: HelpGroup::Collaborate,
        en: "Synchronize local and remote revisions",
        zh: "同步本地与远端修订",
        usage: "lo sync",
    },
    HelpCommand {
        name: "verify",
        group: HelpGroup::Collaborate,
        en: "Verify repository integrity",
        zh: "校验仓库完整性",
        usage: "lo verify",
    },
    HelpCommand {
        name: "fragment",
        group: HelpGroup::Collaborate,
        en: "Query metadata for a fragment",
        zh: "查询 fragment 元数据",
        usage: "lo fragment <command> [args...]",
    },
    HelpCommand {
        name: "version",
        group: HelpGroup::Inspect,
        en: "Show CLI and contract versions",
        zh: "显示 CLI 与契约版本",
        usage: "lo version",
    },
    HelpCommand {
        name: "doctor",
        group: HelpGroup::Inspect,
        en: "Check the local environment and dependencies",
        zh: "检查本地环境与依赖",
        usage: "lo doctor",
    },
    HelpCommand {
        name: "task-status",
        group: HelpGroup::Inspect,
        en: "Show the state of a task or operation",
        zh: "显示任务或操作状态",
        usage: "lo task-status <state>",
    },
    HelpCommand {
        name: "capabilities",
        group: HelpGroup::Inspect,
        en: "Show supported VCS capabilities",
        zh: "显示支持的 VCS 能力",
        usage: "lo capabilities",
    },
    HelpCommand {
        name: "operation",
        group: HelpGroup::Inspect,
        en: "Query, cancel or resume operations",
        zh: "查询、取消或恢复操作",
        usage: "lo operation <command> [args...]",
    },
    HelpCommand {
        name: "recovery",
        group: HelpGroup::Inspect,
        en: "Reconcile operations, inspect locks or restore a backup",
        zh: "核对操作、查看锁或恢复备份",
        usage: "lo recovery <command> [args...]",
    },
    HelpCommand {
        name: "server",
        group: HelpGroup::Server,
        en: "Manage a local Lo Server",
        zh: "管理本地 Lo Server",
        usage: "lo server <command> [args...]",
    },
    HelpCommand {
        name: "bundle",
        group: HelpGroup::Server,
        en: "Export, inspect, verify, import or clone Lo Bundles",
        zh: "导出、检查、校验、导入或克隆 Lo Bundle",
        usage: "lo bundle <command> [args...]",
    },
];

fn group_title(group: HelpGroup, lang: Lang) -> &'static str {
    match (group, lang) {
        (HelpGroup::Start, Lang::En) => "start a working area",
        (HelpGroup::Start, Lang::Zh) => "开始工作区",
        (HelpGroup::Change, Lang::En) => "work on the current change",
        (HelpGroup::Change, Lang::Zh) => "处理当前更改",
        (HelpGroup::History, Lang::En) => "examine history and branching",
        (HelpGroup::History, Lang::Zh) => "查看历史与分支",
        (HelpGroup::Collaborate, Lang::En) => "collaborate and synchronize",
        (HelpGroup::Collaborate, Lang::Zh) => "协作与同步",
        (HelpGroup::Inspect, Lang::En) => "inspect, recover and operate",
        (HelpGroup::Inspect, Lang::Zh) => "检查、恢复与运维",
        (HelpGroup::Server, Lang::En) => "server and bundles",
        (HelpGroup::Server, Lang::Zh) => "服务器与 Bundle",
    }
}

fn command_desc(cmd: &HelpCommand, lang: Lang) -> &'static str {
    if lang.zh() {
        cmd.zh
    } else {
        cmd.en
    }
}

#[derive(Clone, Copy)]
struct HelpOpt {
    flag: &'static str,
    en: &'static str,
    zh: &'static str,
}

#[derive(Clone, Copy)]
struct HelpNode {
    name: &'static str,
    group_en: &'static str,
    group_zh: &'static str,
    en: &'static str,
    zh: &'static str,
    usage: &'static str,
    options: &'static [&'static [HelpOpt]],
    children: &'static [HelpNode],
}

const OPT_REPO: &[HelpOpt] = &[HelpOpt {
    flag: "--repo <path>",
    en: "Repository path (default: current directory)",
    zh: "仓库路径（默认当前目录）",
}];
const OPT_DB: &[HelpOpt] = &[HelpOpt {
    flag: "--db <path>",
    en: "State database path",
    zh: "状态数据库路径",
}];
const OPT_DESCRIPTION: &[HelpOpt] = &[HelpOpt {
    flag: "--description <text>",
    en: "Repository description",
    zh: "仓库描述",
}];
const OPT_OFFLINE: &[HelpOpt] = &[HelpOpt {
    flag: "--offline",
    en: "Accepted for compatibility; local initialization is the default",
    zh: "兼容选项；默认即本地初始化",
}];
const OPT_SCAN: &[HelpOpt] = &[HelpOpt {
    flag: "--scan",
    en: "Refresh the workspace index before showing status",
    zh: "显示状态前刷新工作区索引",
}];
const OPT_FULL: &[HelpOpt] = &[HelpOpt {
    flag: "--full",
    en: "Force a full workspace scan",
    zh: "强制执行完整工作区扫描",
}];
const OPT_GUARDED: &[HelpOpt] = &[HelpOpt {
    flag: "--guarded",
    en: "Commit only after a guarded workspace check",
    zh: "在工作区保护检查通过后提交",
}];
const OPT_OPERATION: &[HelpOpt] = &[HelpOpt {
    flag: "--operation <id>",
    en: "Operation identifier",
    zh: "操作 ID",
}];
const OPT_OBSERVED: &[HelpOpt] = &[HelpOpt {
    flag: "--observed <state>",
    en: "Observed outcome: completed, failed or unknown",
    zh: "观察到的结果：completed、failed 或 unknown",
}];
const OPT_RESULT: &[HelpOpt] = &[HelpOpt {
    flag: "--result <json>",
    en: "Recorded result payload (default: {})",
    zh: "记录的结果载荷（默认 {}）",
}];
const OPT_BACKUP: &[HelpOpt] = &[HelpOpt {
    flag: "--backup <path>",
    en: "Backup database path",
    zh: "备份数据库路径",
}];
const OPT_DRY_RUN: &[HelpOpt] = &[HelpOpt {
    flag: "--dry-run",
    en: "Preview the action without mutating state",
    zh: "仅预览，不修改状态",
}];
const OPT_CONFIRM: &[HelpOpt] = &[HelpOpt {
    flag: "--confirm, --yes",
    en: "Confirm the mutating action",
    zh: "确认执行修改操作",
}];
const OPT_BRANCH: &[HelpOpt] = &[HelpOpt {
    flag: "--branch <name>",
    en: "Branch name or ref",
    zh: "分支名或 ref",
}];
const OPT_DATA_DIR: &[HelpOpt] = &[HelpOpt {
    flag: "--data-dir <path>",
    en: "Server data directory",
    zh: "服务器数据目录",
}];
const OPT_LISTEN: &[HelpOpt] = &[HelpOpt {
    flag: "--listen <host:port>",
    en: "Server bind address (default: 127.0.0.1:7443)",
    zh: "服务器监听地址（默认 127.0.0.1:7443）",
}];
const OPT_CONFIG_PATH: &[HelpOpt] = &[HelpOpt {
    flag: "--config <path>",
    en: "Server configuration file",
    zh: "服务器配置文件",
}];
const OPT_FOLLOW: &[HelpOpt] = &[HelpOpt {
    flag: "--follow",
    en: "Follow the log file for new output",
    zh: "持续跟踪日志输出",
}];
const OPT_FOREGROUND: &[HelpOpt] = &[HelpOpt {
    flag: "--foreground",
    en: "Run in the foreground (required for server run)",
    zh: "在前台运行（server run 必填）",
}];
const OPT_INPUT: &[HelpOpt] = &[HelpOpt {
    flag: "--input <file>",
    en: "Input Bundle file",
    zh: "输入 Bundle 文件",
}];
const OPT_OUTPUT: &[HelpOpt] = &[HelpOpt {
    flag: "--output <file>",
    en: "Output Bundle file",
    zh: "输出 Bundle 文件",
}];
const OPT_BUNDLE_ID: &[HelpOpt] = &[HelpOpt {
    flag: "--bundle-id <id>",
    en: "Bundle identifier (default: lo-bundle)",
    zh: "Bundle ID（默认 lo-bundle）",
}];
const OPT_OBJECT: &[HelpOpt] = &[HelpOpt {
    flag: "--object <id=path>",
    en: "Object specification; repeat for multiple objects",
    zh: "对象规格；可重复指定多个对象",
}];
const OPT_EXPECTED_HEAD: &[HelpOpt] = &[HelpOpt {
    flag: "--expected-head <rev>",
    en: "Expected current ref head for compare-and-set",
    zh: "用于 CAS 的期望当前 ref head",
}];
const OPT_NEW_HEAD: &[HelpOpt] = &[HelpOpt {
    flag: "--new-head <rev>",
    en: "New ref head (or export revision id)",
    zh: "新的 ref head（或导出修订 ID）",
}];

const BRANCH_CHILDREN: &[HelpNode] = &[
    HelpNode {
        name: "list",
        group_en: "inspect and create",
        group_zh: "查看与创建",
        en: "List branches",
        zh: "列出分支",
        usage: "lo branch list",
        options: &[OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "create",
        group_en: "inspect and create",
        group_zh: "查看与创建",
        en: "Create a branch",
        zh: "创建分支",
        usage: "lo branch create <name>",
        options: &[OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "switch",
        group_en: "change and clean up",
        group_zh: "修改与清理",
        en: "Switch to a branch",
        zh: "切换到指定分支",
        usage: "lo branch switch <name>",
        options: &[OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "archive",
        group_en: "change and clean up",
        group_zh: "修改与清理",
        en: "Archive a branch",
        zh: "归档分支",
        usage: "lo branch archive <name> [--dry-run|--confirm]",
        options: &[OPT_REPO, OPT_DRY_RUN, OPT_CONFIRM],
        children: &[],
    },
    HelpNode {
        name: "rename",
        group_en: "change and clean up",
        group_zh: "修改与清理",
        en: "Rename a branch",
        zh: "重命名分支",
        usage: "lo branch rename <old> <new>",
        options: &[OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "copy",
        group_en: "change and clean up",
        group_zh: "修改与清理",
        en: "Copy a branch",
        zh: "复制分支",
        usage: "lo branch copy <source> <target>",
        options: &[OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "delete",
        group_en: "change and clean up",
        group_zh: "修改与清理",
        en: "Delete a branch",
        zh: "删除分支",
        usage: "lo branch delete <name>",
        options: &[OPT_REPO],
        children: &[],
    },
];

const FRAGMENT_CHILDREN: &[HelpNode] = &[HelpNode {
    name: "query",
    group_en: "inspect",
    group_zh: "查看",
    en: "Query metadata for a fragment",
    zh: "查询 fragment 元数据",
    usage: "lo fragment query <address>",
    options: &[OPT_REPO],
    children: &[],
}];

const RECOVERY_CHILDREN: &[HelpNode] = &[
    HelpNode { name: "reconcile", group_en: "reconcile and inspect", group_zh: "核对与查看", en: "Reconcile an operation with an observed outcome", zh: "根据观察结果核对操作状态", usage: "lo recovery reconcile --operation <id> --observed <completed|failed|unknown> [--result <json>]", options: &[OPT_DB, OPT_REPO, OPT_OPERATION, OPT_OBSERVED, OPT_RESULT], children: &[] },
    HelpNode { name: "locks", group_en: "reconcile and inspect", group_zh: "核对与查看", en: "Inspect layer locks", zh: "查看分层锁", usage: "lo recovery locks", options: &[OPT_DB, OPT_REPO], children: &[] },
    HelpNode { name: "restore", group_en: "restore", group_zh: "恢复", en: "Restore the state database from a backup", zh: "从备份恢复状态数据库", usage: "lo recovery restore --backup <path> [--dry-run|--confirm]", options: &[OPT_DB, OPT_REPO, OPT_BACKUP, OPT_DRY_RUN, OPT_CONFIRM], children: &[] },
];

const OPERATION_CHILDREN: &[HelpNode] = &[
    HelpNode { name: "query", group_en: "inspect and control", group_zh: "查看与控制", en: "List operations or show one operation", zh: "列出操作或查看单个操作", usage: "lo operation query [--operation <id>]", options: &[OPT_DB, OPT_REPO, OPT_OPERATION], children: &[] },
    HelpNode { name: "status", group_en: "inspect and control", group_zh: "查看与控制", en: "Alias for query", zh: "query 的别名", usage: "lo operation status [--operation <id>]", options: &[OPT_DB, OPT_REPO, OPT_OPERATION], children: &[] },
    HelpNode { name: "cancel", group_en: "inspect and control", group_zh: "查看与控制", en: "Request cancellation of a running operation", zh: "请求取消运行中的操作", usage: "lo operation cancel --operation <id>", options: &[OPT_DB, OPT_REPO, OPT_OPERATION], children: &[] },
    HelpNode { name: "resume", group_en: "resume", group_zh: "恢复", en: "Reconcile and resume an operation", zh: "核对并恢复操作", usage: "lo operation resume --operation <id> --observed <completed|failed|unknown> [--result <json>]", options: &[OPT_DB, OPT_REPO, OPT_OPERATION, OPT_OBSERVED, OPT_RESULT], children: &[] },
];

const SERVER_CONFIG_CHILDREN: &[HelpNode] = &[
    HelpNode {
        name: "validate",
        group_en: "validate and inspect",
        group_zh: "校验与查看",
        en: "Validate the server configuration file",
        zh: "校验服务器配置文件",
        usage: "lo server config validate [--config <path>]",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH],
        children: &[],
    },
    HelpNode {
        name: "show",
        group_en: "validate and inspect",
        group_zh: "校验与查看",
        en: "Show the server configuration file",
        zh: "显示服务器配置文件",
        usage: "lo server config show [--config <path>]",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH],
        children: &[],
    },
];

const SERVER_CHILDREN: &[HelpNode] = &[
    HelpNode {
        name: "init",
        group_en: "setup",
        group_zh: "初始化",
        en: "Initialize server data directory and config",
        zh: "初始化服务器数据目录和配置",
        usage: "lo server init",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        children: &[],
    },
    HelpNode {
        name: "config",
        group_en: "setup",
        group_zh: "初始化",
        en: "Validate or show server configuration",
        zh: "校验或显示服务器配置",
        usage: "lo server config <validate|show> [--config <path>]",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH],
        children: SERVER_CONFIG_CHILDREN,
    },
    HelpNode {
        name: "start",
        group_en: "lifecycle",
        group_zh: "生命周期",
        en: "Start the local Lo Server in the background",
        zh: "在后台启动本地 Lo Server",
        usage: "lo server start",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        children: &[],
    },
    HelpNode {
        name: "status",
        group_en: "lifecycle",
        group_zh: "生命周期",
        en: "Show server process and reachability status",
        zh: "显示服务器进程与可达状态",
        usage: "lo server status",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        children: &[],
    },
    HelpNode {
        name: "stop",
        group_en: "lifecycle",
        group_zh: "生命周期",
        en: "Stop the local Lo Server",
        zh: "停止本地 Lo Server",
        usage: "lo server stop",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        children: &[],
    },
    HelpNode {
        name: "logs",
        group_en: "lifecycle",
        group_zh: "生命周期",
        en: "Show server logs (optionally follow)",
        zh: "显示服务器日志（可跟踪）",
        usage: "lo server logs [--follow]",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN, OPT_FOLLOW],
        children: &[],
    },
    HelpNode {
        name: "doctor",
        group_en: "lifecycle",
        group_zh: "生命周期",
        en: "Check server binary, config, and data directory",
        zh: "检查服务器二进制、配置与数据目录",
        usage: "lo server doctor",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        children: &[],
    },
    HelpNode {
        name: "run",
        group_en: "run",
        group_zh: "运行",
        en: "Run the Lo Server in the foreground",
        zh: "在前台运行 Lo Server",
        usage: "lo server run --foreground",
        options: &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN, OPT_FOREGROUND],
        children: &[],
    },
];

const BUNDLE_CHILDREN: &[HelpNode] = &[
    HelpNode { name: "export", group_en: "create and pack", group_zh: "生成与打包", en: "Export objects into a Bundle file", zh: "将对象导出为 Bundle 文件", usage: "lo bundle export --output <file> --object <id=path> [--bundle-id <id>]", options: &[OPT_OUTPUT, OPT_OBJECT, OPT_BUNDLE_ID, OPT_NEW_HEAD], children: &[] },
    HelpNode { name: "pack", group_en: "create and pack", group_zh: "生成与打包", en: "Alias for export", zh: "export 的别名", usage: "lo bundle pack --output <file> --object <id=path> [--bundle-id <id>]", options: &[OPT_OUTPUT, OPT_OBJECT, OPT_BUNDLE_ID, OPT_NEW_HEAD], children: &[] },
    HelpNode { name: "inspect", group_en: "inspect and import", group_zh: "检查与导入", en: "Inspect Bundle metadata", zh: "查看 Bundle 元数据", usage: "lo bundle inspect --input <file>", options: &[OPT_INPUT], children: &[] },
    HelpNode { name: "verify", group_en: "inspect and import", group_zh: "检查与导入", en: "Verify Bundle integrity", zh: "校验 Bundle 完整性", usage: "lo bundle verify --input <file>", options: &[OPT_INPUT], children: &[] },
    HelpNode { name: "import", group_en: "inspect and import", group_zh: "检查与导入", en: "Import a Bundle into the local repository", zh: "将 Bundle 导入本地仓库", usage: "lo bundle import --input <file> --new-head <revision> [--branch <ref>] [--expected-head <rev>]", options: &[OPT_INPUT, OPT_NEW_HEAD, OPT_BRANCH, OPT_EXPECTED_HEAD, OPT_REPO], children: &[] },
    HelpNode { name: "clone", group_en: "inspect and import", group_zh: "检查与导入", en: "Clone from a Bundle (deferred)", zh: "从 Bundle 克隆（暂缓）", usage: "lo bundle clone", options: &[], children: &[] },
];

fn top_children(name: &str) -> &'static [HelpNode] {
    match name {
        "branch" => BRANCH_CHILDREN,
        "fragment" => FRAGMENT_CHILDREN,
        "recovery" => RECOVERY_CHILDREN,
        "operation" => OPERATION_CHILDREN,
        "server" => SERVER_CHILDREN,
        "bundle" => BUNDLE_CHILDREN,
        _ => &[],
    }
}

fn top_option_sets(name: &str) -> &'static [&'static [HelpOpt]] {
    match name {
        "init" => &[OPT_DESCRIPTION, OPT_REPO, OPT_OFFLINE],
        "open" | "add" | "stage" | "diff" | "log" | "show" | "branch" | "merge" | "rebase"
        | "cherry-pick" | "revert" | "push" | "sync" | "verify" | "fragment" => &[OPT_REPO],
        "clone" => &[OPT_BRANCH],
        "status" => &[OPT_REPO, OPT_SCAN],
        "scan" => &[OPT_REPO, OPT_FULL],
        "commit" => &[OPT_REPO, OPT_DB, OPT_GUARDED, OPT_OPERATION],
        "operation" => &[OPT_DB, OPT_REPO, OPT_OPERATION],
        "recovery" => &[OPT_DB, OPT_REPO],
        "server" => &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        "bundle" => &[OPT_REPO],
        _ => &[],
    }
}

fn global_help_options(lang: Lang) -> [HelpOpt; 4] {
    if lang.zh() {
        [
            HelpOpt {
                flag: "--json, --jsonl",
                en: "",
                zh: "输出 JSON 或 JSONL",
            },
            HelpOpt {
                flag: "--non-interactive",
                en: "",
                zh: "不进行交互；需要确认时直接失败",
            },
            HelpOpt {
                flag: "--lang <auto|en|zh>",
                en: "",
                zh: "选择帮助语言",
            },
            HelpOpt {
                flag: "-h, --help",
                en: "",
                zh: "显示此帮助",
            },
        ]
    } else {
        [
            HelpOpt {
                flag: "--json, --jsonl",
                en: "Emit JSON or JSONL output",
                zh: "",
            },
            HelpOpt {
                flag: "--non-interactive",
                en: "Never prompt; fail if confirmation is required",
                zh: "",
            },
            HelpOpt {
                flag: "--lang <auto|en|zh>",
                en: "Select help language",
                zh: "",
            },
            HelpOpt {
                flag: "-h, --help",
                en: "Show this help",
                zh: "",
            },
        ]
    }
}

fn render_children(out: &mut String, children: &[HelpNode], lang: Lang) {
    out.push('\n');
    out.push_str(if lang.zh() {
        "子命令如下：\n"
    } else {
        "Subcommands are:\n"
    });
    let mut current = "";
    for child in children {
        let group = if lang.zh() {
            child.group_zh
        } else {
            child.group_en
        };
        if group != current {
            out.push('\n');
            out.push_str("  ");
            out.push_str(group);
            out.push('\n');
            current = group;
        }
        out.push_str(&format!(
            "    {:<14} {}\n",
            child.name,
            if lang.zh() { child.zh } else { child.en }
        ));
    }
}

fn render_options(out: &mut String, sets: &[&[HelpOpt]], lang: Lang) {
    out.push('\n');
    out.push_str(if lang.zh() { "选项:\n" } else { "options:\n" });
    for set in sets {
        for opt in *set {
            out.push_str(&format!(
                "  {:<26} {}\n",
                opt.flag,
                if lang.zh() { opt.zh } else { opt.en }
            ));
        }
    }
    for opt in global_help_options(lang) {
        out.push_str(&format!(
            "  {:<26} {}\n",
            opt.flag,
            if lang.zh() { opt.zh } else { opt.en }
        ));
    }
}

fn render_hint(out: &mut String, path: &str, lang: Lang) {
    out.push('\n');
    if lang.zh() {
        out.push_str(&format!(
            "运行 'lo {path} <命令> --help' 或 'lo help {path} <命令>' 查看子命令详情。\n"
        ));
    } else {
        out.push_str(&format!(
            "Run 'lo {path} <command> --help' or 'lo help {path} <command>' for details on a subcommand.\n"
        ));
    }
}

fn render_top_help(cmd: &HelpCommand, lang: Lang) -> String {
    let mut out = format!(
        "{}{}\n\n{}\n",
        usage_prefix(lang),
        cmd.usage,
        command_desc(cmd, lang)
    );
    let children = top_children(cmd.name);
    if !children.is_empty() {
        render_children(&mut out, children, lang);
    }
    render_options(&mut out, top_option_sets(cmd.name), lang);
    if !children.is_empty() {
        render_hint(&mut out, cmd.name, lang);
    }
    out
}

fn render_node_help(node: &HelpNode, path: &str, lang: Lang) -> String {
    let mut out = format!(
        "{}{}\n\n{}\n",
        usage_prefix(lang),
        node.usage,
        if lang.zh() { node.zh } else { node.en }
    );
    if !node.children.is_empty() {
        render_children(&mut out, node.children, lang);
    }
    render_options(&mut out, node.options, lang);
    if !node.children.is_empty() {
        render_hint(&mut out, path, lang);
    }
    out
}

fn usage_prefix(lang: Lang) -> &'static str {
    if lang.zh() {
        "用法: "
    } else {
        "usage: "
    }
}

fn usage(lang: Lang) -> String {
    let mut out = String::new();
    out.push_str(usage_prefix(lang));
    out.push_str(
        "lo [--json|--jsonl] [--non-interactive] [--lang <auto|en|zh>] <command> [<args>]\n\n",
    );
    out.push_str(if lang.zh() {
        "常用 Lo 命令如下：\n"
    } else {
        "These are common Lo commands used in various situations:\n"
    });
    let groups = [
        HelpGroup::Start,
        HelpGroup::Change,
        HelpGroup::History,
        HelpGroup::Collaborate,
        HelpGroup::Inspect,
        HelpGroup::Server,
    ];
    for group in groups {
        out.push('\n');
        out.push_str("  ");
        out.push_str(group_title(group, lang));
        out.push('\n');
        for cmd in HELP_COMMANDS
            .iter()
            .filter(|c| c.group as u8 == group as u8)
        {
            out.push_str(&format!(
                "    {:<14} {}\n",
                cmd.name,
                command_desc(cmd, lang)
            ));
        }
    }
    out.push('\n');
    out.push_str(if lang.zh() { "选项:\n" } else { "options:\n" });
    for opt in global_help_options(lang) {
        out.push_str(&format!(
            "  {:<26} {}\n",
            opt.flag,
            if lang.zh() { opt.zh } else { opt.en }
        ));
    }
    out.push('\n');
    out.push_str(if lang.zh() {
        "运行 'lo help <命令> [<子命令>]' 或 'lo <命令> [<子命令>] --help' 查看命令详情。\n"
    } else {
        "Run 'lo help <command> [<subcommand>]' or 'lo <command> [<subcommand>] --help' for details on a command.\n"
    });
    out
}

fn help_text(topic: Option<&str>, lang: Lang) -> Result<String, String> {
    let topic = topic.unwrap_or("").trim();
    if topic.is_empty() {
        return Ok(usage(lang));
    }
    let mut parts = topic.split_whitespace();
    let name = parts.next().unwrap_or("");
    let Some(top) = HELP_COMMANDS.iter().find(|c| c.name == name) else {
        return Err(if lang.zh() {
            format!("未知命令: {topic}")
        } else {
            format!("unknown command: {topic}")
        });
    };
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return Ok(render_top_help(top, lang));
    }
    let mut children = top_children(top.name);
    let mut path = top.name.to_string();
    let mut node: Option<&HelpNode> = None;
    for (i, part) in rest.iter().enumerate() {
        let Some(found) = children.iter().find(|n| n.name == *part) else {
            return Err(if lang.zh() {
                format!("未知命令: {topic}")
            } else {
                format!("unknown command: {topic}")
            });
        };
        path.push(' ');
        path.push_str(part);
        node = Some(found);
        children = found.children;
        if i + 1 == rest.len() {
            break;
        }
    }
    Ok(render_node_help(node.unwrap(), &path, lang))
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", escape(s))
}

fn optional_str(s: &Option<String>) -> String {
    match s {
        Some(v) => json_str(v),
        None => "null".to_string(),
    }
}

fn emit_progress(p: &Parsed, op: &str, e: &ProgressEvent) {
    if p.jsonl {
        eprintln!(
            "{{\"type\":\"progress\",\"operation\":\"{}\",\"phase\":\"{}\",\"detail\":\"{}\"}}",
            escape(op),
            escape(&e.phase),
            escape(&e.detail)
        );
    }
}

fn default_repo(p: &Parsed) -> PathBuf {
    p.repo
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn repo_state_dir(repo: &Path) -> PathBuf {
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

fn default_db(p: &Parsed) -> PathBuf {
    if let Some(db) = &p.db {
        return PathBuf::from(db);
    }
    if let Ok(db) = env::var("LO_STATE_DB") {
        if !db.trim().is_empty() {
            return PathBuf::from(db);
        }
    }
    repo_state_dir(&default_repo(p)).join("state.sqlite")
}

fn index_cache_path(repo: &Path) -> PathBuf {
    repo_state_dir(repo).join("cache/workspace-index.txt")
}

fn make_vcs() -> LocalVcs {
    let adapter = CliLoreAdapter::new(default_lore_binary());
    LocalVcs::new(Arc::new(adapter))
}

fn scan_json(report: &ScanReport) -> String {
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

fn vcs_data(stdout: &str, stderr: &str, exit_code: i32) -> String {
    format!(
        "{{\"stdout\":\"{}\",\"stderr\":\"{}\",\"exit_code\":{}}}",
        escape(stdout),
        escape(stderr),
        exit_code
    )
}

fn map_path(err: impl std::fmt::Display) -> ApiError {
    ApiError::new("INVALID_PATH", ErrorCategory::Validation, err.to_string())
}

fn path_from_arg(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn base64_encode(bytes: &[u8]) -> String {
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

fn execute(p: &Parsed) -> Result<String, ApiError> {
    let vcs = make_vcs();
    match p.command.as_str() {
        "version" => Ok(format!(
            "{{\"version\":\"{CLI_VERSION}\",\"contract_version\":\"1.0.0\"}}"
        )),
        "doctor" => Ok(format!(
            "{{\"cli_version\":\"{CLI_VERSION}\",\"platform\":\"{}\",\"lore_binary\":\"{}\"}}",
            escape(std::env::consts::OS),
            escape(&default_lore_binary())
        )),
        "task-status" => match p.args.first().and_then(|s| TaskState::parse(s)) {
            Some(state) => Ok(task_status_data(state)),
            None => Err(ApiError::new(
                "INVALID_TASK_STATE",
                ErrorCategory::Validation,
                match p.args.first() {
                    Some(v) => format!("unknown task state: {v}"),
                    None => "task-status requires STATE".to_string(),
                },
            )),
        },
        "capabilities" => Ok(vcs.capabilities().to_json()),
        "init" => {
            let (url, path) = match p.args.first().map(String::as_str) {
                Some(first) if first.contains("://") => {
                    let path = p
                        .args
                        .get(1)
                        .map(|s| path_from_arg(s))
                        .unwrap_or_else(|| default_repo(p));
                    (first.to_string(), path)
                }
                Some(path_arg) => (String::new(), path_from_arg(path_arg)),
                None => (String::new(), default_repo(p)),
            };
            let desc = p.description.clone().unwrap_or_default();
            let out = vcs.init(&url, &path, &desc)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "open" => {
            let path = p
                .args
                .first()
                .map(|s| path_from_arg(s))
                .unwrap_or_else(|| default_repo(p));
            let out = vcs.open(&path)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "clone" => {
            let url = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "clone requires <url> <path>",
                )
            })?;
            let path = p.args.get(1).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "clone requires <url> <path>",
                )
            })?;
            let out = vcs.clone(url, &path_from_arg(path), p.branch.as_deref())?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "scan" => {
            let path = p
                .args
                .first()
                .map(|s| path_from_arg(s))
                .unwrap_or_else(|| default_repo(p));
            let cache = index_cache_path(&path);
            let mut idx = WorkspaceIndex::new_persistent(&path, &cache);
            let report = if p.full || p.scan {
                idx.scan_full()?
            } else {
                idx.load_or_scan(false)?
            };
            Ok(scan_json(&report))
        }
        "status" => {
            let path = p
                .args
                .first()
                .map(|s| path_from_arg(s))
                .unwrap_or_else(|| default_repo(p));
            let cache = index_cache_path(&path);
            let mut idx = WorkspaceIndex::new_persistent(&path, &cache);
            let report = idx.load_or_scan(p.scan)?;
            let out = vcs.status(&path, p.scan)?;
            Ok(format!(
                "{{\"workspace\":{},\"vcs\":{}}}",
                scan_json(&report),
                vcs_data(&out.stdout, &out.stderr, out.exit_code)
            ))
        }
        "stage" | "add" => {
            let repo = default_repo(p);
            let files: Vec<String> = if p.args.is_empty() {
                vec![".".to_string()]
            } else {
                p.args.clone()
            };
            let out = vcs.stage(&repo, &files)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "commit" => {
            let msg = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "commit requires <message>",
                )
            })?;
            let repo = default_repo(p);
            if p.guarded {
                let cache = index_cache_path(&repo);
                let mut idx = WorkspaceIndex::new_persistent(&repo, &cache);
                let out = idx.commit_guarded(&vcs, msg)?;
                return Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code));
            }
            let token = CancelToken::new();
            let cancel_file = p
                .operation
                .as_ref()
                .map(|id| cancel_path(&default_db(p), id));
            if let Some(cf) = &cancel_file {
                if cf.exists() {
                    token.cancel();
                }
            }
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let watcher = cancel_file.clone().map(|cf| {
                let token = token.clone();
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        if cf.exists() {
                            token.cancel();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                })
            });
            let result = vcs.commit(&repo, msg, Some(&token));
            if let Some(w) = watcher {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = w.join();
            }
            if let Some(cf) = &cancel_file {
                let _ = fs::remove_file(cf);
            }
            let out = result?;
            for e in &out.events {
                emit_progress(p, p.operation.as_deref().unwrap_or("commit"), e);
            }
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "diff" => {
            let path = default_repo(p);
            let out = vcs.diff(&path)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "log" => {
            let path = default_repo(p);
            let out = vcs.log(&path)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "show" => {
            let rev = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "show requires <revision> <file>",
                )
            })?;
            let file = p.args.get(1).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "show requires <revision> <file>",
                )
            })?;
            let out = vcs.show(&default_repo(p), rev, file)?;
            let bytes = out
                .stdout_bytes
                .unwrap_or_else(|| out.stdout.clone().into_bytes());
            match String::from_utf8(bytes) {
                Ok(text) => Ok(format!("{{\"content\":\"{}\"}}", escape(&text))),
                Err(e) => Ok(format!(
                    "{{\"encoding\":\"base64\",\"content\":\"{}\"}}",
                    base64_encode(&e.into_bytes())
                )),
            }
        }
        "branch" => {
            let sub = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "branch requires <list|create|switch|archive|rename|copy|delete> ...",
                )
            })?;
            let path = default_repo(p);
            match sub.as_str() {
                "list" => {
                    let out = vcs.branch_list(&path)?;
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "create" => {
                    let name = p.args.get(1).ok_or_else(|| {
                        ApiError::new(
                            "USAGE_ERROR",
                            ErrorCategory::Validation,
                            "branch create requires <name>",
                        )
                    })?;
                    let out = vcs.branch_create(&path, name)?;
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "switch" => {
                    let name = p.args.get(1).ok_or_else(|| {
                        ApiError::new(
                            "USAGE_ERROR",
                            ErrorCategory::Validation,
                            "branch switch requires <name>",
                        )
                    })?;
                    let out = vcs.branch_switch(&path, name)?;
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "archive" => {
                    let name = p.args.get(1).ok_or_else(|| {
                        ApiError::new(
                            "USAGE_ERROR",
                            ErrorCategory::Validation,
                            "branch archive requires <name>",
                        )
                    })?;
                    if p.dry_run {
                        return Ok(format!("{{\"preview\":true,\"action\":\"branch.archive\",\"branch\":\"{}\",\"mutated\":false}}", escape(name)));
                    }
                    if !p.confirm {
                        return Err(ApiError::new("CONFIRMATION_REQUIRED", ErrorCategory::Validation,
                            format!("branch archive {name} requires --dry-run or --confirm (non-interactive safe)")));
                    }
                    let out = vcs.branch_archive(&path, name)?;
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "rename" => {
                    let _ = vcs.branch_rename(
                        &path,
                        p.args.get(1).map(|s| s.as_str()).unwrap_or(""),
                        p.args.get(2).map(|s| s.as_str()).unwrap_or(""),
                    )?;
                    unreachable!()
                }
                "copy" => {
                    let _ = vcs.branch_copy(
                        &path,
                        p.args.get(1).map(|s| s.as_str()).unwrap_or(""),
                        p.args.get(2).map(|s| s.as_str()).unwrap_or(""),
                    )?;
                    unreachable!()
                }
                "delete" => {
                    let _ =
                        vcs.branch_delete(&path, p.args.get(1).map(|s| s.as_str()).unwrap_or(""))?;
                    unreachable!()
                }
                other => Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    format!("unknown branch subcommand: {other}"),
                )),
            }
        }
        "merge" => {
            let _ = vcs.merge(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "rebase" => {
            let _ = vcs.rebase(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "cherry-pick" => {
            let _ = vcs.cherry_pick(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "revert" => {
            let _ = vcs.revert(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "push" => {
            let out = vcs.push(&default_repo(p))?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "sync" => {
            let out = vcs.sync(&default_repo(p))?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "verify" => {
            let out = vcs.verify(&default_repo(p))?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "fragment" => {
            let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
            if sub != "query" {
                return Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "fragment requires query <address>",
                ));
            }
            let addr = p.args.get(1).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "fragment query requires <address>",
                )
            })?;
            let out = vcs.fragment_query(&default_repo(p), addr)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "recovery" => recovery_cmd(p),
        "operation" => operation_cmd(p),
        "server" => server_cmd(p),
        "bundle" => bundle_cmd(p),
        other => Err(ApiError::new(
            "UNKNOWN_COMMAND",
            ErrorCategory::Validation,
            format!("unknown command: {other}"),
        )),
    }
}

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

fn server_cmd(p: &Parsed) -> Result<String, ApiError> {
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

fn bundle_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    let map_bundle_err = |e: lo_bundle::BundleError| {
        ApiError::new("BUNDLE_ERROR", ErrorCategory::Validation, e.to_string())
    };
    match sub {
        "export" | "pack" => {
            let out = p.output.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "bundle export requires --output <file>",
                )
            })?;
            let bundle_id = p
                .bundle_id
                .clone()
                .unwrap_or_else(|| "lo-bundle".to_string());
            if p.objects.is_empty() {
                return Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "bundle export requires at least one --object ID=PATH",
                ));
            }
            let mut manifest_objects = Vec::new();
            let mut objects = Vec::new();
            let mut revision_fragments = Vec::new();
            for spec in &p.objects {
                let (id, path) = spec.split_once('=').ok_or_else(|| {
                    ApiError::new(
                        "USAGE_ERROR",
                        ErrorCategory::Validation,
                        "--object requires ID=PATH",
                    )
                })?;
                let bytes = fs::read(path).map_err(|e| {
                    ApiError::new(
                        "BUNDLE_IO",
                        ErrorCategory::Unavailable,
                        format!("{path}: {e}"),
                    )
                })?;
                let hash = lo_bundle::content_hash(&bytes);
                manifest_objects.push(ManifestObject {
                    object_id: id.to_string(),
                    content_hash: hash,
                    size: bytes.len() as u64,
                    compression: "none".to_string(),
                });
                objects.push(BundleObject {
                    object_id: id.to_string(),
                    bytes,
                });
                revision_fragments.push(id.to_string());
            }
            let manifest = BundleManifest {
                bundle_id: bundle_id.clone(),
                format_version: 1,
                created_by: format!("lo-cli {CLI_VERSION}"),
                objects: manifest_objects,
                links: vec![],
                revisions: vec![BundleRevision {
                    revision_id: p.new_head.clone().unwrap_or_else(|| "rev-1".into()),
                    parent_revision_id: String::new(),
                    fragment_ids: revision_fragments,
                }],
                requires_clone_semantics: false,
                signature: None,
                encryption: None,
            };
            let path = PathBuf::from(out);
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            let index = BundleWriter::write(&path, &manifest, &objects, &BundleLimits::default())
                .map_err(map_bundle_err)?;
            Ok(format!("{{\"exported\":true,\"output\":\"{}\",\"bundle_id\":\"{}\",\"objects\":{},\"index_entries\":{}}}",
                escape(out), escape(&bundle_id), manifest.objects.len(), index.entries.values().map(|v| v.len()).sum::<usize>()))
        }
        "inspect" => {
            let input = p.input.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "bundle inspect requires --input <file>",
                )
            })?;
            let reader = BundleReader::open(Path::new(input), BundleLimits::default())
                .map_err(map_bundle_err)?;
            let objs: Vec<String> = reader.manifest.objects.iter().map(|o| format!("{{\"object_id\":\"{}\",\"content_hash\":\"{}\",\"size\":{},\"compression\":\"{}\"}}", escape(&o.object_id), escape(&o.content_hash), o.size, escape(&o.compression))).collect();
            let revs: Vec<String> = reader
                .manifest
                .revisions
                .iter()
                .map(|r| {
                    format!(
                        "{{\"revision_id\":\"{}\",\"parent_revision_id\":\"{}\",\"fragments\":{}}}",
                        escape(&r.revision_id),
                        escape(&r.parent_revision_id),
                        r.fragment_ids.len()
                    )
                })
                .collect();
            Ok(format!("{{\"bundle_id\":\"{}\",\"format_version\":{},\"created_by\":\"{}\",\"objects\":[{}],\"revisions\":[{}],\"links\":{},\"requires_clone_semantics\":{},\"footer_hash\":\"{}\",\"index_entries\":{}}}",
                escape(&reader.manifest.bundle_id), reader.manifest.format_version, escape(&reader.manifest.created_by), objs.join(","), revs.join(","), reader.manifest.links.len(), reader.manifest.requires_clone_semantics, escape(&reader.footer_hash), reader.index.entries.values().map(|v| v.len()).sum::<usize>()))
        }
        "verify" => {
            let input = p.input.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "bundle verify requires --input <file>",
                )
            })?;
            let reader = BundleReader::open(Path::new(input), BundleLimits::default())
                .map_err(map_bundle_err)?;
            let verified = reader.verify_all().map_err(map_bundle_err)?;
            let mut object_bytes = 0u64;
            for o in &reader.manifest.objects {
                let (_, data) = reader.read_object(&o.object_id).map_err(map_bundle_err)?;
                object_bytes += data.len() as u64;
            }
            Ok(format!("{{\"valid\":true,\"bundle_id\":\"{}\",\"verified_bytes\":{verified},\"object_bytes\":{object_bytes},\"objects\":{},\"footer_hash\":\"{}\"}}",
                escape(&reader.manifest.bundle_id), reader.manifest.objects.len(), escape(&reader.footer_hash)))
        }
        "import" => {
            let input = p.input.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "bundle import requires --input <file>",
                )
            })?;
            let root = p
                .repo
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| default_repo(p));
            let new_head = p
                .new_head
                .as_ref()
                .or_else(|| p.args.get(1))
                .ok_or_else(|| {
                    ApiError::new(
                        "USAGE_ERROR",
                        ErrorCategory::Validation,
                        "bundle import requires --new-head <revision>",
                    )
                })?;
            let ref_name = p
                .branch
                .clone()
                .unwrap_or_else(|| "refs/heads/main".to_string());
            let upd = RefUpdate {
                ref_name: ref_name.clone(),
                expected_head: p.expected_head.clone().filter(|s| !s.is_empty()),
                new_head: new_head.clone(),
            };
            let importer = BundleImporter::new(&root);
            let report = importer
                .import(Path::new(input), &[upd], BundleLimits::default())
                .map_err(map_bundle_err)?;
            Ok(format!("{{\"imported\":true,\"bundle_id\":\"{}\",\"root\":\"{}\",\"imported_objects\":{},\"verified_bytes\":{},\"refs_updated\":[{}]}}",
                escape(&report.bundle_id), escape(&root.display().to_string()), report.imported_objects, report.verified_bytes,
                report.refs_updated.iter().map(|r| json_str(r)).collect::<Vec<_>>().join(",")))
        }
        "clone" => {
            let reason = match lo_bundle::clone_support() {
                lo_bundle::CloneSupport::Deferred { reason } => reason,
            };
            Ok(format!(
                "{{\"status\":\"DEFERRED\",\"reason\":\"{}\"}}",
                escape(&reason)
            ))
        }
        other => Err(ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            format!("bundle requires export|inspect|verify|import|clone (got {other})"),
        )),
    }
}

fn cancel_path(db: &Path, operation: &str) -> PathBuf {
    let safe: String = operation
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut s = db.as_os_str().to_os_string();
    s.push(format!(".cancel-{safe}"));
    PathBuf::from(s)
}

fn recovery_report_json(r: &RecoveryReport) -> String {
    format!("{{\"operation_id\":\"{}\",\"previous_status\":\"{}\",\"final_status\":\"{}\",\"observed\":\"{}\",\"changed\":{}}}",
        escape(&r.operation_id), escape(&r.previous_status), escape(&r.final_status), escape(&r.observed), r.changed)
}

fn open_store(p: &Parsed) -> Result<Store, ApiError> {
    let db = default_db(p);
    if let Some(parent) = db.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| ApiError::new("STATE_IO", ErrorCategory::Unavailable, e.to_string()))?;
    }
    let mut store = Store::open(&db).map_err(map_store_error)?;
    store.migrate().map_err(map_store_error)?;
    Ok(store)
}

fn recovery_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    if sub == "locks" {
        let dir = default_db(p)
            .parent()
            .map(|x| x.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let lock = acquire_layer_lock(&dir, "instance", "default").map_err(|e| e)?;
        let path = lock.path().display().to_string();
        drop(lock);
        return Ok(format!("{{\"layers\":[\"instance\",\"branch\",\"session\"],\"lock_path\":\"{}\",\"acquired\":true}}", escape(&path)));
    }
    if sub == "restore" {
        let backup = p.backup.as_ref().ok_or_else(|| {
            ApiError::new(
                "USAGE_ERROR",
                ErrorCategory::Validation,
                "recovery restore requires --backup <path>",
            )
        })?;
        let live = default_db(p);
        let mut check = Store::open(backup).map_err(map_store_error)?;
        let ok = check.integrity_check().map_err(map_store_error)?;
        if !ok {
            return Err(ApiError::new(
                "STATE_INTEGRITY",
                ErrorCategory::Internal,
                "backup integrity_check failed",
            ));
        }
        if p.dry_run {
            return Ok(format!("{{\"preview\":true,\"action\":\"recovery.restore\",\"backup\":\"{}\",\"live\":\"{}\",\"integrity_ok\":true,\"mutated\":false}}", escape(backup), escape(&live.display().to_string())));
        }
        if !p.confirm {
            return Err(ApiError::new(
                "CONFIRMATION_REQUIRED",
                ErrorCategory::Validation,
                "recovery restore requires --dry-run or --confirm (non-interactive safe)",
            ));
        }
        lo_state_store::restore_database_from_backup(&live, Path::new(backup))
            .map_err(map_store_error)?;
        return Ok(format!("{{\"preview\":false,\"action\":\"recovery.restore\",\"backup\":\"{}\",\"live\":\"{}\",\"restored\":true}}", escape(backup), escape(&live.display().to_string())));
    }
    if sub != "reconcile" {
        return Err(ApiError::new("USAGE_ERROR", ErrorCategory::Validation, "recovery requires reconcile --operation <id> --observed <completed|failed|unknown> | locks | restore --backup <path>"));
    }
    let op = p.operation.as_ref().ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "recovery reconcile requires --operation <id>",
        )
    })?;
    let observed = p.observed.as_deref().ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "recovery reconcile requires --observed completed|failed|unknown",
        )
    })?;
    let result = p.result.clone().unwrap_or_else(|| "{}".to_string());
    let mut store = open_store(p)?;
    let report = reconcile_operation(&mut store, op, || match observed {
        "completed" => ProbeOutcome::ObservedCompleted(result.clone()),
        "failed" => ProbeOutcome::ObservedFailed(result.clone()),
        "unknown" => ProbeOutcome::Unknown(result.clone()),
        other => ProbeOutcome::Unknown(format!("unrecognized observed value: {other}")),
    })?;
    Ok(recovery_report_json(&report))
}

fn operation_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    let mut store = open_store(p)?;
    match sub {
        "query" | "status" => {
            if let Some(id) = &p.operation {
                match store.operation_status(id).map_err(map_store_error)? {
                    Some((status, result)) => Ok(format!(
                        "{{\"operation_id\":\"{}\",\"status\":\"{}\",\"result\":{}}}",
                        escape(id),
                        escape(&status),
                        result.unwrap_or_else(|| "null".into())
                    )),
                    None => Err(ApiError::new(
                        "OPERATION_NOT_FOUND",
                        ErrorCategory::NotFound,
                        format!("operation {id} not found"),
                    )),
                }
            } else {
                let ids = store.operation_ids().map_err(map_store_error)?;
                let items: Vec<String> = ids
                    .into_iter()
                    .map(|id| {
                        let (status, result) = store
                            .operation_status(&id)
                            .ok()
                            .flatten()
                            .unwrap_or(("UNKNOWN".into(), None));
                        format!(
                            "{{\"operation_id\":\"{}\",\"status\":\"{}\",\"result\":{}}}",
                            escape(&id),
                            escape(&status),
                            result.unwrap_or_else(|| "null".into())
                        )
                    })
                    .collect();
                Ok(format!("{{\"operations\":[{}]}}", items.join(",")))
            }
        }
        "cancel" => {
            let id = p.operation.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "operation cancel requires --operation <id>",
                )
            })?;
            let state = store.operation_status(id).map_err(map_store_error)?;
            match state {
                None => Err(ApiError::new(
                    "OPERATION_NOT_FOUND",
                    ErrorCategory::NotFound,
                    format!("operation {id} not found"),
                )),
                Some((status, _)) if status == "OUTCOME_UNKNOWN" => Err(ApiError::new(
                    "OUTCOME_UNKNOWN",
                    ErrorCategory::OutcomeUnknown,
                    "operation outcome unknown; query/reconcile before retry or cancel",
                )),
                Some((status, _)) if status == "COMPLETED" || status == "FAILED" => Ok(format!(
                    "{{\"operation_id\":\"{}\",\"status\":\"{}\",\"cancel_requested\":false}}",
                    escape(id),
                    escape(&status)
                )),
                Some(_) => {
                    let cf = cancel_path(&default_db(p), id);
                    fs::write(&cf, "cancel").map_err(|e| {
                        ApiError::new("STATE_IO", ErrorCategory::Unavailable, e.to_string())
                    })?;
                    Ok(format!("{{\"operation_id\":\"{}\",\"status\":\"RUNNING\",\"cancel_requested\":true,\"signal\":\"{}\"}}", escape(id), escape(&cf.display().to_string())))
                }
            }
        }
        "resume" => recovery_cmd(p),
        other => Err(ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            format!("unknown operation subcommand: {other}"),
        )),
    }
}

fn is_mutating(command: &str) -> bool {
    matches!(
        command,
        "init"
            | "clone"
            | "stage"
            | "add"
            | "commit"
            | "branch"
            | "push"
            | "sync"
            | "merge"
            | "rebase"
            | "cherry-pick"
            | "revert"
    )
}

fn run_with_operation(p: &Parsed) -> Result<String, ApiError> {
    if !is_mutating(&p.command) {
        return execute(p);
    }
    let Some(op_id) = &p.operation else {
        return execute(p);
    };
    let mut store = open_store(p)?;
    let request_json = format!(
        "{{\"command\":\"{}\",\"args\":[{}]}}",
        escape(&p.command),
        p.args
            .iter()
            .map(|a| json_str(a))
            .collect::<Vec<_>>()
            .join(",")
    );
    let hash = hash_request(request_json.as_bytes());
    match store
        .begin_operation(op_id, &hash)
        .map_err(map_store_error)?
    {
        lo_state_store::BeginOutcome::Existing {
            status,
            result_json,
        } => {
            return match status.as_str() {
                "COMPLETED" => Ok(result_json.unwrap_or_else(|| "null".into())),
                "OUTCOME_UNKNOWN" => Err(ApiError::new("OUTCOME_UNKNOWN", ErrorCategory::OutcomeUnknown,
                    format!("operation {op_id} outcome unknown; run `lo operation query --operation {op_id}` or recovery reconcile before retry"))),
                "FAILED" => Err(ApiError::new("OPERATION_FAILED", ErrorCategory::Conflict,
                    format!("operation {op_id} previously failed: {}", result_json.unwrap_or_default()))),
                _ => Err(ApiError::new("OPERATION_IN_PROGRESS", ErrorCategory::Conflict,
                    format!("operation {op_id} is {status}; query before retrying"))),
            };
        }
        lo_state_store::BeginOutcome::Conflict => {
            return Err(ApiError::new(
                "OPERATION_ID_CONFLICT",
                ErrorCategory::Conflict,
                format!("operation id {op_id} already exists with a different request hash"),
            ));
        }
        lo_state_store::BeginOutcome::Started => {}
    }
    match execute(p) {
        Ok(data) => {
            store
                .complete_operation(op_id, &data)
                .map_err(map_store_error)?;
            Ok(data)
        }
        Err(e) => {
            if e.category == ErrorCategory::OutcomeUnknown {
                store
                    .mark_operation_unknown(op_id, &e.message)
                    .map_err(map_store_error)?;
            } else {
                store
                    .mark_operation_failed(op_id, &format!("{}: {}", e.code, e.message))
                    .map_err(map_store_error)?;
            }
            Err(e)
        }
    }
}

fn emit_help(topic: Option<&str>, json: bool) -> ExitCode {
    let lang = detect_lang();
    match help_text(topic, lang) {
        Ok(text) => {
            if json {
                println!(
                    "{}",
                    envelope(
                        true,
                        "help",
                        format!(
                            "{{\"usage\":\"{}\",\"language\":\"{}\"}}",
                            escape(&text),
                            lang.code()
                        ),
                        None
                    )
                );
            } else {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            let err = ApiError::new("USAGE_ERROR", ErrorCategory::Validation, message);
            if json {
                eprintln!("{}", envelope(false, "help", "null".into(), Some(&err)));
            } else {
                eprintln!("{}", redact_secrets(&err.message));
            }
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let parsed = match parse_args() {
        Ok(p) => p,
        Err(message) => {
            let json = env::args().any(|a| a == "--json" || a == "--jsonl");
            if let Some(topic) = message.strip_prefix("help:") {
                return emit_help(Some(topic), json);
            }
            let err = ApiError::new("USAGE_ERROR", ErrorCategory::Validation, message);
            if json {
                eprintln!("{}", envelope(false, "unknown", "null".into(), Some(&err)));
            } else {
                eprintln!("{}", redact_secrets(&err.message));
            }
            return ExitCode::from(2);
        }
    };

    if parsed.command == "help" {
        let topic = parsed.args.join(" ");
        return emit_help(
            if topic.is_empty() {
                None
            } else {
                Some(topic.as_str())
            },
            parsed.json,
        );
    }

    let result = run_with_operation(&parsed);
    match result {
        Ok(data) => {
            if parsed.json {
                println!("{}", envelope(true, &parsed.command, data, None));
            } else {
                println!("{data}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            let code = exit_code_for_error(&err);
            if parsed.json {
                eprintln!(
                    "{}",
                    envelope(false, &parsed.command, "null".into(), Some(&err))
                );
            } else {
                eprintln!("{}: {}", err.code, redact_secrets(&err.message));
            }
            ExitCode::from(code as u8)
        }
    }
}
