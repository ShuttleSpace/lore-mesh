use crate::cli::operation_commands::open_store;
use crate::cli::support::{default_repo, json_str, Parsed};
use crate::CLI_VERSION;
use lo_api::recovery::map_store_error;
use lo_api::{escape, ApiError, ErrorCategory};
use lo_bundle::{
    BundleImporter, BundleLimits, BundleManifest, BundleObject, BundleReader, BundleRevision,
    BundleWriter, ManifestObject, RefUpdate,
};
use lo_domain::{BranchId, BundleDirection, BundleId, BundleJob, BundleState, RepoId, RevisionId};
use lo_state_store::Store;
use std::fs;
use std::path::{Path, PathBuf};

struct StoredBundleJob {
    state: BundleState,
    version: u64,
    direction: Option<BundleDirection>,
}

struct JobSink {
    store: Store,
    id: String,
    rev: u64,
    existing: Option<StoredBundleJob>,
}

fn parse_bundle_state(value: &str) -> Option<BundleState> {
    match value {
        "CREATED" => Some(BundleState::Created),
        "EXPORTING" => Some(BundleState::Exporting),
        "INSPECTING" => Some(BundleState::Inspecting),
        "VERIFYING" => Some(BundleState::Verifying),
        "PLANNED" => Some(BundleState::Planned),
        "IMPORTING" => Some(BundleState::Importing),
        "COMPLETED" => Some(BundleState::Completed),
        "FAILED" => Some(BundleState::Failed),
        "CANCELLED" => Some(BundleState::Cancelled),
        _ => None,
    }
}

fn parse_bundle_direction(value: &str) -> Option<BundleDirection> {
    match value {
        "EXPORT" => Some(BundleDirection::Export),
        "IMPORT" => Some(BundleDirection::Import),
        _ => None,
    }
}

fn json_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let rest = json.split_once(&needle)?.1;
    if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"').map(|(value, _)| value)
    } else {
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        Some(&rest[..end])
    }
}

fn parse_stored_job(state_json: &str) -> Result<StoredBundleJob, ApiError> {
    let state = json_field(state_json, "state")
        .and_then(parse_bundle_state)
        .ok_or_else(|| {
            ApiError::new(
                "BUNDLE_JOB_CORRUPT",
                ErrorCategory::Internal,
                "stored bundle job has invalid state",
            )
        })?;
    let version = json_field(state_json, "version")
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| {
            ApiError::new(
                "BUNDLE_JOB_CORRUPT",
                ErrorCategory::Internal,
                "stored bundle job has invalid version",
            )
        })?;
    let direction = json_field(state_json, "direction").and_then(parse_bundle_direction);
    Ok(StoredBundleJob {
        state,
        version,
        direction,
    })
}

fn job_json(job: &BundleJob) -> String {
    let links: Vec<String> = job
        .link_closure
        .iter()
        .map(|l| json_str(l.as_str()))
        .collect();
    format!(
        "{{\"bundle_id\":\"{}\",\"repository_id\":\"{}\",\"direction\":\"{}\",\"branch_id\":{},\"revision\":{},\"link_closure\":[{}],\"state\":\"{}\",\"version\":{}}}",
        escape(job.id.as_str()),
        escape(job.repository_id.as_str()),
        if job.direction == BundleDirection::Export { "EXPORT" } else { "IMPORT" },
        job.branch_id.as_ref().map(|b| json_str(b.as_str())).unwrap_or_else(|| "null".into()),
        job.revision.as_ref().map(|r| json_str(r.as_str())).unwrap_or_else(|| "null".into()),
        links.join(","),
        job.state.as_str(),
        job.version
    )
}

fn bundle_terminal(state: BundleState) -> bool {
    matches!(
        state,
        BundleState::Completed | BundleState::Failed | BundleState::Cancelled
    )
}

fn job_error(id: &str, detail: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        "BUNDLE_JOB_ERROR",
        ErrorCategory::Conflict,
        format!("bundle job {id}: {detail}"),
    )
}

