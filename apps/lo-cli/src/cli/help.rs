use crate::cli::support::{detect_lang, envelope, Lang};
use lo_api::redact_secrets;
use lo_api::{escape, ApiError, ErrorCategory};
use std::process::ExitCode;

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
        name: "resolve",
        group: HelpGroup::History,
        en: "Resolve merge conflicts with mine or theirs",
        zh: "使用 mine 或 theirs 解决合并冲突",
        usage: "lo resolve <mine|theirs> [path...]",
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
        name: "sync-session",
        group: HelpGroup::Collaborate,
        en: "Create and advance durable sync sessions",
        zh: "创建并推进持久化同步会话",
        usage: "lo sync-session <command> [args...]",
    },
    HelpCommand {
        name: "verify",
        group: HelpGroup::Collaborate,
        en: "Verify repository integrity",
        zh: "校验仓库完整性",
        usage: "lo verify",
    },
    HelpCommand {
        name: "conflict",
        group: HelpGroup::Collaborate,
        en: "Create and resolve durable conflict sessions",
        zh: "创建并解决持久化冲突会话",
        usage: "lo conflict <command> [args...]",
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
        name: "task",
        group: HelpGroup::Inspect,
        en: "Create, inspect and transition durable tasks",
        zh: "创建、查看和转换持久化任务",
        usage: "lo task <create|show|list|transition|cancel|run> [args...]",
    },
    HelpCommand {
        name: "batch",
        group: HelpGroup::Inspect,
        en: "Preview or submit a durable batch of task transitions",
        zh: "预览或提交持久化批量任务状态转换",
        usage: "lo batch <preview|submit|show> --input <file> | --operation <id>",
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
        name: "storage",
        group: HelpGroup::Inspect,
        en: "Measure local repository storage usage and record repository metadata",
        zh: "统计本地仓库存储占用并写入仓库 metadata",
        usage: "lo storage [path]",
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
    HelpCommand {
        name: "objectstore",
        group: HelpGroup::Server,
        en: "Publish, fetch or presign Lo/Browser bundles through an S3-compatible object store",
        zh: "通过 S3 兼容对象存储发布、获取或预签名 Lo/浏览器 Bundle",
        usage: "lo objectstore <push|list|pull|presign> --target s3://bucket/prefix --repo-id <id> --replica <id>",
    },
    HelpCommand {
        name: "workflow",
        group: HelpGroup::Inspect,
        en: "Run an ordered JSON workflow of CLI commands",
        zh: "按顺序执行 JSON 工作流中的 CLI 命令",
        usage: "lo workflow <file>",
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

const TASK_CHILDREN: &[HelpNode] = &[
    HelpNode {
        name: "create",
        group_en: "create and inspect",
        group_zh: "创建与查看",
        en: "Create a durable task",
        zh: "创建持久化任务",
        usage: "lo task create <task-id>",
        options: &[OPT_DB, OPT_REPO, OPT_OPERATION],
        children: &[],
    },
    HelpNode {
        name: "show",
        group_en: "create and inspect",
        group_zh: "创建与查看",
        en: "Show task state",
        zh: "查看任务状态",
        usage: "lo task show <task-id>",
        options: &[OPT_DB, OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "list",
        group_en: "create and inspect",
        group_zh: "创建与查看",
        en: "List durable tasks",
        zh: "列出持久化任务",
        usage: "lo task list",
        options: &[OPT_DB, OPT_REPO],
        children: &[],
    },
    HelpNode {
        name: "transition",
        group_en: "change state",
        group_zh: "状态转换",
        en: "Transition a durable task",
        zh: "转换持久化任务状态",
        usage: "lo task transition <task-id> <STATE>",
        options: &[OPT_DB, OPT_REPO, OPT_OPERATION],
        children: &[],
    },
    HelpNode {
        name: "cancel",
        group_en: "change state",
        group_zh: "状态转换",
        en: "Request cancellation of a task",
        zh: "请求取消任务",
        usage: "lo task cancel <task-id>",
        options: &[OPT_DB, OPT_REPO, OPT_OPERATION],
        children: &[],
    },
    HelpNode {
        name: "run",
        group_en: "execute",
        group_zh: "执行",
        en: "Run a durable task job through the local host executor",
        zh: "通过本地 host executor 执行持久化任务",
        usage: "lo task run <task-id> <echo|fail|unknown> [--background]",
        options: &[OPT_DB, OPT_REPO, OPT_OPERATION],
        children: &[],
    },
];
const BATCH_CHILDREN: &[HelpNode] = &[
    HelpNode {
        name: "preview",
        group_en: "inspect and submit",
        group_zh: "查看与提交",
        en: "Preview a durable batch request",
        zh: "预览持久化批量请求",
        usage: "lo batch preview --input <file>",
        options: &[OPT_DB, OPT_REPO, OPT_INPUT],
        children: &[],
    },
    HelpNode {
        name: "submit",
        group_en: "inspect and submit",
        group_zh: "查看与提交",
        en: "Submit a durable batch request",
        zh: "提交持久化批量请求",
        usage: "lo batch submit --operation <id> --input <file>",
        options: &[OPT_DB, OPT_REPO, OPT_OPERATION, OPT_INPUT],
        children: &[],
    },
    HelpNode {
        name: "show",
        group_en: "inspect and submit",
        group_zh: "查看与提交",
        en: "Replay a submitted durable batch",
        zh: "重放已提交持久化批量结果",
        usage: "lo batch show --operation <id>",
        options: &[OPT_DB, OPT_REPO, OPT_OPERATION],
        children: &[],
    },
];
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
    HelpNode { name: "job", group_en: "inspect and import", group_zh: "检查与导入", en: "Show a durable Bundle job by bundle ID", zh: "按 Bundle ID 查看持久化 Bundle 任务", usage: "lo bundle job --bundle-id <id>", options: &[OPT_BUNDLE_ID], children: &[] },
    HelpNode { name: "clone", group_en: "inspect and import", group_zh: "检查与导入", en: "Clone from a Bundle (deferred)", zh: "从 Bundle 克隆（暂缓）", usage: "lo bundle clone", options: &[], children: &[] },
];

const CONFLICT_CHILDREN: &[HelpNode] = &[
    HelpNode { name: "create", group_en: "session", group_zh: "会话", en: "Create an open conflict session", zh: "创建开放的冲突会话", usage: "lo conflict create <session-id> <local-rev> <remote-rev> [base] [--branch <name>]", options: &[OPT_BRANCH, OPT_REPO], children: &[] },
    HelpNode { name: "show", group_en: "session", group_zh: "会话", en: "Show a conflict session", zh: "查看冲突会话", usage: "lo conflict show <session-id>", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "list", group_en: "session", group_zh: "会话", en: "List conflict sessions for this repository", zh: "列出当前仓库的冲突会话", usage: "lo conflict list", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "resolve", group_en: "resolution", group_zh: "解决", en: "Record a resolution decision and validator", zh: "记录解决决策与校验器", usage: "lo conflict resolve <session-id> <keep-local|keep-remote|merged> <revision> <rule-hash> <validator-name> <validator-version> <validator-config-hash>", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "approve", group_en: "resolution", group_zh: "解决", en: "Attach an approval to a resolved session", zh: "为已解决会话添加审批", usage: "lo conflict approve <session-id> <approval-id>", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "publish", group_en: "resolution", group_zh: "解决", en: "Publish a resolved session", zh: "发布已解决的会话", usage: "lo conflict publish <session-id>", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "cancel", group_en: "resolution", group_zh: "解决", en: "Cancel an open session", zh: "取消开放会话", usage: "lo conflict cancel <session-id>", options: &[OPT_REPO], children: &[] },
];

const SYNC_SESSION_CHILDREN: &[HelpNode] = &[
    HelpNode { name: "create", group_en: "session", group_zh: "会话", en: "Create a planned sync session", zh: "创建计划中的同步会话", usage: "lo sync-session create <session-id> <remote-id> <replica-id> <capabilities-hash> <policy-hash> <dependency-snapshot> [local-head] [remote-head]", options: &[OPT_BRANCH, OPT_REPO], children: &[] },
    HelpNode { name: "show", group_en: "session", group_zh: "会话", en: "Show a sync session", zh: "查看同步会话", usage: "lo sync-session show <session-id>", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "start", group_en: "lifecycle", group_zh: "生命周期", en: "Start a planned sync session", zh: "启动计划中的同步会话", usage: "lo sync-session start <session-id>", options: &[OPT_REPO], children: &[] },
    HelpNode { name: "transition", group_en: "lifecycle", group_zh: "生命周期", en: "Transition a sync session state", zh: "转换同步会话状态", usage: "lo sync-session transition <session-id> <state>", options: &[OPT_REPO], children: &[] },
];

fn top_children(name: &str) -> &'static [HelpNode] {
    match name {
        "branch" => BRANCH_CHILDREN,
        "fragment" => FRAGMENT_CHILDREN,
        "task" => TASK_CHILDREN,
        "batch" => BATCH_CHILDREN,
        "recovery" => RECOVERY_CHILDREN,
        "operation" => OPERATION_CHILDREN,
        "server" => SERVER_CHILDREN,
        "bundle" => BUNDLE_CHILDREN,
        "conflict" => CONFLICT_CHILDREN,
        "sync-session" => SYNC_SESSION_CHILDREN,
        _ => &[],
    }
}

fn top_option_sets(name: &str) -> &'static [&'static [HelpOpt]] {
    match name {
        "init" => &[OPT_DESCRIPTION, OPT_REPO, OPT_OFFLINE],
        "open" | "add" | "stage" | "diff" | "log" | "show" | "branch" | "merge" | "resolve"
        | "rebase" | "cherry-pick" | "revert" | "push" | "sync" | "verify" | "fragment" => {
            &[OPT_REPO]
        }
        "clone" => &[OPT_BRANCH],
        "status" => &[OPT_REPO, OPT_SCAN],
        "scan" => &[OPT_REPO, OPT_FULL],
        "storage" => &[OPT_REPO, OPT_DB],
        "commit" => &[OPT_REPO, OPT_DB, OPT_GUARDED, OPT_OPERATION],
        "operation" => &[OPT_DB, OPT_REPO, OPT_OPERATION],
        "task" => &[OPT_DB, OPT_REPO, OPT_OPERATION],
        "batch" => &[OPT_DB, OPT_REPO, OPT_OPERATION, OPT_INPUT],
        "recovery" => &[OPT_DB, OPT_REPO],
        "server" => &[OPT_DATA_DIR, OPT_CONFIG_PATH, OPT_LISTEN],
        "bundle" => &[OPT_REPO],
        "conflict" => &[OPT_REPO],
        "sync-session" => &[OPT_REPO],
        "workflow" => &[OPT_DB, OPT_REPO],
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

pub(crate) fn help_text(topic: Option<&str>, lang: Lang) -> Result<String, String> {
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

pub(crate) fn emit_help(topic: Option<&str>, json: bool) -> ExitCode {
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
