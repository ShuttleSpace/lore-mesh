use crate::cli::support::{default_repo, json_str, Parsed};
use crate::CLI_VERSION;
use lo_api::{escape, ApiError, ErrorCategory};
use lo_bundle::{
    BundleImporter, BundleLimits, BundleManifest, BundleObject, BundleReader, BundleRevision,
    BundleWriter, ManifestObject, RefUpdate,
};
use std::fs;
use std::path::{Path, PathBuf};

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