impl JobSink {
    fn open(p: &Parsed, id: &str) -> Result<Self, ApiError> {
        let store = open_store(p)?;
        let record = store.get_aggregate("bundle", id).map_err(map_store_error)?;
        let rev = record.as_ref().map(|r| r.version).unwrap_or(0);
        let existing = match record {
            Some(r) => Some(parse_stored_job(&r.state_json)?),
            None => None,
        };
        Ok(Self {
            store,
            id: id.to_string(),
            rev,
            existing,
        })
    }

    fn save(&mut self, job: &BundleJob) -> Result<(), ApiError> {
        self.rev = self
            .store
            .save_aggregate("bundle", &self.id, self.rev, &job_json(job))
            .map_err(map_store_error)?;
        Ok(())
    }
}

fn advance_import_job(
    sink: &mut JobSink,
    job: &mut BundleJob,
    input: &str,
    map_bundle_err: &impl Fn(lo_bundle::BundleError) -> ApiError,
) -> Result<(), ApiError> {
    if job.state == BundleState::Created {
        job.transition(job.version, BundleState::Inspecting)
            .map_err(|e| job_error(job.id.as_str(), e))?;
        sink.save(job)?;
    }
    if job.state == BundleState::Inspecting {
        let verify = BundleReader::open(Path::new(input), BundleLimits::default())
            .and_then(|reader| reader.verify_all().map(|_| ()));
        if let Err(e) = verify {
            let err = map_bundle_err(e);
            if let Ok(_) = job.transition(job.version, BundleState::Failed) {
                let _ = sink.save(job);
            }
            return Err(err);
        }
        job.transition(job.version, BundleState::Verifying)
            .map_err(|e| job_error(job.id.as_str(), e))?;
        sink.save(job)?;
    }
    while job.state != BundleState::Importing {
        let next = match job.state {
            BundleState::Verifying => BundleState::Planned,
            BundleState::Planned => BundleState::Importing,
            other => {
                return Err(job_error(
                    job.id.as_str(),
                    format!("cannot resume from {}", other.as_str()),
                ))
            }
        };
        job.transition(job.version, next)
            .map_err(|e| job_error(job.id.as_str(), e))?;
        sink.save(job)?;
    }
    Ok(())
}

