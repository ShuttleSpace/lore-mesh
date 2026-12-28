use crate::cli::support::{parse_tokens, Parsed};
use lo_api::{ApiError, ErrorCategory};
use std::fs;

fn failed(message: impl Into<String>) -> ApiError {
    ApiError::new(
        "INVALID_WORKFLOW",
        ErrorCategory::Validation,
        message.into(),
    )
}

pub(crate) fn workflow_cmd(p: &Parsed) -> Result<String, ApiError> {
    let path = p
        .args
        .first()
        .or(p.input.as_ref())
        .ok_or_else(|| failed("workflow requires <file>"))?;
    let raw =
        fs::read_to_string(path).map_err(|e| failed(format!("cannot read workflow file: {e}")))?;
    let steps = lo_api::parse_workflow_steps(&raw).map_err(failed)?;
    let mut results = Vec::with_capacity(steps.len());
    for (index, argv) in steps.into_iter().enumerate() {
        let mut child = parse_tokens(argv).map_err(|e| failed(format!("step {index}: {e}")))?;
        if child.command == "workflow" {
            return Err(failed(format!(
                "step {index}: nested workflow is not allowed"
            )));
        }
        if child.repo.is_none() {
            child.repo = p.repo.clone();
        }
        if child.db.is_none() {
            child.db = p.db.clone();
        }
        if child.branch.is_none() {
            child.branch = p.branch.clone();
        }
        child.offline |= p.offline;
        child.non_interactive |= p.non_interactive;
        child.confirm |= p.confirm;
        child.json = false;
        child.jsonl = false;
        let result = crate::cli::commands::execute(&child).map_err(|err| {
            ApiError::new(
                "WORKFLOW_STEP_FAILED",
                err.category,
                format!("step {index} ({}): {}", child.command, err.message),
            )
        })?;
        results.push(format!("{{\"index\":{index},\"result\":{result}}}"));
    }
    Ok(format!("{{\"steps\":[{}]}}", results.join(",")))
}
