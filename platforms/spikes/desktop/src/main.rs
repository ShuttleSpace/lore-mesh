// Desktop host spike: real filesystem persistence, fsync, atomic replace, lock, restart recovery.
use std::{env, fs, io::Write, path::PathBuf, process};
fn main() {
    let args: Vec<String> = env::args().collect();
    let Some(cmd) = args.get(1) else { eprintln!("usage: lo-host-probe <roundtrip|write-crash|recover> <state-dir>"); process::exit(2) };
    let dir = PathBuf::from(args.get(2).expect("state-dir"));
    fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.txt");
    let lock = dir.join("probe.lock");
    match cmd.as_str() {
        "roundtrip" => {
            let payload = args.get(3).cloned().unwrap_or_else(|| "desktop-persisted".into());
            let tmp = dir.join("state.tmp");
            let mut f = fs::File::create(&tmp).unwrap();
            f.write_all(payload.as_bytes()).unwrap();
            f.sync_all().unwrap();
            fs::rename(&tmp, &state).unwrap();
            let read = fs::read_to_string(&state).unwrap();
            let ok = read == payload;
            println!("{{\"op\":\"roundtrip\",\"path\":\"{}\",\"persisted\":{},\"value\":\"{}\"}}", state.display(), ok, read);
            if !ok { process::exit(1) }
        }
        "write-crash" => {
            // Persist an in-progress marker, then die without cleanup callbacks.
            fs::write(&lock, "in_progress").unwrap();
            fs::write(&state, "pending").unwrap();
            println!("{{\"op\":\"write-crash\",\"phase\":\"abrupt-exit\"}}");
            std::io::stdout().flush().unwrap();
            process::exit(9);
        }
        "recover" => {
            let lock_seen = lock.exists();
            let v = fs::read_to_string(&state).unwrap_or_default();
            let ok = lock_seen && v == "pending";
            println!("{{\"op\":\"recover\",\"persisted_state\":\"{}\",\"lock_present\":{},\"recovered\":{}}}", v, lock_seen, ok);
            if !ok { process::exit(1) }
        }
        _ => process::exit(2),
    }
}
