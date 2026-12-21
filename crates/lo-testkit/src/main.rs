use std::fs;
use std::process::ExitCode;

use lo_testkit::{
    run_fault_scenario, run_suites, BuildIdentity, CleanupDir, EvidenceKind, EvidenceStatus,
    FaultPlan,
};

fn fault_demo() -> String {
    let guard = match CleanupDir::create(std::env::temp_dir().join("lo-fault-demo")) {
        Ok(g) => g,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"{}\"}}", lo_api::escape(&e)),
    };
    let tmp_file = guard.path().join("partial.bin");
    let wrote = fs::write(&tmp_file, b"partial").is_ok();
    let plan = FaultPlan::default();
    let a = run_fault_scenario(plan.clone());
    let b = run_fault_scenario(plan);
    let repeatable = a == b;
    let path = guard.path().to_path_buf();
    drop(guard);
    let cleanup_ok = !path.exists();
    let failures: Vec<String> = a
        .failures
        .iter()
        .map(|f| format!("\"{}\"", lo_api::escape(f)))
        .collect();
    format!(
        "{{\"ok\":{},\"kind\":\"FAULT_DEMO\",\"repeatable\":{},\"cleanup_ok\":{},\"temp_written\":{},\"clock_ms\":{},\"network_calls\":{},\"fs_writes\":{},\"process_ops\":{},\"failures\":[{}]}}",
        repeatable && cleanup_ok && wrote,
        repeatable,
        cleanup_ok,
        wrote,
        a.clock_ms,
        a.network_calls,
        a.fs_writes,
        a.process_ops,
        failures.join(",")
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut suite: Option<String> = None;
    let mut real = false;
    let mut fault = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--suite" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--suite requires a value");
                    return ExitCode::from(2);
                }
                suite = Some(args[i].clone());
            }
            "--kind" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--kind requires mock|real");
                    return ExitCode::from(2);
                }
                match args[i].as_str() {
                    "mock" => real = false,
                    "real" => real = true,
                    other => {
                        eprintln!("unknown kind: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            "--fault-demo" => fault = true,
            "--help" | "-h" => {
                println!(
                    "usage: lo-conformance [--suite <name|all>] [--kind mock|real] [--fault-demo]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown option: {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    if fault {
        println!("{}", fault_demo());
        return ExitCode::SUCCESS;
    }
    let identity = BuildIdentity::from_env();
    let kind = if real {
        EvidenceKind::Real
    } else {
        EvidenceKind::Mock
    };
    if real {
        // No real device/Lore host is available to this generic runner; do
        // not invent real PASS results.
        let record = lo_testkit::real_placeholder(&identity);
        println!("{}", record.to_json());
        return ExitCode::SUCCESS;
    }
    let records = run_suites(suite.as_deref(), kind, &identity);
    let mut failed = false;
    for record in &records {
        if let Err(e) = record.validate() {
            eprintln!("evidence validation failed: {e}");
            failed = true;
        }
        if record.status != EvidenceStatus::Pass && record.status != EvidenceStatus::NotRun {
            failed = true;
        }
        println!("{}", record.to_json());
    }
    println!("{}", lo_testkit::real_placeholder(&identity).to_json());
    if failed {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    }
}