pub(crate) fn bundle_cmd(p: &Parsed) -> Result<String, ApiError> {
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
                    compression: "zstd".to_string(),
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
                volumes: vec![],
            };
            let path = PathBuf::from(out);
            let job_id =
                BundleId::parse(bundle_id.clone()).map_err(|e| job_error(&bundle_id, e))?;
            let repo_id = RepoId::parse("lo-cli").map_err(|e| job_error(&bundle_id, e))?;
            let branch = p
                .branch
                .clone()
                .unwrap_or_else(|| "refs/heads/main".into())
                .replace('/', "-");
            let branch_id = BranchId::parse(branch).map_err(|e| job_error(&bundle_id, e))?;
            let revision = p.new_head.clone().unwrap_or_else(|| "rev-1".into());
            let revision_id = RevisionId::parse(revision).map_err(|e| job_error(&bundle_id, e))?;
            let mut sink = JobSink::open(p, &bundle_id)?;
            let fresh = BundleJob::new_export(job_id, repo_id, branch_id, revision_id);
            let mut job = match &sink.existing {
                Some(stored) if bundle_terminal(stored.state) => fresh,
                Some(stored)
                    if stored.direction == Some(BundleDirection::Export)
                        && stored.state == BundleState::Created =>
                {
                    fresh
                }
                Some(stored)
                    if stored.direction == Some(BundleDirection::Export)
                        && stored.state == BundleState::Exporting =>
                {
                    let mut resumed = fresh.clone();
                    resumed.state = BundleState::Exporting;
                    resumed.version = stored.version;
                    resumed
                }
                Some(stored) => {
                    return Err(job_error(
                        &bundle_id,
                        format!(
                            "busy in state {} ({:?})",
                            stored.state.as_str(),
                            stored.direction
                        ),
                    ));
                }
                None => fresh,
            };
            if job.state == BundleState::Created {
                job.bind_export_links(job.version, Vec::new())
                    .map_err(|e| job_error(job.id.as_str(), e))?;
                job.transition(job.version, BundleState::Exporting)
                    .map_err(|e| job_error(job.id.as_str(), e))?;
                sink.save(&job)?;
            }
            let index =
                match BundleWriter::write(&path, &manifest, &objects, &BundleLimits::default()) {
                    Ok(index) => index,
                    Err(e) => {
                        if let Ok(_) = job.transition(job.version, BundleState::Failed) {
                            let _ = sink.save(&job);
                        }
                        return Err(map_bundle_err(e));
                    }
                };
            job.transition(job.version, BundleState::Completed)
                .map_err(|e| job_error(job.id.as_str(), e))?;
            sink.save(&job)?;
            Ok(format!("{{\"exported\":true,\"output\":\"{}\",\"bundle_id\":\"{}\",\"objects\":{},\"index_entries\":{},\"job_state\":\"{}\"}}",
                escape(out), escape(&bundle_id), manifest.objects.len(), index.entries.values().map(|v| v.len()).sum::<usize>(), job.state.as_str()))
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
            let manifest_bundle_id = BundleReader::open(Path::new(input), BundleLimits::default())
                .map_err(map_bundle_err)?
                .manifest
                .bundle_id
                .clone();
            let job_id = BundleId::parse(manifest_bundle_id.clone())
                .map_err(|e| job_error(&manifest_bundle_id, e))?;
            let repo_id = RepoId::parse("lo-cli").map_err(|e| job_error(&manifest_bundle_id, e))?;
            let mut sink = JobSink::open(p, &manifest_bundle_id)?;
            let fresh = BundleJob::new_import(job_id, repo_id);
            let mut job = match &sink.existing {
                Some(stored)
                    if stored.direction == Some(BundleDirection::Import)
                        && !bundle_terminal(stored.state) =>
                {
                    let mut resumed = fresh.clone();
                    resumed.state = stored.state;
                    resumed.version = stored.version;
                    resumed
                }
                Some(stored)
                    if stored.direction == Some(BundleDirection::Export)
                        && !bundle_terminal(stored.state) =>
                {
                    return Err(job_error(
                        &manifest_bundle_id,
                        format!("busy with export job in state {}", stored.state.as_str()),
                    ));
                }
                _ => fresh,
            };
            advance_import_job(&mut sink, &mut job, input, &map_bundle_err)?;
            let importer = BundleImporter::new(&root);
            let report = match importer.import(Path::new(input), &[upd], BundleLimits::default()) {
                Ok(report) => report,
                Err(e) => {
                    if let Ok(_) = job.transition(job.version, BundleState::Failed) {
                        let _ = sink.save(&job);
                    }
                    return Err(map_bundle_err(e));
                }
            };
            job.transition(job.version, BundleState::Completed)
                .map_err(|e| job_error(job.id.as_str(), e))?;
            sink.save(&job)?;
            Ok(format!("{{\"imported\":true,\"bundle_id\":\"{}\",\"root\":\"{}\",\"imported_objects\":{},\"verified_bytes\":{},\"refs_updated\":[{}],\"job_state\":\"{}\"}}",
                escape(&report.bundle_id), escape(&root.display().to_string()), report.imported_objects, report.verified_bytes,
                report.refs_updated.iter().map(|r| json_str(r)).collect::<Vec<_>>().join(","), job.state.as_str()))
        }
        "job" => {
            let id = p.bundle_id.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "bundle job requires --bundle-id <id>",
                )
            })?;
            let store = open_store(p)?;
            let record = store
                .get_aggregate("bundle", id)
                .map_err(map_store_error)?
                .ok_or_else(|| {
                    ApiError::new(
                        "BUNDLE_JOB_NOT_FOUND",
                        ErrorCategory::NotFound,
                        format!("bundle job {id} not found"),
                    )
                })?;
            Ok(record.state_json)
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
            format!("bundle requires export|inspect|verify|import|job|clone (got {other})"),
        )),
    }
}
