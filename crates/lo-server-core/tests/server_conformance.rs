use lo_server_core::{Json, ObjectStoreGatewayConfig, Server, ServerConfig};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(1);
fn tmpdir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lo-server-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
fn sha_hex(data: &[u8]) -> String {
    // use server-side same algorithm via public helper
    lo_server_core::sha256_hex(data)
}
fn legacy_state_json_from_partitioned_store(store: &lo_state_store::Store) -> String {
    let parse = lo_server_core::json::parse;
    let list = |kind: &str| -> Vec<Json> {
        store
            .list_aggregates(kind)
            .unwrap()
            .into_iter()
            .map(|r| parse(&r.state_json).unwrap())
            .collect()
    };
    let obj = |kind: &str| -> Json {
        let pairs = store
            .list_aggregates(kind)
            .unwrap()
            .into_iter()
            .map(|r| (r.aggregate_id, parse(&r.state_json).unwrap()))
            .collect();
        Json::Obj(pairs)
    };
    let (_, meta_raw) = store.load_control_state().unwrap().unwrap();
    let meta = parse(&meta_raw).unwrap();
    Json::obj(vec![
        ("identities", Json::Arr(list("control.identity"))),
        ("tokens", obj("control.token")),
        ("devices", Json::Arr(list("control.device"))),
        ("orgs", Json::Arr(list("control.org"))),
        ("teams", Json::Arr(list("control.team"))),
        ("repos", Json::Arr(list("control.repo"))),
        ("policies", Json::Arr(list("control.policy"))),
        ("approvals", Json::Arr(list("control.approval"))),
        ("refs", obj("control.ref")),
        ("capabilities", Json::Arr(list("control.capability"))),
        ("cap_tokens", obj("control.cap_token")),
        ("refresh_tokens", Json::Arr(list("control.refresh_token"))),
        ("device_auths", Json::Arr(list("control.device_auth"))),
        ("auth_codes", Json::Arr(list("control.auth_code"))),
        ("next_id", Json::Num(meta.get_i64("next_id").unwrap_or(1))),
        (
            "next_event_seq",
            Json::Num(meta.get_i64("next_event_seq").unwrap_or(1)),
        ),
        (
            "next_audit_seq",
            Json::Num(meta.get_i64("next_audit_seq").unwrap_or(1)),
        ),
    ])
    .dump()
}

struct TestServer {
    srv: Arc<Server>,
    addr: SocketAddr,
    grpc_addr: Option<SocketAddr>,
    dir: PathBuf,
    admin: String,
}
impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(tag: &str) -> TestServer {
    let dir = tmpdir(tag);
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    TestServer {
        srv,
        addr,
        grpc_addr: None,
        dir,
        admin,
    }
}

fn start_grpc(tag: &str) -> TestServer {
    let dir = tmpdir(tag);
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.grpc_bind = Some("127.0.0.1:0".into());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let grpc_listener = srv.bind_grpc().unwrap();
    let grpc_addr = grpc_listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let g = Arc::clone(&srv);
    thread::spawn(move || g.serve_grpc(grpc_listener));
    let admin = srv.admin_token().to_string();
    TestServer {
        srv,
        addr,
        grpc_addr: Some(grpc_addr),
        dir,
        admin,
    }
}

fn raw(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &[u8],
    extra: &[(&str, &str)],
) -> (u16, BTreeMap<String, String>, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut data = Vec::new();
    stream.read_to_end(&mut data).unwrap();
    let pos = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&data[..pos]).to_string();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    (status, headers, data[pos + 4..].to_vec())
}
fn call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &Json,
) -> (u16, Json) {
    let bytes = if method == "GET" {
        vec![]
    } else {
        body.dump().into_bytes()
    };
    let (status, _, out) = raw(addr, method, path, token, &bytes, &[]);
    let parsed = if out.is_empty() {
        Json::Null
    } else {
        lo_server_core::json::parse(std::str::from_utf8(&out).unwrap()).unwrap()
    };
    (status, parsed)
}
fn bearer(s: &str) -> Option<&str> {
    Some(s)
}
fn create_identity(
    t: &TestServer,
    issuer: &str,
    subject: &str,
    scopes: Vec<&str>,
) -> (String, String) {
    let b = Json::obj(vec![
        ("issuer", Json::s(issuer)),
        ("subject", Json::s(subject)),
        (
            "scopes",
            Json::Arr(scopes.into_iter().map(Json::s).collect()),
        ),
    ]);
    let (st, out) = call(t.addr, "POST", "/v1/identities", bearer(&t.admin), &b);
    assert_eq!(st, 201, "{}", out.dump());
    (
        out.get_obj("identity")
            .unwrap()
            .get_str("identity_id")
            .unwrap()
            .to_string(),
        out.get_str("token").unwrap().to_string(),
    )
}
fn create_repo(t: &TestServer, token: &str, name: &str) -> String {
    let (st, out) = call(
        t.addr,
        "POST",
        "/v1/repositories",
        Some(token),
        &Json::obj(vec![("name", Json::s(name))]),
    );
    assert_eq!(st, 201, "{}", out.dump());
    out.get_str("repo_id").unwrap().to_string()
}

#[test]
fn health_openapi_and_secure_config() {
    let t = start("health");
    let (st, out) = call(t.addr, "GET", "/health", None, &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(out.get_str("status"), Some("ok"));
    assert_eq!(out.get_str("contract_version"), Some("1.0.0"));
    let (st, out) = call(t.addr, "GET", "/openapi.json", None, &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(out.get_str("openapi"), Some("3.0.3"));
    let base = ServerConfig::loopback("0.0.0.0:8787", tmpdir("cfg"));
    assert!(base
        .validate()
        .unwrap_err()
        .contains("explicit --allow-public"));
    let mut pubcfg = base.clone();
    pubcfg.allow_public = true;
    assert!(pubcfg
        .validate()
        .unwrap_err()
        .contains("TLS certificate/key or explicit trusted reverse proxies"));
    let mut proxied = pubcfg.clone();
    proxied.trusted_proxies = vec!["10.0.0.0/8".into()];
    assert!(proxied.validate().is_ok());
    let mut badproxy = pubcfg.clone();
    badproxy.trusted_proxies = vec!["not-an-ip".into()];
    assert!(badproxy.validate().is_err());
    let mut tls = pubcfg.clone();
    tls.tls_cert = Some(PathBuf::from("/nonexistent/cert.pem"));
    tls.tls_key = Some(PathBuf::from("/nonexistent/key.pem"));
    assert!(tls.validate().unwrap_err().contains("cannot read"));
    let d = tmpdir("pem");
    let cert = d.join("cert.pem");
    let key = d.join("key.pem");
    std::fs::write(&cert, "garbage").unwrap();
    std::fs::write(
        &key,
        "-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----",
    )
    .unwrap();
    tls.tls_cert = Some(cert.clone());
    tls.tls_key = Some(key.clone());
    assert!(tls
        .validate()
        .unwrap_err()
        .contains("not a PEM CERTIFICATE"));
    std::fs::write(&cert, include_bytes!("fixtures/tls_cert.pem")).unwrap();
    std::fs::write(&key, include_bytes!("fixtures/tls_key.pem")).unwrap();
    assert!(tls.validate().is_ok());
    // loopback is allowed without flags
    assert!(ServerConfig::loopback("127.0.0.1:8787", d)
        .validate()
        .is_ok());
}

#[test]
fn authz_identity_device_revocation_and_audit() {
    let t = start("authz");
    let admin = t.admin.clone();
    let (st, _) = call(t.addr, "GET", "/v1/repositories", None, &Json::Null);
    assert_eq!(st, 401);
    // alice lacks repo:create
    let (_, alice_tok) = create_identity(&t, "https://idp.example", "alice", vec!["events:read"]);
    let (st, out) = call(
        t.addr,
        "POST",
        "/v1/repositories",
        Some(&alice_tok),
        &Json::obj(vec![("name", Json::s("nope"))]),
    );
    assert_eq!(st, 403, "{}", out.dump());
    let repo = create_repo(&t, &admin, "alpha");
    let (_, bob_tok) = create_identity(
        &t,
        "https://idp.example",
        "bob",
        vec![&format!("repo:write:{repo}")],
    );
    let (st, _) = call(
        t.addr,
        "POST",
        "/v1/repositories",
        Some(&bob_tok),
        &Json::obj(vec![("name", Json::s("beta"))]),
    );
    assert_eq!(st, 403); // repo:create still required
                         // duplicate issuer+subject rejected
    let dup = Json::obj(vec![
        ("issuer", Json::s("https://idp.example")),
        ("subject", Json::s("bob")),
    ]);
    let (st, _) = call(t.addr, "POST", "/v1/identities", Some(&admin), &dup);
    assert_eq!(st, 409);
    // device pairing + revoke
    let (st, dev) = call(
        t.addr,
        "POST",
        "/v1/devices",
        Some(&alice_tok),
        &Json::obj(vec![("subject", Json::s("alice"))]),
    );
    assert_eq!(st, 201, "{}", dev.dump());
    let did = dev
        .get_obj("device")
        .unwrap()
        .get_str("device_id")
        .unwrap()
        .to_string();
    let dev_tok = dev.get_str("device_token").unwrap().to_string();
    let (st, who) = call(t.addr, "GET", "/v1/whoami", Some(&dev_tok), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    let (st, _) = call(
        t.addr,
        "POST",
        &format!("/v1/devices/{did}/revoke"),
        Some(&admin),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 200);
    let (st, out) = call(t.addr, "GET", "/v1/whoami", Some(&dev_tok), &Json::Null);
    assert_eq!(st, 403, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("DEVICE_REVOKED")
    );
    // revoke bob identity: token immediately rejected
    let (st, ident_json) = call(t.addr, "GET", "/v1/identities", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    let bob_id = ident_json
        .get_arr("items")
        .unwrap()
        .iter()
        .find(|i| i.get_str("subject") == Some("bob"))
        .unwrap()
        .get_str("identity_id")
        .unwrap()
        .to_string();
    let (st, _) = call(
        t.addr,
        "POST",
        &format!("/v1/identities/{bob_id}/revoke"),
        Some(&admin),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 200);
    let (st, out) = call(t.addr, "GET", "/v1/whoami", Some(&bob_tok), &Json::Null);
    assert_eq!(st, 403);
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("ACCOUNT_REVOKED")
    );
    // audit chain intact and contains required fields
    let (st, ver) = call(t.addr, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(ver.get_bool("valid"), Some(true));
    let (st, audit) = call(t.addr, "GET", "/v1/audit/events", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    let items = audit.get_arr("items").unwrap();
    assert!(items.len() >= 4);
    for rec in items {
        for field in [
            "actor",
            "actor_kind",
            "device_id",
            "operation",
            "resource",
            "result",
            "trace_id",
            "prev_hash",
            "hash",
        ] {
            assert!(rec.get(field).is_some(), "missing {field}");
        }
    }
    // non-admin cannot read audit
    let (st, _) = call(
        t.addr,
        "GET",
        "/v1/audit/events",
        Some(&alice_tok),
        &Json::Null,
    );
    assert_eq!(st, 403);
    // unknown route JSON error
    let (st, out) = call(t.addr, "GET", "/v1/nope", Some(&admin), &Json::Null);
    assert_eq!(st, 404);
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("NOT_FOUND")
    );
}

#[test]
fn policy_approval_bound_publish_cas_and_revocation_recheck() {
    let t = start("policy");
    let admin = t.admin.clone();
    let repo = create_repo(&t, &admin, "policy-repo");
    let (alice_id, alice) =
        create_identity(&t, "idp", "alice", vec![&format!("repo:write:{repo}")]);
    let (_bob_id, bob) = create_identity(&t, "idp", "bob", vec![&format!("repo:write:{repo}")]);
    let (charlie_id, charlie) =
        create_identity(&t, "idp", "charlie", vec![&format!("repo:write:{repo}")]);
    let _ = alice_id;
    // policy v1 requires 2 approvals
    let (st, pol) = call(
        t.addr,
        "PUT",
        &format!("/v1/repositories/{repo}/policies/main"),
        Some(&admin),
        &Json::obj(vec![
            ("required_approvals", Json::Num(2)),
            ("require_cas", Json::Bool(true)),
        ]),
    );
    assert_eq!(st, 200, "{}", pol.dump());
    assert_eq!(pol.get_i64("policy_version"), Some(1));
    let future = now() + 600;
    let mk = |tok: &str, rev: &str| -> String {
        let (st, a) = call(
            t.addr,
            "POST",
            &format!("/v1/repositories/{repo}/approvals"),
            Some(tok),
            &Json::obj(vec![
                ("branch", Json::s("main")),
                ("revision", Json::s(rev)),
                ("expires_at", Json::Num(future)),
            ]),
        );
        assert_eq!(st, 201, "{}", a.dump());
        a.get_str("approval_id").unwrap().to_string()
    };
    let a1 = mk(&alice, "rev-1");
    let b1 = mk(&bob, "rev-1");
    let c1 = mk(&charlie, "rev-1");
    let publish =
        |head: &str, expected: &str, new_head: &str, ids: Vec<&str>, tok: &str| -> (u16, Json) {
            let b = Json::obj(vec![
                ("branch", Json::s("main")),
                ("expected_head", Json::s(expected)),
                ("new_head", Json::s(new_head)),
                ("policy_version", Json::Num(1)),
                (
                    "approval_ids",
                    Json::Arr(ids.into_iter().map(Json::s).collect()),
                ),
            ]);
            call(
                t.addr,
                "POST",
                &format!("/v1/repositories/{repo}/publish"),
                Some(tok),
                &b,
            )
        };
    // one approval insufficient
    let (st, out) = publish("", "", "rev-1", vec![&a1], &alice);
    assert_eq!(st, 403, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("APPROVAL_REQUIRED")
    );
    // missing expected_head rejected
    let (st, _) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&alice),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("new_head", Json::s("rev-1")),
        ]),
    );
    assert_eq!(st, 428);
    // valid publish with 2 distinct approvals
    let (st, out) = publish("", "", "rev-1", vec![&a1, &b1], &alice);
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_str("head"), Some("rev-1"));
    // stale CAS rejected
    let (st, out) = publish("", "", "rev-2", vec![&a1, &b1], &alice);
    assert_eq!(st, 409, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("CAS_CONFLICT")
    );
    // policy version bump invalidates old approvals
    let (st, pol2) = call(
        t.addr,
        "PUT",
        &format!("/v1/repositories/{repo}/policies/main"),
        Some(&admin),
        &Json::obj(vec![
            ("required_approvals", Json::Num(2)),
            ("require_cas", Json::Bool(true)),
        ]),
    );
    assert_eq!(st, 200);
    assert_eq!(pol2.get_i64("policy_version"), Some(2));
    let a2 = mk(&alice, "rev-2"); // binds v2
    let b2 = mk(&bob, "rev-2");
    // old approval IDs still bound to v1
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&alice),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("rev-1")),
            ("new_head", Json::s("rev-2")),
            ("policy_version", Json::Num(2)),
            ("approval_ids", Json::Arr(vec![Json::s(&a1), Json::s(&b1)])),
        ]),
    );
    assert_eq!(st, 409, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("APPROVAL_INVALID")
    );
    // revoke b2 -> invalid
    let (st, _) = call(
        t.addr,
        "POST",
        &format!("/v1/approvals/{b2}/revoke"),
        Some(&bob),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 200);
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&alice),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("rev-1")),
            ("new_head", Json::s("rev-2")),
            ("policy_version", Json::Num(2)),
            ("approval_ids", Json::Arr(vec![Json::s(&a2), Json::s(&b2)])),
        ]),
    );
    assert_eq!(st, 409, "{}", out.dump());
    // revoked approver identity rejected even with active approval
    let c2 = mk(&charlie, "rev-2");
    let (st, _) = call(
        t.addr,
        "POST",
        &format!("/v1/identities/{charlie_id}/revoke"),
        Some(&admin),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 200);
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&alice),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("rev-1")),
            ("new_head", Json::s("rev-2")),
            ("policy_version", Json::Num(2)),
            ("approval_ids", Json::Arr(vec![Json::s(&a2), Json::s(&c2)])),
        ]),
    );
    assert_eq!(st, 409, "{}", out.dump());
    // revoked approver cannot mint approvals
    let (st, _) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/approvals"),
        Some(&charlie),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("revision", Json::s("rev-2")),
            ("expires_at", Json::Num(now() + 2)),
        ]),
    );
    assert_eq!(st, 403);
    // expired approval rejected
    let exp_b = {
        let (st, a) = call(
            t.addr,
            "POST",
            &format!("/v1/repositories/{repo}/approvals"),
            Some(&bob),
            &Json::obj(vec![
                ("branch", Json::s("main")),
                ("revision", Json::s("rev-2")),
                ("expires_at", Json::Num(now() + 2)),
            ]),
        );
        assert_eq!(st, 201);
        a.get_str("approval_id").unwrap().to_string()
    };
    thread::sleep(Duration::from_millis(2200));
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&alice),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("rev-1")),
            ("new_head", Json::s("rev-2")),
            ("policy_version", Json::Num(2)),
            (
                "approval_ids",
                Json::Arr(vec![Json::s(&a2), Json::s(&exp_b)]),
            ),
        ]),
    );
    assert_eq!(st, 409, "{}", out.dump());
    // valid fresh pair publishes rev-2
    let b3 = mk(&bob, "rev-2");
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&alice),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("rev-1")),
            ("new_head", Json::s("rev-2")),
            ("policy_version", Json::Num(2)),
            ("approval_ids", Json::Arr(vec![Json::s(&a2), Json::s(&b3)])),
        ]),
    );
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_str("head"), Some("rev-2"));
    // ref update event present and sequence monotonic
    let (st, evs) = call(t.addr, "GET", "/v1/events", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    let items = evs.get_arr("items").unwrap();
    let mut last = 0i64;
    for e in items {
        let seq = e.get_i64("seq").unwrap();
        assert!(seq > last);
        last = seq;
    }
    let (st, ver) = call(t.addr, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(ver.get_bool("valid"), Some(true));
}

#[test]
fn transfer_capability_window_dedupe_hash_limits_and_confirmation() {
    let t = start("transfer");
    let admin = t.admin.clone();
    let repo = create_repo(&t, &admin, "transfer-repo");
    let (_aid, alice) = create_identity(&t, "idp", "alice", vec![&format!("repo:write:{repo}")]);
    let (_bid, bob) = create_identity(&t, "idp", "bob", vec![&format!("repo:write:{repo}")]);
    let (st, cap) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/capabilities"),
        Some(&alice),
        &Json::obj(vec![
            ("direction", Json::s("upload")),
            (
                "objects",
                Json::Arr(vec![Json::s("obj-1"), Json::s("obj-2")]),
            ),
            ("max_bytes", Json::Num(64)),
            ("ttl_seconds", Json::Num(60)),
            ("operation_id", Json::s("op-transfer")),
        ]),
    );
    assert_eq!(st, 201, "{}", cap.dump());
    let cap_token = cap.get_str("capability_token").unwrap().to_string();
    assert!(cap.get("token_hash").is_none());
    // wrong subject cannot use capability
    let (st, out) = call(
        t.addr,
        "POST",
        "/v1/transfer/sessions",
        Some(&bob),
        &Json::obj(vec![("capability_token", Json::s(&cap_token))]),
    );
    assert_eq!(st, 403, "{}", out.dump());
    let (st, sess) = call(
        t.addr,
        "POST",
        "/v1/transfer/sessions",
        Some(&alice),
        &Json::obj(vec![("capability_token", Json::s(&cap_token))]),
    );
    assert_eq!(st, 201, "{}", sess.dump());
    let sid = sess.get_str("session_id").unwrap().to_string();
    assert_eq!(sess.get_str("state"), Some("QUEUED"));
    let sessions_file = t.dir.join("sessions.json");
    assert!(std::fs::read_to_string(&sessions_file)
        .unwrap()
        .contains(&sid));
    let store = lo_state_store::Store::open(&t.dir.join("state.db")).unwrap();
    let (_, raw_state) = store.load_control_state().unwrap().unwrap();
    assert!(!raw_state.contains("\"sessions\""));
    let send = |fid: &str, seq: i64, obj: &str, data: &[u8], hash: &str| -> (u16, Json) {
        let (st, _, out) = raw(
            t.addr,
            "POST",
            &format!("/v1/transfer/sessions/{sid}/frames"),
            Some(&alice),
            data,
            &[
                ("x-frame-id", fid),
                ("x-sequence-no", &seq.to_string()),
                ("x-object-id", obj),
                ("x-sha256", hash),
            ],
        );
        let j = if out.is_empty() {
            Json::Null
        } else {
            lo_server_core::json::parse(std::str::from_utf8(&out).unwrap()).unwrap()
        };
        (st, j)
    };
    let h1 = sha_hex(b"hello");
    let (st, out) = send("f1", 1, "obj-1", b"hello", &h1);
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_str("state"), Some("HASH_VERIFIED"));
    assert_eq!(out.get_i64("received_bytes"), Some(5));
    // duplicate frame id idempotent, no byte double count
    let (st, out) = send("f1", 1, "obj-1", b"hello", &h1);
    assert_eq!(st, 200);
    assert_eq!(out.get_bool("duplicate"), Some(true));
    // same frame id with different content must conflict, not silently replay
    let (st, out) = send("f1", 1, "obj-1", b"tampered", &sha_hex(b"tampered"));
    assert_eq!(st, 409, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("IDEMPOTENCY_CONFLICT")
    );
    // same frame id with different sequence must also conflict
    let (st, out) = send("f1", 2, "obj-1", b"hello", &h1);
    assert_eq!(st, 409, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("IDEMPOTENCY_CONFLICT")
    );
    let (st, sess2) = call(
        t.addr,
        "GET",
        &format!("/v1/transfer/sessions/{sid}"),
        Some(&alice),
        &Json::Null,
    );
    assert_eq!(st, 200);
    assert_eq!(sess2.get_i64("received_bytes"), Some(5));
    // flow window violation
    let (st, out) = send("f20", 20, "obj-2", b"x", &sha_hex(b"x"));
    assert_eq!(st, 429, "{}", out.dump());
    let err = out.get_obj("error").unwrap();
    assert_eq!(err.get_str("code"), Some("BACKPRESSURE"));
    assert_eq!(err.get_bool("retryability"), Some(true));
    // bad hash rejected and not counted
    let (st, out) = send("f2bad", 2, "obj-2", b"world", &sha_hex(b"other"));
    assert_eq!(st, 400, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("HASH_MISMATCH")
    );
    // object outside capability scope
    let (st, _) = send("f3", 2, "obj-9", b"world", &sha_hex(b"world"));
    assert_eq!(st, 403);
    // max payload enforced (>1MiB)
    let big = vec![7u8; 1024 * 1024 + 1];
    let (st, out) = send("fbig", 2, "obj-2", &big, &sha_hex(&big));
    assert_eq!(st, 413, "{}", out.dump());
    // complete before all objects verified
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/transfer/sessions/{sid}/complete"),
        Some(&alice),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 409, "{}", out.dump());
    // byte limit: 64 max, 5+65 > 64
    let big2 = vec![3u8; 65];
    let (st, out) = send("f4", 2, "obj-2", &big2, &sha_hex(&big2));
    assert_eq!(st, 413, "{}", out.dump());
    // second object fits then complete
    let (st, out) = send("f2", 2, "obj-2", b"world", &sha_hex(b"world"));
    assert_eq!(st, 200, "{}", out.dump());
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/transfer/sessions/{sid}/complete"),
        Some(&alice),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_str("state"), Some("REGISTERED"));
    // expired capability rejected
    let (st, cap2) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/capabilities"),
        Some(&alice),
        &Json::obj(vec![
            ("direction", Json::s("upload")),
            ("objects", Json::Arr(vec![Json::s("obj-1")])),
            ("max_bytes", Json::Num(64)),
            ("ttl_seconds", Json::Num(1)),
            ("operation_id", Json::s("op-expire")),
        ]),
    );
    assert_eq!(st, 201);
    thread::sleep(Duration::from_millis(1150));
    let (st, out) = call(
        t.addr,
        "POST",
        "/v1/transfer/sessions",
        Some(&alice),
        &Json::obj(vec![(
            "capability_token",
            Json::s(cap2.get_str("capability_token").unwrap()),
        )]),
    );
    assert_eq!(st, 403, "{}", out.dump());
    assert_eq!(
        out.get_obj("error").unwrap().get_str("code"),
        Some("CAPABILITY_EXPIRED")
    );
    let (st, ver) = call(t.addr, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(ver.get_bool("valid"), Some(true));
}

#[test]
fn sse_replay_live_and_last_event_id() {
    let t = start("sse");
    let admin = t.admin.clone();
    let _repo = create_repo(&t, &admin, "sse-repo");
    // initial replay since 0 includes repository.created
    let mut stream = TcpStream::connect(t.addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req = format!("GET /v1/events/stream?since=0 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {admin}\r\nLast-Event-ID: 0\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut headers = Vec::new();
    let mut b = [0u8; 1];
    while !headers.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut b).unwrap();
        headers.push(b[0]);
    }
    let head = String::from_utf8_lossy(&headers);
    assert!(head.contains("text/event-stream"));
    // read until a complete event block
    let mut data = Vec::new();
    while !String::from_utf8_lossy(&data).contains("\n\n") {
        stream.read_exact(&mut b).unwrap();
        data.push(b[0]);
    }
    let text = String::from_utf8_lossy(&data).to_string();
    assert!(text.contains("id: evt-1"), "{text}");
    assert!(text.contains("event: repository.created"), "{text}");
    assert!(text.contains("\"seq\":1"), "{text}");
    drop(stream);
    // live event delivered while stream open
    let mut live = TcpStream::connect(t.addr).unwrap();
    live.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let req = format!("GET /v1/events/stream?since=1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {admin}\r\n\r\n");
    live.write_all(req.as_bytes()).unwrap();
    let mut h = Vec::new();
    let mut b = [0u8; 1];
    while !h.ends_with(b"\r\n\r\n") {
        live.read_exact(&mut b).unwrap();
        h.push(b[0]);
    }
    // trigger a new event in another connection
    let (st, _) = call(
        t.addr,
        "POST",
        "/v1/orgs",
        Some(&admin),
        &Json::obj(vec![("name", Json::s("org-live"))]),
    );
    assert_eq!(st, 201);
    let mut d = Vec::new();
    while !String::from_utf8_lossy(&d).contains("\n\n") {
        live.read_exact(&mut b).unwrap();
        d.push(b[0]);
    }
    let txt = String::from_utf8_lossy(&d).to_string();
    assert!(
        txt.contains("event: org.created") || txt.contains("event: repository"),
        "{txt}"
    );
    // unauthorized SSE rejected
    let (st, _, out) = raw(t.addr, "GET", "/v1/events/stream", None, &[], &[]);
    assert_eq!(st, 401);
    assert!(!out.is_empty());
    // non events:read rejected
    let (_, tok) = create_identity(&t, "idp", "plain", vec![]);
    let (st, _, _) = raw(t.addr, "GET", "/v1/events/stream", Some(&tok), &[], &[]);
    assert_eq!(st, 403);
}

#[test]
fn legacy_state_json_migrates_to_sqlite_single_authority() {
    let dir = tmpdir("legacy-source");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv1 = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv1.admin_token().to_string();
    let listener = srv1.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv1);
    thread::spawn(move || s.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv1),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let (_id, tok) = create_identity(&t, "idp", "legacy-user", vec!["repo:create"]);
    let repo = create_repo(&t, &tok, "legacy-repo");
    let raw = {
        let store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
        legacy_state_json_from_partitioned_store(&store)
    };
    // Build a clean legacy deployment directory with only state.json + audit files.
    let legacy_dir = tmpdir("legacy-only");
    for name in [
        "audit.jsonl",
        "admin.token",
        "audit-signing.key",
        "audit-checkpoint.json",
    ] {
        if dir.join(name).is_file() {
            std::fs::copy(dir.join(name), legacy_dir.join(name)).unwrap();
        }
    }
    std::fs::write(legacy_dir.join("state.json"), raw).unwrap();
    assert!(!legacy_dir.join("state.db").exists());
    let cfg2 = ServerConfig::loopback("127.0.0.1:0", legacy_dir.clone());
    let srv2 = Arc::new(Server::new(cfg2.clone()).unwrap());
    assert_eq!(srv2.admin_token(), admin);
    assert!(
        !legacy_dir.join("state.json").exists(),
        "legacy state.json must be removed after migration"
    );
    assert!(legacy_dir.join("state.db").exists());
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::clone(&srv2);
    thread::spawn(move || s2.serve(listener2));
    let (st, repo_out) = call(
        addr2,
        "GET",
        &format!("/v1/repositories/{repo}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", repo_out.dump());
    // Ambiguous dual authority must fail closed.
    std::fs::write(legacy_dir.join("state.json"), "{}").unwrap();
    assert!(Server::new(cfg2).is_err());
}

#[test]
fn persistence_restart_revocation_and_audit_tamper_detection() {
    let dir = tmpdir("persist");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv1 = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv1.admin_token().to_string();
    let listener = srv1.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv1);
    thread::spawn(move || s.serve(listener));
    let t1 = TestServer {
        srv: Arc::clone(&srv1),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let (_id, tok) = create_identity(&t1, "idp", "persist-user", vec!["repo:create"]);
    let repo = create_repo(&t1, &tok, "persisted");
    let state_raw = std::fs::read(dir.join("state.db")).unwrap();
    assert!(!state_raw.windows(10).any(|w| w == b"\"secret\":\""));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("state.db")), 0o600);
        assert_eq!(mode(&dir.join("admin.token")), 0o600);
    }
    let (st, audit1) = call(addr, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(audit1.get_bool("valid"), Some(true));
    // simulate restart on same state dir with new port
    let srv2 = Arc::new(Server::new(cfg.clone()).unwrap());
    assert_eq!(srv2.admin_token(), admin);
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::clone(&srv2);
    thread::spawn(move || s2.serve(listener2));
    let (st, repo_out) = call(
        addr2,
        "GET",
        &format!("/v1/repositories/{repo}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", repo_out.dump());
    let (st, who) = call(addr2, "GET", "/v1/whoami", Some(&tok), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    // revocation persists
    let id = who.get_str("identity_id").unwrap().to_string();
    let (st, _) = call(
        addr2,
        "POST",
        &format!("/v1/identities/{id}/revoke"),
        Some(&admin),
        &Json::obj(vec![]),
    );
    assert_eq!(st, 200);
    let srv3 = Arc::new(Server::new(cfg).unwrap());
    let listener3 = srv3.bind().unwrap();
    let addr3 = listener3.local_addr().unwrap();
    let s3 = Arc::clone(&srv3);
    thread::spawn(move || s3.serve(listener3));
    let (st, _) = call(addr3, "GET", "/v1/whoami", Some(&tok), &Json::Null);
    assert_eq!(st, 403);
    let (st, ver) = call(addr3, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(ver.get_bool("valid"), Some(true));
    // tamper with an audit record -> next startup refuses corrupted ledger
    let audit_path = dir.join("audit.jsonl");
    let raw = std::fs::read_to_string(&audit_path).unwrap();
    let tampered = raw.replacen("\"result\":\"OK\"", "\"result\":\"DENIED\"", 1);
    assert_ne!(raw, tampered);
    std::fs::write(&audit_path, tampered).unwrap();
    assert!(Server::new(ServerConfig::loopback("127.0.0.1:0", dir.clone())).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_checkpoint_signing_and_anchor_fail_closed() {
    let dir = tmpdir("audit-sign");
    let anchor_dir = tmpdir("audit-anchor");
    let anchor = anchor_dir.join("anchors.jsonl");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_checkpoint_interval = 1;
    cfg.audit_anchor = Some(anchor.clone());
    let srv = Arc::new(Server::new(cfg.clone()).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = Arc::clone(&srv);
    thread::spawn(move || serving.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: srv.admin_token().to_string(),
    };
    let _ = create_identity(&t, "idp", "audit-user", vec!["repo:create"]);
    let _ = create_repo(&t, &t.admin, "audit-repo");
    let (st, ver) = call(addr, "GET", "/v1/audit/verify", Some(&t.admin), &Json::Null);
    assert_eq!(st, 200, "{}", ver.dump());
    assert_eq!(ver.get_bool("valid"), Some(true), "{}", ver.dump());
    assert_eq!(ver.get_bool("checkpoint_valid"), Some(true));
    assert_eq!(ver.get_bool("anchor_configured"), Some(true));
    assert_eq!(ver.get_bool("anchor_valid"), Some(true));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("audit-signing.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let cp_path = dir.join("audit-checkpoint.json");
    let cp_raw = std::fs::read_to_string(&cp_path).unwrap();
    assert!(cp_raw.contains("\"algorithm\":\"ed25519\""));
    assert!(cp_raw.contains("\"public_key\":\""));
    assert!(cp_raw.contains("\"signature\":\""));
    let anchor_raw = std::fs::read_to_string(&anchor).unwrap();
    assert!(anchor_raw.lines().count() >= 1);
    // Restart with the same key, checkpoint and anchor must succeed.
    assert!(Server::new(cfg.clone()).is_ok());
    // Tampered checkpoint fails closed.
    std::fs::write(&cp_path, cp_raw.replacen("ed25519", "ed25519x", 1)).unwrap();
    assert!(Server::new(cfg.clone()).is_err());
    std::fs::write(&cp_path, &cp_raw).unwrap();
    // Tampered external anchor fails closed.
    std::fs::write(&anchor, "{\"tampered\":true}\n").unwrap();
    assert!(Server::new(cfg.clone()).is_err());
    std::fs::write(&anchor, &anchor_raw).unwrap();
    // Rolled-back audit ledger (fewer records than checkpoint/anchor) fails closed.
    let audit = std::fs::read_to_string(dir.join("audit.jsonl")).unwrap();
    let truncated: String = audit
        .lines()
        .take(audit.lines().count().saturating_sub(1))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(dir.join("audit.jsonl"), truncated).unwrap();
    assert!(Server::new(cfg).is_err());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&anchor_dir);
}

#[test]
fn rejects_new_connections_at_configured_limit() {
    let dir = tmpdir("conn-limit");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir);
    cfg.max_connections = 1;
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = Arc::clone(&srv);
    std::thread::spawn(move || serving.serve(listener));
    let held = TcpStream::connect(addr).unwrap();
    // Give the accept loop time to register the held connection.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let mut second = TcpStream::connect(addr).unwrap();
    second
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    second
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut raw = Vec::new();
    let mut chunk = [0u8; 512];
    second
        .set_read_timeout(Some(std::time::Duration::from_millis(500)))
        .unwrap();
    while let Ok(n) = second.read(&mut chunk) {
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.windows(12).any(|w| w == b"MAX_CONNECTI") {
            break;
        }
    }
    let resp = String::from_utf8_lossy(&raw);
    assert!(
        resp.starts_with("HTTP/1.1 503"),
        "unexpected response: {resp}"
    );
    assert!(resp.contains("application/json"), "response={resp:?}");
    drop(held);
}

#[test]
fn tasks_create_read_and_survive_restart() {
    let dir = tmpdir("tasks");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv1 = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv1.admin_token().to_string();
    let listener = srv1.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s1 = Arc::clone(&srv1);
    thread::spawn(move || s1.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv1),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let (st, created) = call(
        addr,
        "POST",
        "/v1/tasks",
        Some(&admin),
        &Json::obj(vec![("correlation_id", Json::s("corr-task-1"))]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    let task_id = created.get_str("task_id").unwrap().to_string();
    assert_eq!(created.get_str("state"), Some("CREATED"));
    assert_eq!(created.get_str("correlation_id"), Some("corr-task-1"));

    let (st, fetched) = call(
        addr,
        "GET",
        &format!("/v1/tasks/{task_id}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", fetched.dump());
    assert_eq!(fetched.get_str("state"), Some("CREATED"));
    assert_eq!(fetched.get_str("correlation_id"), Some("corr-task-1"));

    let (st, _) = call(
        addr,
        "GET",
        "/v1/tasks/missing-task",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 404);
    let (_id, plain) = create_identity(&t, "idp", "task-plain", vec![]);
    let (st, _) = call(
        addr,
        "GET",
        &format!("/v1/tasks/{task_id}"),
        Some(&plain),
        &Json::Null,
    );
    assert_eq!(st, 403);

    let srv2 = Arc::new(Server::new(cfg.clone()).unwrap());
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::clone(&srv2);
    thread::spawn(move || s2.serve(listener2));
    let (st, restarted) = call(
        addr2,
        "GET",
        &format!("/v1/tasks/{task_id}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", restarted.dump());
    assert_eq!(restarted.get_str("state"), Some("CREATED"));
    assert_eq!(restarted.get_str("correlation_id"), Some("corr-task-1"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn server_batch_transitions_are_durable_and_idempotent() {
    let dir = tmpdir("server-batch");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv1 = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv1.admin_token().to_string();
    let listener = srv1.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s1 = Arc::clone(&srv1);
    thread::spawn(move || s1.serve(listener));
    let mut ids = Vec::new();
    for corr in ["batch-task-1", "batch-task-2"] {
        let (st, created) = call(
            addr,
            "POST",
            "/v1/tasks",
            Some(&admin),
            &Json::obj(vec![("correlation_id", Json::s(corr))]),
        );
        assert_eq!(st, 201, "{}", created.dump());
        ids.push(created.get_str("task_id").unwrap().to_string());
    }
    let batch = Json::obj(vec![
        ("operation_id", Json::s("op-batch-1")),
        ("request_hash", Json::s("hash-batch-1")),
        ("allow_partial", Json::Bool(true)),
        (
            "items",
            Json::Arr(vec![
                Json::obj(vec![
                    ("key", Json::s(&ids[0])),
                    ("payload", Json::s("VALIDATING")),
                ]),
                Json::obj(vec![
                    ("key", Json::s(&ids[1])),
                    ("payload", Json::s("RUNNING")),
                ]),
            ]),
        ),
    ]);
    let (st, first) = call(addr, "POST", "/v1/batch", Some(&admin), &batch);
    assert_eq!(st, 200, "{}", first.dump());
    assert_eq!(first.get_bool("partial"), Some(true));
    let results = first.get_arr("results").unwrap();
    assert_eq!(results[0].get_str("kind"), Some("applied"));
    assert_eq!(results[0].get_str("value"), Some("VALIDATING"));
    assert_eq!(results[1].get_str("kind"), Some("error"));
    assert_eq!(
        results[1].get("value").unwrap().get_str("code"),
        Some("INVALID_TRANSITION")
    );
    let (st, task1) = call(
        addr,
        "GET",
        &format!("/v1/tasks/{}", ids[0]),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", task1.dump());
    assert_eq!(task1.get_str("state"), Some("VALIDATING"));
    let (st, task2) = call(
        addr,
        "GET",
        &format!("/v1/tasks/{}", ids[1]),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", task2.dump());
    assert_eq!(task2.get_str("state"), Some("CREATED"));
    let (st, replay) = call(addr, "POST", "/v1/batch", Some(&admin), &batch);
    assert_eq!(st, 200, "{}", replay.dump());
    assert_eq!(replay, first);
    let mut conflicting = batch.clone();
    if let Json::Obj(fields) = &mut conflicting {
        for (k, v) in fields {
            if k == "request_hash" {
                *v = Json::s("hash-batch-other");
            }
        }
    }
    let (st, conflict) = call(addr, "POST", "/v1/batch", Some(&admin), &conflicting);
    assert_eq!(st, 409, "{}", conflict.dump());
    assert_eq!(
        conflict.get("error").unwrap().get_str("code"),
        Some("IDEMPOTENCY_CONFLICT")
    );

    let srv2 = Arc::new(Server::new(cfg).unwrap());
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::clone(&srv2);
    thread::spawn(move || s2.serve(listener2));
    let (st, durable) = call(addr2, "POST", "/v1/batch", Some(&admin), &batch);
    assert_eq!(st, 200, "{}", durable.dump());
    assert_eq!(durable, first);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn durable_domain_aggregates_track_repository_and_branch() {
    let dir = tmpdir("aggregates");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let admin = srv.admin_token().to_string();
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let t = TestServer {
        srv,
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let repo = create_repo(&t, &admin, "agg-repo");
    let (st, pol) = call(
        t.addr,
        "PUT",
        &format!("/v1/repositories/{repo}/policies/main"),
        Some(&admin),
        &Json::obj(vec![
            ("required_approvals", Json::Num(0)),
            ("require_cas", Json::Bool(true)),
        ]),
    );
    assert_eq!(st, 200, "{}", pol.dump());
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&admin),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("")),
            ("new_head", Json::s("rev-agg")),
            ("policy_version", Json::Num(1)),
            ("approval_ids", Json::Arr(vec![])),
        ]),
    );
    assert_eq!(st, 200, "{}", out.dump());
    let mut store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
    let repo_agg = store
        .get_aggregate("repository", &repo)
        .unwrap()
        .expect("repository aggregate");
    assert_eq!(repo_agg.version, 1);
    assert!(repo_agg.state_json.contains("agg-repo"));
    let branch_agg = store
        .get_aggregate("branch", &format!("{repo}/main"))
        .unwrap()
        .expect("branch aggregate");
    assert!(branch_agg.version >= 1);
    assert!(branch_agg.state_json.contains("rev-agg"));
    store
        .save_aggregate(
            "branch",
            &format!("{repo}/feature"),
            0,
            &Json::obj(vec![
                ("branch_id", Json::s(format!("{repo}:feature"))),
                ("repository_id", Json::s(repo.clone())),
                ("name", Json::s("feature")),
                ("state", Json::s("ACTIVE")),
                ("generation", Json::Num(2)),
                ("head", Json::s("rev-feature")),
            ])
            .dump(),
        )
        .unwrap();
    drop(store);
    let (st, created) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/branches"),
        Some(&admin),
        &Json::obj(vec![("name", Json::s("dev")), ("head", Json::s("rev-dev"))]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    assert_eq!(created.get_str("name"), Some("dev"));
    assert_eq!(created.get_str("head"), Some("rev-dev"));
    let (st, dup) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/branches"),
        Some(&admin),
        &Json::obj(vec![("name", Json::s("dev"))]),
    );
    assert_eq!(st, 409, "{}", dup.dump());
    assert_eq!(
        dup.get("error").unwrap().get_str("code"),
        Some("BRANCH_EXISTS")
    );
    let (st, branches) = call(
        t.addr,
        "GET",
        &format!("/v1/repositories/{repo}/branches"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", branches.dump());
    let items = branches.get_arr("items").expect("branch items");
    let names: Vec<&str> = items.iter().filter_map(|i| i.get_str("name")).collect();
    assert_eq!(names, vec!["dev", "feature", "main"]);
    let dev = items
        .iter()
        .find(|i| i.get_str("name") == Some("dev"))
        .unwrap();
    assert_eq!(dev.get_str("head"), Some("rev-dev"));
    let feature = items
        .iter()
        .find(|i| i.get_str("name") == Some("feature"))
        .unwrap();
    assert_eq!(feature.get_str("head"), Some("rev-feature"));
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn branch_heads_read_from_domain_aggregates_survive_restart() {
    let dir = tmpdir("branch-restart");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv1 = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv1.admin_token().to_string();
    let listener = srv1.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s1 = Arc::clone(&srv1);
    thread::spawn(move || s1.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv1),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let repo = create_repo(&t, &admin, "restart-repo");
    let (st, _) = call(
        t.addr,
        "PUT",
        &format!("/v1/repositories/{repo}/policies/main"),
        Some(&admin),
        &Json::obj(vec![
            ("required_approvals", Json::Num(0)),
            ("require_cas", Json::Bool(true)),
        ]),
    );
    assert_eq!(st, 200, "{}", st);
    let (st, out) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/publish"),
        Some(&admin),
        &Json::obj(vec![
            ("branch", Json::s("main")),
            ("expected_head", Json::s("")),
            ("new_head", Json::s("rev-restart")),
            ("policy_version", Json::Num(1)),
            ("approval_ids", Json::Arr(vec![])),
        ]),
    );
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_str("head"), Some("rev-restart"));

    // Restart the server on the same state directory.
    let srv2 = Arc::new(Server::new(cfg.clone()).unwrap());
    assert_eq!(srv2.admin_token(), admin);
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2_thread = Arc::clone(&srv2);
    thread::spawn(move || s2_thread.serve(listener2));
    let (st, branches) = call(
        addr2,
        "GET",
        &format!("/v1/repositories/{repo}/branches"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", branches.dump());
    let items = branches.get_arr("items").expect("branch items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].get_str("name"), Some("main"));
    assert_eq!(items[0].get_str("head"), Some("rev-restart"));

    // Domain aggregate still holds the head as source of truth.
    let store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
    let branch_agg = store
        .get_aggregate("branch", &format!("{repo}/main"))
        .unwrap()
        .expect("branch aggregate survives restart");
    assert!(branch_agg.state_json.contains("rev-restart"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repository_aggregates_are_authoritative_and_migrate_legacy_control_state() {
    let dir = tmpdir("repo-aggregate-authority");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv1 = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv1.admin_token().to_string();
    let listener = srv1.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s1 = Arc::clone(&srv1);
    thread::spawn(move || s1.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv1),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let repo1 = create_repo(&t, &admin, "aggregate-source-repo");
    let (st, dup) = call(
        t.addr,
        "POST",
        "/v1/repositories",
        Some(&admin),
        &Json::obj(vec![("name", Json::s("aggregate-source-repo"))]),
    );
    assert_eq!(st, 409, "{}", dup.dump());
    assert_eq!(
        dup.get("error").unwrap().get_str("code"),
        Some("DUPLICATE_REPO")
    );
    let (st, got) = call(
        t.addr,
        "GET",
        &format!("/v1/repositories/{repo1}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", got.dump());
    assert_eq!(got.get_str("name"), Some("aggregate-source-repo"));
    let (st, listed) = call(t.addr, "GET", "/v1/repositories", Some(&admin), &Json::Null);
    assert_eq!(st, 200, "{}", listed.dump());
    assert!(listed
        .get_arr("items")
        .unwrap()
        .iter()
        .any(|r| r.get_str("repo_id") == Some(&repo1)));

    // Inject an aggregate-only repository (no legacy control.repo entry) to prove
    // the aggregate is the source of truth on read/list/conflict-session authz.
    {
        let mut store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
        store
            .save_aggregate(
                "repository",
                "repo-agg-only",
                0,
                &Json::obj(vec![
                    ("repo_id", Json::s("repo-agg-only")),
                    ("name", Json::s("aggregate-only")),
                    ("state", Json::s("ACTIVE")),
                    ("generation", Json::Num(1)),
                    ("origin", Json::s("NATIVE")),
                    ("org_id", Json::s("org-default")),
                    ("owner_subject", Json::s(admin.clone())),
                    ("created_at", Json::Num(1)),
                ])
                .dump(),
            )
            .unwrap();
    }
    let srv2 = Arc::new(Server::new(cfg.clone()).unwrap());
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::clone(&srv2);
    thread::spawn(move || s2.serve(listener2));
    let (st, got) = call(
        addr2,
        "GET",
        "/v1/repositories/repo-agg-only",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", got.dump());
    assert_eq!(got.get_str("name"), Some("aggregate-only"));
    let (st, listed) = call(addr2, "GET", "/v1/repositories", Some(&admin), &Json::Null);
    assert_eq!(st, 200, "{}", listed.dump());
    assert!(listed
        .get_arr("items")
        .unwrap()
        .iter()
        .any(|r| r.get_str("repo_id") == Some("repo-agg-only")));
    let (st, branches) = call(
        addr2,
        "GET",
        "/v1/repositories/repo-agg-only/branches",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", branches.dump());
    let (st, conflict) = call(
        addr2,
        "POST",
        "/v1/conflict-sessions",
        Some(&admin),
        &Json::obj(vec![
            ("repository_id", Json::s("repo-agg-only")),
            ("branch_id", Json::s("main")),
            ("local", Json::s("rev-local")),
            ("remote", Json::s("rev-remote")),
        ]),
    );
    assert_eq!(st, 201, "{}", conflict.dump());
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn partitioned_control_state_uses_versioned_aggregates_and_reloads() {
    let dir = tmpdir("partitioned");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv = Arc::new(Server::new(cfg.clone()).unwrap());
    let admin = srv.admin_token().to_string();
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: admin.clone(),
    };
    let (id, tok) = create_identity(&t, "idp", "partitioned-user", vec!["repo:create"]);
    let repo = create_repo(&t, &tok, "partitioned-repo");
    let (st, _) = call(
        t.addr,
        "PUT",
        &format!("/v1/repositories/{repo}/policies/main"),
        Some(&admin),
        &Json::obj(vec![
            ("required_approvals", Json::Num(0)),
            ("require_cas", Json::Bool(true)),
        ]),
    );
    assert_eq!(st, 200);
    let store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
    let (_, raw) = store.load_control_state().unwrap().unwrap();
    assert!(raw.contains("partitioned-v1"));
    assert!(!raw.contains("identities"));
    assert!(!raw.contains("partitioned-repo"));
    let meta = store
        .get_aggregate("control.meta", "state")
        .unwrap()
        .expect("partition marker");
    assert_eq!(meta.state_json, "\"partitioned-v1\"");
    let identity = store
        .get_aggregate("control.identity", &id)
        .unwrap()
        .expect("identity aggregate");
    assert!(identity.state_json.contains("partitioned-user"));
    let repo_agg = store
        .get_aggregate("control.repo", &repo)
        .unwrap()
        .expect("repo aggregate");
    assert!(repo_agg.state_json.contains("partitioned-repo"));
    let policy_agg = store
        .get_aggregate("control.policy", &format!("{repo}\nmain"))
        .unwrap()
        .expect("policy aggregate");
    assert!(policy_agg.state_json.contains("main"));
    assert!(!store.list_aggregates("control.token").unwrap().is_empty());
    drop(store);
    let srv2 = Server::new(cfg).unwrap();
    assert_eq!(srv2.admin_token(), admin);
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::new(srv2);
    let s2_thread = Arc::clone(&s2);
    thread::spawn(move || s2_thread.serve(listener2));
    let (st, out) = call(
        addr2,
        "GET",
        &format!("/v1/repositories/{repo}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_str("name"), Some("partitioned-repo"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_key_rotation_preserves_old_checkpoints_and_anchor() {
    let dir = tmpdir("audit-rotate");
    let anchor_dir = tmpdir("audit-rotate-anchor");
    let anchor = anchor_dir.join("anchors.jsonl");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_checkpoint_interval = 1;
    cfg.audit_anchor = Some(anchor.clone());
    let srv = Arc::new(Server::new(cfg.clone()).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = Arc::clone(&srv);
    thread::spawn(move || serving.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: srv.admin_token().to_string(),
    };
    let _ = create_identity(&t, "idp", "rotate-user", vec!["repo:create"]);
    let _ = create_repo(&t, &t.admin, "rotate-repo");
    let before = std::fs::read_to_string(dir.join("audit-signing.key")).unwrap();
    let (st, out) = call(
        addr,
        "POST",
        "/v1/audit/rotate-key",
        Some(&t.admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", out.dump());
    assert_eq!(out.get_bool("rotated"), Some(true));
    let after = std::fs::read_to_string(dir.join("audit-signing.key")).unwrap();
    assert_ne!(before, after);
    assert!(dir.join("audit-keyring.json").exists());
    let (st, ver) = call(addr, "GET", "/v1/audit/verify", Some(&t.admin), &Json::Null);
    assert_eq!(st, 200, "{}", ver.dump());
    assert_eq!(ver.get_bool("valid"), Some(true), "{}", ver.dump());
    assert_eq!(ver.get_bool("checkpoint_valid"), Some(true));
    assert_eq!(ver.get_bool("anchor_valid"), Some(true));
    // Restart verifies the pre-rotation checkpoint/anchor through the keyring.
    assert!(Server::new(cfg.clone()).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&anchor_dir);
}

#[test]
fn oauth_device_flow_and_refresh_replay_revokes_family() {
    let dir = tmpdir("oauth");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = Arc::clone(&srv);
    thread::spawn(move || serving.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: srv.admin_token().to_string(),
    };
    let start = Json::obj(vec![
        ("client_id", Json::s("cli-test")),
        ("scope", Json::s("repo:read audit:read")),
    ]);
    let (st, auth) = call(addr, "POST", "/v1/oauth/device_authorization", None, &start);
    assert_eq!(st, 200, "{}", auth.dump());
    let device_code = auth.get_str("device_code").unwrap().to_string();
    let user_code = auth.get_str("user_code").unwrap().to_string();
    let pending = Json::obj(vec![
        (
            "grant_type",
            Json::s("urn:ietf:params:oauth:grant-type:device_code"),
        ),
        ("device_code", Json::s(device_code.clone())),
    ]);
    let (st, err) = call(addr, "POST", "/v1/oauth/token", None, &pending);
    assert_eq!(st, 400);
    assert_eq!(
        err.get("error").and_then(|e| e.get_str("code")),
        Some("AUTHORIZATION_PENDING"),
        "{}",
        err.dump()
    );
    let approve = Json::obj(vec![("user_code", Json::s(user_code))]);
    let (st, out) = call(
        addr,
        "POST",
        "/v1/oauth/device/approve",
        Some(&t.admin),
        &approve,
    );
    assert_eq!(st, 200, "{}", out.dump());
    let (st, tok) = call(addr, "POST", "/v1/oauth/token", None, &pending);
    assert_eq!(st, 200, "{}", tok.dump());
    let access = tok.get_str("access_token").unwrap().to_string();
    let refresh = tok.get_str("refresh_token").unwrap().to_string();
    let (st, who) = call(addr, "GET", "/v1/whoami", Some(&access), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    let (st, rot) = call(
        addr,
        "POST",
        "/v1/oauth/token",
        None,
        &Json::obj(vec![
            ("grant_type", Json::s("refresh_token")),
            ("refresh_token", Json::s(refresh.clone())),
        ]),
    );
    assert_eq!(st, 200, "{}", rot.dump());
    let next_refresh = rot.get_str("refresh_token").unwrap().to_string();
    assert_ne!(refresh, next_refresh);
    // Replay of the spent token revokes the family, including its successor.
    let (st, replay) = call(
        addr,
        "POST",
        "/v1/oauth/token",
        None,
        &Json::obj(vec![
            ("grant_type", Json::s("refresh_token")),
            ("refresh_token", Json::s(refresh)),
        ]),
    );
    assert_eq!(st, 401, "{}", replay.dump());
    assert_eq!(
        replay.get("error").and_then(|e| e.get_str("code")),
        Some("REFRESH_REPLAY"),
        "{}",
        replay.dump()
    );
    let (st, _) = call(
        addr,
        "POST",
        "/v1/oauth/token",
        None,
        &Json::obj(vec![
            ("grant_type", Json::s("refresh_token")),
            ("refresh_token", Json::s(next_refresh)),
        ]),
    );
    assert_eq!(st, 401);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn organization_recovery_key_rotates_and_is_one_time() {
    let dir = tmpdir("org-recover");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = Arc::clone(&srv);
    thread::spawn(move || serving.serve(listener));
    let t = TestServer {
        srv: Arc::clone(&srv),
        addr,
        grpc_addr: None,
        dir: dir.clone(),
        admin: srv.admin_token().to_string(),
    };
    let (st, org) = call(
        addr,
        "POST",
        "/v1/orgs",
        Some(&t.admin),
        &Json::obj(vec![("name", Json::s("Recovery Org"))]),
    );
    assert_eq!(st, 201, "{}", org.dump());
    let org_id = org.get_str("org_id").unwrap().to_string();
    let path = format!("/v1/orgs/{org_id}/recovery/rotate");
    let (st, rot) = call(addr, "POST", &path, Some(&t.admin), &Json::Null);
    assert_eq!(st, 200, "{}", rot.dump());
    let recovery_key = rot.get_str("recovery_key").unwrap().to_string();
    let recover = Json::obj(vec![
        ("recovery_key", Json::s(recovery_key.clone())),
        ("subject", Json::s("recovered-admin")),
    ]);
    let path = format!("/v1/orgs/{org_id}/recovery");
    let (st, rec) = call(addr, "POST", &path, None, &recover);
    assert_eq!(st, 200, "{}", rec.dump());
    let new_key = rec.get_str("recovery_key").unwrap().to_string();
    assert_ne!(recovery_key, new_key);
    let token = rec.get_str("access_token").unwrap().to_string();
    let (st, identities) = call(addr, "GET", "/v1/identities", Some(&token), &Json::Null);
    assert_eq!(st, 200, "{}", identities.dump());
    // The consumed recovery key cannot be replayed; the rotated key works.
    let (st, _) = call(addr, "POST", &path, None, &recover);
    assert_eq!(st, 403);
    let (st, rec2) = call(
        addr,
        "POST",
        &path,
        None,
        &Json::obj(vec![
            ("recovery_key", Json::s(new_key)),
            ("subject", Json::s("second-recovered-admin")),
        ]),
    );
    assert_eq!(st, 200, "{}", rec2.dump());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn direct_tls_serves_health_and_rejects_plaintext() {
    use rustls::pki_types::ServerName;
    use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
    let dir = tmpdir("tls");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.tls_cert =
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls_cert.pem"));
    cfg.tls_key =
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls_key.pem"));
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));

    let cert_pem = include_bytes!("fixtures/tls_cert.pem");
    let mut cursor = &cert_pem[..];
    let certs: Vec<_> = rustls_pemfile::certs(&mut cursor)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut roots = RootCertStore::empty();
    for cert in certs {
        roots.add(cert).unwrap();
    }
    let client_cfg = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let conn = ClientConnection::new(
        Arc::new(client_cfg),
        ServerName::try_from("localhost").unwrap(),
    )
    .unwrap();
    let tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut tls = StreamOwned::new(conn, tcp);
    tls.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    tls.flush().unwrap();
    let mut out = Vec::new();
    let _ = tls.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(text.contains("\"status\":\"ok\""), "{text}");

    let mut plain = TcpStream::connect(addr).unwrap();
    plain
        .set_read_timeout(Some(Duration::from_millis(800)))
        .unwrap();
    let _ =
        plain.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    let mut plain_out = Vec::new();
    let _ = plain.read_to_end(&mut plain_out);
    assert!(!String::from_utf8_lossy(&plain_out).contains("200 OK"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn events_and_audit_pagination_are_stable_and_bounded() {
    let t = start("pagination");
    let admin = t.admin.clone();
    let _repo = create_repo(&t, &admin, "page-repo");
    for i in 0..4 {
        create_repo(&t, &admin, &format!("page-extra-{i}"));
    }
    let (st, p1) = call(
        t.addr,
        "GET",
        "/v1/events?limit=2",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200);
    let (st, p2) = call(
        t.addr,
        "GET",
        &format!(
            "/v1/events?limit=2&cursor={}",
            p1.get_str("next_cursor").unwrap_or("0")
        ),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200);
    assert!(p1.get("items").unwrap().as_arr().unwrap().len() <= 2);
    assert!(p2.get("items").unwrap().as_arr().unwrap().len() <= 2);
    let (st, a1) = call(
        t.addr,
        "GET",
        "/v1/audit/events?limit=1",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200);
    assert_eq!(a1.get("items").unwrap().as_arr().unwrap().len(), 1);
    assert_eq!(a1.get_bool("has_more"), Some(true));
    let (st, a2) = call(
        t.addr,
        "GET",
        &format!(
            "/v1/audit/events?limit=1&cursor={}",
            a1.get_str("next_cursor").unwrap_or("0")
        ),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200);
    let seq1 = a1.get("items").unwrap().as_arr().unwrap()[0]
        .get_i64("seq")
        .unwrap();
    let seq2 = a2.get("items").unwrap().as_arr().unwrap()[0]
        .get_i64("seq")
        .unwrap();
    assert_eq!(seq2, seq1 + 1);
}

#[test]
fn publish_idempotency_and_operation_journal_reconcile() {
    let t = start("operations");
    let repo = create_repo(&t, &t.admin.clone(), "idem-repo");
    let body = Json::obj(vec![
        ("branch", Json::s("main")),
        ("expected_head", Json::s("")),
        ("new_head", Json::s("rev-idem-1")),
        ("operation_id", Json::s("op-publish-1")),
    ]);
    let path = format!("/v1/repositories/{repo}/publish");
    let (st, first) = call(t.addr, "POST", &path, Some(&t.admin), &body);
    assert_eq!(st, 200, "{}", first.dump());
    assert_eq!(first.get_str("head"), Some("rev-idem-1"));
    let (st, replay) = call(t.addr, "POST", &path, Some(&t.admin), &body);
    assert_eq!(st, 200, "{}", replay.dump());
    assert_eq!(replay.dump(), first.dump());
    let conflict_body = Json::obj(vec![
        ("branch", Json::s("main")),
        ("expected_head", Json::s("")),
        ("new_head", Json::s("rev-idem-2")),
        ("operation_id", Json::s("op-publish-1")),
    ]);
    let (st, conflict) = call(t.addr, "POST", &path, Some(&t.admin), &conflict_body);
    assert_eq!(st, 409, "{}", conflict.dump());
    assert_eq!(
        conflict.get_obj("error").unwrap().get_str("code"),
        Some("IDEMPOTENCY_CONFLICT")
    );
    let (st, op) = call(
        t.addr,
        "GET",
        "/v1/operations/op-publish-1",
        Some(&t.admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", op.dump());
    assert_eq!(op.get_str("status"), Some("COMPLETED"));
    assert_eq!(
        op.get_obj("result").unwrap().get_str("head"),
        Some("rev-idem-1")
    );

    // A RUNNING operation left by a crash is reconciled to OUTCOME_UNKNOWN on restart.
    let dir = tmpdir("opreconcile");
    {
        let mut store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
        store.migrate().unwrap();
        store.begin_operation("op-crash", "hash").unwrap();
    }
    let srv = Server::new(ServerConfig::loopback("127.0.0.1:0", dir.clone())).unwrap();
    let _ = srv;
    let store = lo_state_store::Store::open(dir.join("state.db")).unwrap();
    let (status, _) = store.operation_status("op-crash").unwrap().unwrap();
    assert_eq!(status, "OUTCOME_UNKNOWN");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_clients_and_connection_limit_are_bounded() {
    let t = start("load");
    let admin = t.admin.clone();
    let addr = t.addr;
    let mut workers = Vec::new();
    for i in 0..12 {
        let admin = admin.clone();
        workers.push(thread::spawn(move || {
            for j in 0..4 {
                let (st, _) = call(
                    addr,
                    "POST",
                    "/v1/identities",
                    Some(&admin),
                    &Json::obj(vec![
                        ("issuer", Json::s("https://load.example")),
                        ("subject", Json::s(&format!("load-{i}-{j}"))),
                        ("scopes", Json::Arr(vec![Json::s("events:read")])),
                    ]),
                );
                assert_eq!(st, 201);
                let (st, _) = call(addr, "GET", "/health", None, &Json::Null);
                assert_eq!(st, 200);
            }
        }));
    }
    for w in workers {
        w.join().unwrap();
    }
    let (st, ver) = call(addr, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(ver.get_bool("valid"), Some(true));

    // One idle connection consumes the only slot; the next connection is rejected.
    let dir = tmpdir("connlimit");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.max_connections = 1;
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let caddr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let _idle = TcpStream::connect(caddr).unwrap();
    thread::sleep(Duration::from_millis(150));
    let mut second = TcpStream::connect(caddr).unwrap();
    second
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    second
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut output = Vec::new();
    let _ = second.read_to_end(&mut output);
    let text = String::from_utf8_lossy(&output);
    assert!(
        text.contains("503") || text.contains("MAX_CONNECTIONS"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oidc_jwks_eddsa_token_validation() {
    use ed25519_dalek::{Signer, SigningKey};
    fn b64url(data: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            if chunk.len() > 1 {
                out.push(T[((n >> 6) & 63) as usize] as char);
            }
            if chunk.len() > 2 {
                out.push(T[(n & 63) as usize] as char);
            }
        }
        out
    }
    let dir = tmpdir("oidc");
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let jwks = Json::obj(vec![(
        "keys",
        Json::Arr(vec![Json::obj(vec![
            ("kty", Json::s("OKP")),
            ("crv", Json::s("Ed25519")),
            ("alg", Json::s("EdDSA")),
            ("kid", Json::s("k1")),
            ("x", Json::s(&b64url(sk.verifying_key().as_bytes()))),
        ])]),
    )]);
    let jwks_path = dir.join("jwks.json");
    std::fs::write(&jwks_path, jwks.dump()).unwrap();
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.oidc_issuer = Some("https://idp.example".into());
    cfg.oidc_audience = Some("lo-api".into());
    cfg.oidc_jwks = Some(jwks_path);
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    let (st, created) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s("https://idp.example")),
            ("subject", Json::s("alice-ext")),
            ("scopes", Json::Arr(vec![Json::s("events:read")])),
        ]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    let id = created
        .get_obj("identity")
        .unwrap()
        .get_str("identity_id")
        .unwrap()
        .to_string();
    let header = b64url(br#"{"alg":"EdDSA","kid":"k1","typ":"JWT"}"#);
    let claims = b64url(
        format!(
            r#"{{"iss":"https://idp.example","sub":"alice-ext","aud":"lo-api","exp":{}}}"#,
            now() + 300
        )
        .as_bytes(),
    );
    let signing_input = format!("{header}.{claims}");
    let sig = sk.sign(signing_input.as_bytes());
    let token = format!("{signing_input}.{}", b64url(&sig.to_bytes()));
    let (st, who) = call(addr, "GET", "/v1/whoami", Some(&token), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    assert_eq!(who.get_str("identity_id"), Some(id.as_str()));

    let bad_claims = b64url(
        format!(
            r#"{{"iss":"https://evil.example","sub":"alice-ext","aud":"lo-api","exp":{}}}"#,
            now() + 300
        )
        .as_bytes(),
    );
    let bad_input = format!("{header}.{bad_claims}");
    let bad_token = format!(
        "{bad_input}.{}",
        b64url(&sk.sign(bad_input.as_bytes()).to_bytes())
    );
    let (st, _) = call(addr, "GET", "/v1/whoami", Some(&bad_token), &Json::Null);
    assert_eq!(st, 401);
    let expired_claims = b64url(
        format!(
            r#"{{"iss":"https://idp.example","sub":"alice-ext","aud":"lo-api","exp":{}}}"#,
            now() - 1
        )
        .as_bytes(),
    );
    let exp_input = format!("{header}.{expired_claims}");
    let exp_token = format!(
        "{exp_input}.{}",
        b64url(&sk.sign(exp_input.as_bytes()).to_bytes())
    );
    let (st, _) = call(addr, "GET", "/v1/whoami", Some(&exp_token), &Json::Null);
    assert_eq!(st, 401);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oidc_jwks_rsa_token_validation() {
    let token = "eyJhbGciOiJSUzI1NiIsImtpZCI6InJzYS0xIiwidHlwIjoiSldUIn0.eyJpc3MiOiJodHRwczovL2lkcC5leGFtcGxlIiwiYXVkIjoibG8tYXBpIiwic3ViIjoicnNhLXVzZXIiLCJpYXQiOjAsIm5iZiI6MCwiZXhwIjo0MTAyNDQ0ODAwfQ.l1efo6xb4fTzlxfuo1ljJhYYsmqXy6o7NUm5B38h2GF1v-m9wu_xz5E42179qDlGgRvq_4OvEJgA9C8Y3joO0wSjbW4nR0cCorPZKZRCOOxxqnGXcCmjK3nPUwuAcMEJBZe1IVO3sRRnK7_gF5Drn4XMMpRzWQqa5EUlxd1FYxnw0CGR6sn8TP5QIKwYok9jXguHjAa00MQny9gwCo8IUKSAgtKs4FGiIvUi_N4yFoMaHhttArcNL6BRefRtp4XptZFoh_hTvAvSKsEkFTdqTzCtIEFPQynz0N35PxJtA2d8sZQG4buoKvT3QUHVtRO8uUimLx5gFtJwK7hwn8sL5g";
    let dir = tmpdir("oidc-rsa");
    let jwks = Json::obj(vec![(
        "keys",
        Json::Arr(vec![Json::obj(vec![
            ("kty", Json::s("RSA")),
            ("alg", Json::s("RS256")),
            ("kid", Json::s("rsa-1")),
            ("n", Json::s("twFJqx1Gy7FM9VVP9du1AwMmK7_fovn-_NE4oeUnuPN3etTBp6FelSmiOdQlgQRmMSaoMTApEDB0KwgkAs_T3DJASUVFS6PV1s16h7FR4TdZp4qYQi3czY0Eiiq6240Zvr2qmIom3K9iYBc_XMxsURyazeyueOYafdI-FGRmINW9TFHz1e80ZjX_6ZyJ7oMVjutts4wVjC6Zu-67mDXoakIihWImS1cRk5wsQdA2cBxg6vc7eggFJaL4nKXMFV3I7FpdRR77L6je6i8RMsrZBFlduG4878m-ZI3IBIbsMhXuRWoBPXvdLEfSRnZbHaTKz5YppucVLOkYYLXxW1SS3w")),
            ("e", Json::s("AQAB")),
        ])]),
    )]);
    let jwks_path = dir.join("jwks.json");
    std::fs::write(&jwks_path, jwks.dump()).unwrap();
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.oidc_issuer = Some("https://idp.example".into());
    cfg.oidc_audience = Some("lo-api".into());
    cfg.oidc_jwks = Some(jwks_path);
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = Arc::clone(&srv);
    thread::spawn(move || serving.serve(listener));
    let admin = srv.admin_token().to_string();
    let (st, created) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s("https://idp.example")),
            ("subject", Json::s("rsa-user")),
            ("scopes", Json::Arr(vec![Json::s("events:read")])),
        ]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    let (st, who) = call(addr, "GET", "/v1/whoami", Some(token), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    assert_eq!(who.get_str("subject"), Some("rsa-user"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oidc_discovery_fetches_jwks_at_startup() {
    use ed25519_dalek::{Signer, SigningKey};
    fn b64url(data: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            if chunk.len() > 1 {
                out.push(T[((n >> 6) & 63) as usize] as char);
            }
            if chunk.len() > 2 {
                out.push(T[(n & 63) as usize] as char);
            }
        }
        out
    }
    let sk = SigningKey::from_bytes(&[9u8; 32]);
    let jwks = Json::obj(vec![(
        "keys",
        Json::Arr(vec![Json::obj(vec![
            ("kty", Json::s("OKP")),
            ("crv", Json::s("Ed25519")),
            ("alg", Json::s("EdDSA")),
            ("kid", Json::s("k1")),
            ("x", Json::s(&b64url(sk.verifying_key().as_bytes()))),
        ])]),
    )]);
    let discovery_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let idp_addr = discovery_listener.local_addr().unwrap();
    let issuer = format!("http://{idp_addr}");
    let discovery_json = Json::obj(vec![
        ("issuer", Json::s(&issuer)),
        ("jwks_uri", Json::s(&format!("{issuer}/jwks"))),
    ])
    .dump();
    let jwks_json = jwks.dump();
    let idp = thread::spawn(move || {
        for _ in 0..2 {
            let (mut s, _) = discovery_listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.contains("/jwks") {
                &jwks_json
            } else {
                &discovery_json
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let dir = tmpdir("oidcdiscovery");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.oidc_issuer = Some(issuer.clone());
    cfg.oidc_audience = Some("lo-api".into());
    let srv = Arc::new(Server::new(cfg).unwrap());
    idp.join().unwrap();
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    let (st, created) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s(&issuer)),
            ("subject", Json::s("bob-ext")),
            ("scopes", Json::Arr(vec![Json::s("events:read")])),
        ]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    let id = created
        .get_obj("identity")
        .unwrap()
        .get_str("identity_id")
        .unwrap()
        .to_string();
    let header = b64url(br#"{"alg":"EdDSA","kid":"k1","typ":"JWT"}"#);
    let claims = b64url(
        format!(
            r#"{{"iss":"{}","sub":"bob-ext","aud":"lo-api","exp":{}}}"#,
            issuer,
            now() + 300
        )
        .as_bytes(),
    );
    let input = format!("{header}.{claims}");
    let token = format!("{input}.{}", b64url(&sk.sign(input.as_bytes()).to_bytes()));
    let (st, who) = call(addr, "GET", "/v1/whoami", Some(&token), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    assert_eq!(who.get_str("identity_id"), Some(id.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oidc_unknown_kid_refreshes_jwks() {
    use ed25519_dalek::{Signer, SigningKey};
    fn b64url(data: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            if chunk.len() > 1 {
                out.push(T[((n >> 6) & 63) as usize] as char);
            }
            if chunk.len() > 2 {
                out.push(T[(n & 63) as usize] as char);
            }
        }
        out
    }
    let k1 = SigningKey::from_bytes(&[11u8; 32]);
    let k2 = SigningKey::from_bytes(&[12u8; 32]);
    let jwks_doc = |sk: &SigningKey, kid: &str| {
        Json::obj(vec![(
            "keys",
            Json::Arr(vec![Json::obj(vec![
                ("kty", Json::s("OKP")),
                ("crv", Json::s("Ed25519")),
                ("alg", Json::s("EdDSA")),
                ("kid", Json::s(kid)),
                ("x", Json::s(&b64url(sk.verifying_key().as_bytes()))),
            ])]),
        )])
        .dump()
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let idp_addr = listener.local_addr().unwrap();
    let issuer = format!("http://{idp_addr}");
    let discovery_json = Json::obj(vec![
        ("issuer", Json::s(&issuer)),
        ("jwks_uri", Json::s(&format!("{issuer}/jwks"))),
    ])
    .dump();
    let jwks1 = jwks_doc(&k1, "k1");
    let jwks2 = jwks_doc(&k2, "k2");
    let idp = thread::spawn(move || {
        let mut jwks_calls = 0;
        for _ in 0..4 {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.contains("/jwks") {
                jwks_calls += 1;
                if jwks_calls == 1 {
                    &jwks1
                } else {
                    &jwks2
                }
            } else {
                &discovery_json
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let dir = tmpdir("oidcrotate");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.oidc_issuer = Some(issuer.clone());
    cfg.oidc_audience = Some("lo-api".into());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    let (st, created) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s(&issuer)),
            ("subject", Json::s("rot-ext")),
            ("scopes", Json::Arr(vec![Json::s("events:read")])),
        ]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    let token_for = |sk: &SigningKey, kid: &str| {
        let header = b64url(format!(r#"{{"alg":"EdDSA","kid":"{kid}","typ":"JWT"}}"#).as_bytes());
        let claims = b64url(
            format!(
                r#"{{"iss":"{}","sub":"rot-ext","aud":"lo-api","exp":{}}}"#,
                issuer,
                now() + 300
            )
            .as_bytes(),
        );
        let input = format!("{header}.{claims}");
        format!("{input}.{}", b64url(&sk.sign(input.as_bytes()).to_bytes()))
    };
    let t1 = token_for(&k1, "k1");
    let (st, _) = call(addr, "GET", "/v1/whoami", Some(&t1), &Json::Null);
    assert_eq!(st, 200);
    let t2 = token_for(&k2, "k2");
    let (st, who) = call(addr, "GET", "/v1/whoami", Some(&t2), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    idp.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_http_worm_anchor_failure_blocks_critical_write() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let worm_addr = listener.local_addr().unwrap();
    let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen2 = Arc::clone(&seen);
    let worm = thread::spawn(move || {
        for idx in 0..2 {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            seen2
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).to_string());
            let resp = if idx == 0 {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            } else {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail"
            };
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let dir = tmpdir("wormhttp");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_checkpoint_interval = 1;
    cfg.audit_worm_url = Some(format!("http://{worm_addr}/worm"));
    cfg.audit_worm_retention_secs = Some(86_400);
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    let (st, out) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s("https://idp.example")),
            ("subject", Json::s("worm-denied")),
            ("scopes", Json::Arr(vec![Json::s("events:read")])),
        ]),
    );
    assert_eq!(st, 503, "{}", out.dump());
    worm.join().unwrap();
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 2);
    for req in requests.iter() {
        assert!(req.starts_with("POST /worm HTTP/1.1"), "{req}");
        assert!(req.contains("X-WORM-Idempotency-Key:"), "{req}");
        assert!(req.contains("X-WORM-Mode: COMPLIANCE"), "{req}");
        assert!(req.contains("X-WORM-Retention-Seconds: 86400"), "{req}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_worm_config_requires_https_outside_loopback_and_nonzero_retention() {
    let dir = tmpdir("wormconfig");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_worm_url = Some("http://worm.example.com/audit".into());
    assert!(Server::new(cfg).is_err());
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_worm_url = Some("https://worm.example.com/audit".into());
    cfg.audit_worm_retention_secs = Some(0);
    assert!(Server::new(cfg).is_err());
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_worm_url = Some("https://worm.example.com/audit".into());
    cfg.audit_worm_auth_env = Some("   ".into());
    assert!(Server::new(cfg).is_err());
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.oidc_issuer = Some("http://idp.example.com".into());
    assert!(Server::new(cfg).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn event_retention_archives_old_events_and_paginates_across_archive() {
    let dir = tmpdir("retention");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.event_retention = 2;
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    for name in ["r1", "r2", "r3"] {
        let (st, out) = call(
            addr,
            "POST",
            "/v1/orgs",
            Some(&admin),
            &Json::obj(vec![("name", Json::s(name))]),
        );
        assert_eq!(st, 201, "{}", out.dump());
    }
    let archive = dir.join("events-archive.jsonl");
    assert!(archive.exists());
    let archived = std::fs::read_to_string(&archive).unwrap();
    assert_eq!(archived.lines().filter(|l| !l.trim().is_empty()).count(), 1);
    let active = dir.join("events.jsonl");
    assert_eq!(
        std::fs::read_to_string(&active)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count(),
        2
    );
    let store = lo_state_store::Store::open(&dir.join("state.db")).unwrap();
    let (_, raw) = store.load_control_state().unwrap().unwrap();
    assert!(!raw.contains("\"events\""));

    let (st, all) = call(
        addr,
        "GET",
        "/v1/events?since=0&limit=100",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", all.dump());
    let seqs: Vec<u64> = all
        .get_arr("items")
        .unwrap()
        .iter()
        .map(|v| v.get_i64("seq").unwrap() as u64)
        .collect();
    assert_eq!(seqs, vec![1, 2, 3]);

    let (st, page) = call(
        addr,
        "GET",
        "/v1/events?since=1&limit=1",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", page.dump());
    assert_eq!(page.get_bool("has_more"), Some(true));
    assert_eq!(page.get_str("next_cursor"), Some("2"));
    assert_eq!(page.get_arr("items").unwrap()[0].get_i64("seq"), Some(2));
    let (st, page2) = call(
        addr,
        "GET",
        "/v1/events?cursor=2&limit=10",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", page2.dump());
    assert_eq!(page2.get_bool("has_more"), Some(false));
    assert_eq!(page2.get_arr("items").unwrap()[0].get_i64("seq"), Some(3));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oauth_pkce_authorization_code_flow_is_one_time_and_verified() {
    let t = start("pkce");
    let (_, alice) = create_identity(&t, "https://idp.example", "alice", vec!["events:read"]);
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let (st, bad) = call(
        t.addr,
        "POST",
        "/v1/oauth/authorize",
        Some(&alice),
        &Json::obj(vec![
            ("client_id", Json::s("cli")),
            ("redirect_uri", Json::s("http://127.0.0.1/cb")),
            ("scope", Json::s("repo:read")),
            ("code_challenge", Json::s(challenge)),
            ("code_challenge_method", Json::s("plain")),
        ]),
    );
    assert_eq!(st, 400, "{}", bad.dump());
    let (st, auth) = call(
        t.addr,
        "POST",
        "/v1/oauth/authorize",
        Some(&alice),
        &Json::obj(vec![
            ("client_id", Json::s("cli")),
            ("redirect_uri", Json::s("http://127.0.0.1/cb")),
            ("scope", Json::s("repo:read")),
            ("code_challenge", Json::s(challenge)),
            ("code_challenge_method", Json::s("S256")),
            ("state", Json::s("xyz")),
        ]),
    );
    assert_eq!(st, 200, "{}", auth.dump());
    assert_eq!(auth.get_str("state"), Some("xyz"));
    let code = auth.get_str("code").unwrap().to_string();

    let (st, wrong) = call(
        t.addr,
        "POST",
        "/v1/oauth/token",
        None,
        &Json::obj(vec![
            ("grant_type", Json::s("authorization_code")),
            ("code", Json::s(&code)),
            ("client_id", Json::s("cli")),
            (
                "code_verifier",
                Json::s("wrong-verifier-wrong-verifier-wrong-verifier-xx"),
            ),
        ]),
    );
    assert_eq!(st, 400, "{}", wrong.dump());
    assert_eq!(
        wrong.get_obj("error").unwrap().get_str("code"),
        Some("INVALID_GRANT")
    );

    let (st, tok) = call(
        t.addr,
        "POST",
        "/v1/oauth/token",
        None,
        &Json::obj(vec![
            ("grant_type", Json::s("authorization_code")),
            ("code", Json::s(&code)),
            ("client_id", Json::s("cli")),
            ("code_verifier", Json::s(verifier)),
        ]),
    );
    assert_eq!(st, 200, "{}", tok.dump());
    assert!(tok.get_str("access_token").is_some());
    assert!(tok.get_str("refresh_token").is_some());
    assert_eq!(tok.get_str("scope"), Some("repo:read"));
    let access = tok.get_str("access_token").unwrap().to_string();
    let (st, who) = call(t.addr, "GET", "/v1/whoami", Some(&access), &Json::Null);
    assert_eq!(st, 200, "{}", who.dump());
    assert_eq!(who.get_str("subject"), Some("alice"));

    let (st, replay) = call(
        t.addr,
        "POST",
        "/v1/oauth/token",
        None,
        &Json::obj(vec![
            ("grant_type", Json::s("authorization_code")),
            ("code", Json::s(&code)),
            ("client_id", Json::s("cli")),
            ("code_verifier", Json::s(verifier)),
        ]),
    );
    assert_eq!(st, 400, "{}", replay.dump());
    assert_eq!(
        replay.get_obj("error").unwrap().get_str("code"),
        Some("INVALID_GRANT")
    );
}

#[test]
fn audit_retention_archives_old_records_and_restart_verifies_full_chain() {
    let dir = tmpdir("auditretention");
    let anchor = dir.join("anchor.jsonl");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.audit_retention = 2;
    cfg.audit_checkpoint_interval = 1;
    cfg.audit_anchor = Some(anchor.clone());
    let srv = Arc::new(Server::new(cfg.clone()).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    thread::spawn(move || s.serve(listener));
    let admin = srv.admin_token().to_string();
    for name in ["a1", "a2", "a3"] {
        let (st, out) = call(
            addr,
            "POST",
            "/v1/orgs",
            Some(&admin),
            &Json::obj(vec![("name", Json::s(name))]),
        );
        assert_eq!(st, 201, "{}", out.dump());
    }
    let archive = dir.join("audit-archive.jsonl");
    assert!(archive.exists());
    assert_eq!(
        std::fs::read_to_string(&archive)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count(),
        1
    );
    drop(srv);

    let cfg2 = ServerConfig {
        audit_retention: 2,
        audit_checkpoint_interval: 1,
        audit_anchor: Some(anchor.clone()),
        ..cfg
    };
    let srv2 = Arc::new(Server::new(cfg2).unwrap());
    let listener2 = srv2.bind().unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let s2 = Arc::clone(&srv2);
    thread::spawn(move || s2.serve(listener2));
    let admin2 = srv2.admin_token().to_string();
    let (st, audit) = call(
        addr2,
        "GET",
        "/v1/audit/events?since_seq=0&limit=100",
        Some(&admin2),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", audit.dump());
    let seqs: Vec<u64> = audit
        .get_arr("items")
        .unwrap()
        .iter()
        .map(|a| a.get_i64("seq").unwrap() as u64)
        .collect();
    assert_eq!(seqs, vec![1, 2, 3]);
    let (st, verify) = call(addr2, "GET", "/v1/audit/verify", Some(&admin2), &Json::Null);
    assert_eq!(st, 200, "{}", verify.dump());
    assert_eq!(verify.get_bool("valid"), Some(true));
    assert_eq!(verify.get_i64("count"), Some(3));
    let (st, out) = call(
        addr2,
        "POST",
        "/v1/orgs",
        Some(&admin2),
        &Json::obj(vec![("name", Json::s("a4"))]),
    );
    assert_eq!(st, 201, "{}", out.dump());
    assert_eq!(
        std::fs::read_to_string(&archive)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count(),
        2
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("audit.jsonl"))
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count(),
        2
    );
    let _ = std::fs::remove_dir_all(&dir);
}

use lo_contracts_generated::data_plane::{
    DataPlaneEvent, DataPlaneEventEventType, TransferFrame as ProtoTransferFrame,
    TransferFrameFrameType,
};
use tokio_stream::wrappers::ReceiverStream;

async fn grpc_stream(
    addr: SocketAddr,
    token: &str,
    frames: Vec<ProtoTransferFrame>,
) -> (Vec<DataPlaneEvent>, Option<tonic::Status>) {
    let channel = tonic::transport::Endpoint::from_shared(format!("http://{addr}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut client = tonic::client::Grpc::new(channel);
    client.ready().await.unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    for frame in frames {
        tx.send(frame).await.unwrap();
    }
    drop(tx);
    let mut req = tonic::Request::new(ReceiverStream::new(rx));
    req.metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let path =
        tonic::codegen::http::uri::PathAndQuery::from_static("/lo.data.v1.LoDataPlane/Transfer");
    let codec = tonic_prost::ProstCodec::<ProtoTransferFrame, DataPlaneEvent>::default();
    let mut inbound = match client.streaming(req, path, codec).await {
        Ok(resp) => resp.into_inner(),
        Err(status) => return (vec![], Some(status)),
    };
    let mut events = vec![];
    let mut status = None;
    loop {
        match inbound.message().await {
            Ok(Some(event)) => events.push(event),
            Ok(None) => break,
            Err(s) => {
                status = Some(s);
                break;
            }
        }
    }
    (events, status)
}

async fn grpc_cancel_after_first(
    addr: SocketAddr,
    token: &str,
    frame: ProtoTransferFrame,
) -> DataPlaneEvent {
    let channel = tonic::transport::Endpoint::from_shared(format!("http://{addr}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut client = tonic::client::Grpc::new(channel);
    client.ready().await.unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    tx.send(frame).await.unwrap();
    let mut req = tonic::Request::new(ReceiverStream::new(rx));
    req.metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let path =
        tonic::codegen::http::uri::PathAndQuery::from_static("/lo.data.v1.LoDataPlane/Transfer");
    let codec = tonic_prost::ProstCodec::<ProtoTransferFrame, DataPlaneEvent>::default();
    let mut inbound = client
        .streaming(req, path, codec)
        .await
        .unwrap()
        .into_inner();
    let event = inbound.message().await.unwrap().unwrap();
    drop(inbound);
    drop(tx);
    event
}

#[allow(clippy::too_many_arguments)]
fn proto_frame(
    sid: &str,
    op: &str,
    frame_id: u64,
    seq: u64,
    kind: TransferFrameFrameType,
    payload: &[u8],
    object_id: &str,
    offset: u64,
    total_size: u64,
    hash: &str,
) -> ProtoTransferFrame {
    ProtoTransferFrame {
        protocol_version: 1,
        operation_id: op.into(),
        session_id: sid.into(),
        frame_id,
        sequence_no: seq,
        frame_type: kind as i32,
        payload_length: payload.len() as u32,
        content_hash: hash.into(),
        compression: if payload.is_empty() {
            String::new()
        } else {
            "none".into()
        },
        dictionary_id: None,
        declared_uncompressed_len: payload.len() as u64,
        object_id: object_id.into(),
        offset,
        total_size,
        payload: payload.to_vec(),
    }
}

#[test]
fn grpc_streaming_data_plane_flow_control_cancel_and_resume() {
    let t = start_grpc("grpc-transfer");
    let admin = t.admin.clone();
    let ga = t.grpc_addr.unwrap();
    let repo = create_repo(&t, &admin, "grpc-repo");
    let (_aid, alice) =
        create_identity(&t, "idp", "grpc-alice", vec![&format!("repo:write:{repo}")]);
    let (st, cap) = call(
        t.addr,
        "POST",
        &format!("/v1/repositories/{repo}/capabilities"),
        Some(&alice),
        &Json::obj(vec![
            ("direction", Json::s("upload")),
            (
                "objects",
                Json::Arr(vec![Json::s("obj-1"), Json::s("obj-2")]),
            ),
            ("max_bytes", Json::Num(64)),
            ("ttl_seconds", Json::Num(60)),
            ("operation_id", Json::s("op-grpc")),
        ]),
    );
    assert_eq!(st, 201, "{}", cap.dump());
    let cap_token = cap.get_str("capability_token").unwrap().to_string();
    let (st, sess) = call(
        t.addr,
        "POST",
        "/v1/transfer/sessions",
        Some(&alice),
        &Json::obj(vec![("capability_token", Json::s(&cap_token))]),
    );
    assert_eq!(st, 201, "{}", sess.dump());
    let sid = sess.get_str("session_id").unwrap().to_string();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    let mut bad_version = proto_frame(
        &sid,
        "op-grpc",
        1,
        1,
        TransferFrameFrameType::Data,
        b"hello",
        "obj-1",
        0,
        5,
        &sha_hex(b"hello"),
    );
    bad_version.protocol_version = 2;
    let (events, status) = rt.block_on(grpc_stream(ga, &alice, vec![bad_version]));
    assert!(events.is_empty());
    assert_eq!(status.unwrap().code(), tonic::Code::InvalidArgument);

    let hx = sha_hex(b"x");
    let flow = proto_frame(
        &sid,
        "op-grpc",
        1,
        20,
        TransferFrameFrameType::Data,
        b"x",
        "obj-1",
        0,
        1,
        &hx,
    );
    let (events, status) = rt.block_on(grpc_stream(ga, &alice, vec![flow]));
    assert!(events.is_empty());
    let status = status.unwrap();
    assert_eq!(status.code(), tonic::Code::ResourceExhausted);
    assert_eq!(
        status
            .metadata()
            .get("x-lo-error-code")
            .unwrap()
            .to_str()
            .unwrap(),
        "BACKPRESSURE"
    );
    let (st, queued) = call(
        t.addr,
        "GET",
        &format!("/v1/transfer/sessions/{sid}"),
        Some(&alice),
        &Json::Null,
    );
    assert_eq!(st, 200);
    assert_eq!(queued.get_i64("received_bytes"), Some(0));

    let h1 = sha_hex(b"hello");
    let first = proto_frame(
        &sid,
        "op-grpc",
        1,
        1,
        TransferFrameFrameType::Data,
        b"hello",
        "obj-1",
        0,
        5,
        &h1,
    );
    let event = rt.block_on(grpc_cancel_after_first(ga, &alice, first.clone()));
    assert_eq!(event.event_type, DataPlaneEventEventType::FrameAck as i32);
    assert_eq!(event.session_id, sid);
    let (st, partial) = call(
        t.addr,
        "GET",
        &format!("/v1/transfer/sessions/{sid}"),
        Some(&alice),
        &Json::Null,
    );
    assert_eq!(st, 200);
    assert_eq!(partial.get_str("state"), Some("HASH_VERIFIED"));
    assert_eq!(partial.get_i64("received_bytes"), Some(5));

    let h2 = sha_hex(b"world");
    let second = proto_frame(
        &sid,
        "op-grpc",
        2,
        2,
        TransferFrameFrameType::Data,
        b"world",
        "obj-2",
        0,
        5,
        &h2,
    );
    let finish = proto_frame(
        &sid,
        "op-grpc",
        3,
        3,
        TransferFrameFrameType::Finish,
        b"",
        "",
        0,
        0,
        "",
    );
    let (events, status) = rt.block_on(grpc_stream(ga, &alice, vec![first, second, finish]));
    assert!(status.is_none(), "{:?}", status);
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[0].event_type,
        DataPlaneEventEventType::FrameAck as i32
    );
    assert_eq!(
        events[1].event_type,
        DataPlaneEventEventType::FrameAck as i32
    );
    assert_eq!(
        events[2].event_type,
        DataPlaneEventEventType::SessionFinished as i32
    );
    let ack0 =
        lo_server_core::json::parse(std::str::from_utf8(&events[0].payload).unwrap()).unwrap();
    assert_eq!(ack0.get_bool("duplicate"), Some(true));
    let (st, done) = call(
        t.addr,
        "GET",
        &format!("/v1/transfer/sessions/{sid}"),
        Some(&alice),
        &Json::Null,
    );
    assert_eq!(st, 200);
    assert_eq!(done.get_str("state"), Some("REGISTERED"));
    assert_eq!(done.get_i64("received_bytes"), Some(10));
}

fn open_sse_stream(addr: SocketAddr, token: &str, query: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req = format!(
        "GET /v1/events/stream?{query} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut headers = Vec::new();
    let mut b = [0u8; 1];
    while !headers.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut b).unwrap();
        headers.push(b[0]);
    }
    let head = String::from_utf8_lossy(&headers);
    assert!(head.contains("text/event-stream"), "{head}");
    stream
}

fn read_sse_block(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut b = [0u8; 1];
    while !data.ends_with(b"\n\n") {
        stream.read_exact(&mut b).unwrap();
        data.push(b[0]);
    }
    String::from_utf8_lossy(&data).to_string()
}

#[test]
fn graceful_shutdown_stops_accepting_and_joins() {
    let dir = tmpdir("graceful");
    let cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&srv);
    let handle = thread::spawn(move || s.serve(listener));
    let (st, _) = call(addr, "GET", "/health", None, &Json::Null);
    assert_eq!(st, 200);
    let started = std::time::Instant::now();
    srv.shutdown();
    handle.join().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "shutdown waited too long: {:?}",
        started.elapsed()
    );
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multi_client_sse_replay_and_resume_are_consistent() {
    let t = start("sse-multi");
    let admin = t.admin.clone();
    let _repo = create_repo(&t, &admin, "sse-multi-repo");
    let mut clients: Vec<TcpStream> = (0..3)
        .map(|_| open_sse_stream(t.addr, &admin, "since=0"))
        .collect();
    for client in &mut clients {
        let block = read_sse_block(client);
        assert!(block.contains("event: repository.created"), "{block}");
        assert!(block.contains("\"seq\":1"), "{block}");
    }
    let (st, _) = call(
        t.addr,
        "POST",
        "/v1/orgs",
        Some(&admin),
        &Json::obj(vec![("name", Json::s("org-multi"))]),
    );
    assert_eq!(st, 201);
    let mut ids = Vec::new();
    for client in &mut clients {
        let block = read_sse_block(client);
        assert!(block.contains("event: org.created"), "{block}");
        let id = block
            .lines()
            .find(|line| line.starts_with("id: "))
            .expect("SSE event id")
            .to_string();
        ids.push(id);
    }
    assert!(ids.iter().all(|id| id == &ids[0]), "{ids:?}");
    let mut resumed = open_sse_stream(t.addr, &admin, "since=1");
    let replay = read_sse_block(&mut resumed);
    assert!(replay.contains(&ids[0]), "{replay}");
    assert!(replay.contains("event: org.created"), "{replay}");
    drop(clients);
    drop(resumed);
    let _ = std::fs::remove_dir_all(&t.dir);
}

#[test]
fn load_many_concurrent_clients_remain_bounded_and_consistent() {
    let t = start("load-many");
    let admin = t.admin.clone();
    let addr = t.addr;
    let mut workers = Vec::new();
    for i in 0..16 {
        let admin = admin.clone();
        workers.push(thread::spawn(move || {
            for j in 0..3 {
                let (st, _) = call(
                    addr,
                    "POST",
                    "/v1/identities",
                    Some(&admin),
                    &Json::obj(vec![
                        ("issuer", Json::s("https://load.example")),
                        ("subject", Json::s(&format!("multi-{i}-{j}"))),
                        ("scopes", Json::Arr(vec![Json::s("events:read")])),
                    ]),
                );
                assert_eq!(st, 201);
                let (st, _) = call(addr, "GET", "/health", None, &Json::Null);
                assert_eq!(st, 200);
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }
    let (st, verify) = call(t.addr, "GET", "/v1/audit/verify", Some(&admin), &Json::Null);
    assert_eq!(st, 200);
    assert_eq!(verify.get_bool("valid"), Some(true));
    let _ = std::fs::remove_dir_all(&t.dir);
}

#[test]
fn conflict_and_sync_session_endpoints_use_domain_aggregates() {
    let t = start("conflict-sync-sessions");
    let admin = t.admin.clone();
    let repo = create_repo(&t, &admin, "sessions-repo");

    let (st, openapi) = call(t.addr, "GET", "/openapi.json", None, &Json::Null);
    assert_eq!(st, 200);
    assert!(openapi
        .get_obj("paths")
        .unwrap()
        .get_obj("/v1/conflict-sessions")
        .is_some());
    assert!(openapi
        .get_obj("paths")
        .unwrap()
        .get_obj("/v1/sync-sessions")
        .is_some());

    // Conflict session lifecycle.
    let (st, created) = call(
        t.addr,
        "POST",
        "/v1/conflict-sessions",
        Some(&admin),
        &Json::obj(vec![
            ("repository_id", Json::s(&repo)),
            ("branch_id", Json::s("main")),
            ("base", Json::s("rev-base")),
            ("local", Json::s("rev-local")),
            ("remote", Json::s("rev-remote")),
        ]),
    );
    assert_eq!(st, 201, "{}", created.dump());
    let cid = created.get_str("session_id").unwrap().to_string();
    assert_eq!(created.get_str("state"), Some("OPEN"));
    assert_eq!(created.get_i64("version"), Some(1));

    let (st, got) = call(
        t.addr,
        "GET",
        &format!("/v1/conflict-sessions/{cid}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", got.dump());
    assert_eq!(got.get_str("local"), Some("rev-local"));
    assert_eq!(got.get_str("remote"), Some("rev-remote"));

    let (st, resolved) = call(
        t.addr,
        "POST",
        &format!("/v1/conflict-sessions/{cid}/resolve"),
        Some(&admin),
        &Json::obj(vec![
            ("expected_version", Json::Num(1)),
            (
                "decision",
                Json::obj(vec![
                    ("kind", Json::s("KEEP_LOCAL")),
                    ("revision", Json::s("rev-local")),
                ]),
            ),
            ("rule_hash", Json::s("rule-1")),
            (
                "validator",
                Json::obj(vec![
                    ("name", Json::s("text-merge")),
                    ("version", Json::s("1")),
                    ("config_hash", Json::s("cfg-1")),
                ]),
            ),
        ]),
    );
    assert_eq!(st, 200, "{}", resolved.dump());
    assert_eq!(resolved.get_str("state"), Some("RESOLVED"));
    assert_eq!(resolved.get_i64("version"), Some(2));

    let (st, approved) = call(
        t.addr,
        "POST",
        &format!("/v1/conflict-sessions/{cid}/approve"),
        Some(&admin),
        &Json::obj(vec![
            ("expected_version", Json::Num(2)),
            ("approval", Json::s("apr-test")),
        ]),
    );
    assert_eq!(st, 200, "{}", approved.dump());
    assert_eq!(approved.get_str("state"), Some("RESOLVED"));
    assert_eq!(approved.get_i64("version"), Some(3));
    assert_eq!(approved.get_str("approval"), Some("apr-test"));

    let (st, published) = call(
        t.addr,
        "POST",
        &format!("/v1/conflict-sessions/{cid}/publish"),
        Some(&admin),
        &Json::obj(vec![("expected_version", Json::Num(3))]),
    );
    assert_eq!(st, 200, "{}", published.dump());
    assert_eq!(published.get_str("state"), Some("PUBLISHED"));
    assert_eq!(published.get_str("published_revision"), Some("rev-local"));
    assert_eq!(published.get_i64("version"), Some(4));

    let (st, stale) = call(
        t.addr,
        "POST",
        &format!("/v1/conflict-sessions/{cid}/cancel"),
        Some(&admin),
        &Json::obj(vec![("expected_version", Json::Num(1))]),
    );
    assert_eq!(st, 409, "{}", stale.dump());

    let (st, created2) = call(
        t.addr,
        "POST",
        "/v1/conflict-sessions",
        Some(&admin),
        &Json::obj(vec![
            ("repository_id", Json::s(&repo)),
            ("branch_id", Json::s("main")),
            ("local", Json::s("rev-local-2")),
            ("remote", Json::s("rev-remote-2")),
        ]),
    );
    assert_eq!(st, 201, "{}", created2.dump());
    let cid2 = created2.get_str("session_id").unwrap().to_string();
    let (st, cancelled) = call(
        t.addr,
        "POST",
        &format!("/v1/conflict-sessions/{cid2}/cancel"),
        Some(&admin),
        &Json::obj(vec![("expected_version", Json::Num(1))]),
    );
    assert_eq!(st, 200, "{}", cancelled.dump());
    assert_eq!(cancelled.get_str("state"), Some("CANCELLED"));

    // Sync session lifecycle.
    let (st, sync) = call(
        t.addr,
        "POST",
        "/v1/sync-sessions",
        Some(&admin),
        &Json::obj(vec![
            ("repository_id", Json::s(&repo)),
            ("branch_id", Json::s("main")),
            ("remote_id", Json::s("remote-1")),
            ("replica_id", Json::s("replica-1")),
            ("local_head", Json::s("rev-local")),
            ("remote_head", Json::s("rev-remote")),
            ("capabilities_hash", Json::s("caps-1")),
            ("policy_hash", Json::s("policy-1")),
            ("dependency_snapshot", Json::s("deps-1")),
        ]),
    );
    assert_eq!(st, 201, "{}", sync.dump());
    let sid = sync.get_str("session_id").unwrap().to_string();
    assert_eq!(sync.get_str("state"), Some("PLANNED"));
    assert_eq!(sync.get_i64("version"), Some(1));

    let (st, got) = call(
        t.addr,
        "GET",
        &format!("/v1/sync-sessions/{sid}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(st, 200, "{}", got.dump());
    assert_eq!(got.get_str("local_head"), Some("rev-local"));
    assert_eq!(got.get_str("remote_head"), Some("rev-remote"));

    let (st, started) = call(
        t.addr,
        "POST",
        &format!("/v1/sync-sessions/{sid}/start"),
        Some(&admin),
        &Json::obj(vec![
            ("expected_version", Json::Num(1)),
            ("local_head", Json::s("rev-local")),
            ("remote_head", Json::s("rev-remote")),
            ("capabilities_hash", Json::s("caps-1")),
            ("policy_hash", Json::s("policy-1")),
            ("dependency_snapshot", Json::s("deps-1")),
        ]),
    );
    assert_eq!(st, 200, "{}", started.dump());
    assert_eq!(started.get_str("state"), Some("TRANSFERRING"));
    assert_eq!(started.get_i64("version"), Some(2));

    let (st, moved) = call(
        t.addr,
        "POST",
        &format!("/v1/sync-sessions/{sid}/transition"),
        Some(&admin),
        &Json::obj(vec![
            ("expected_version", Json::Num(2)),
            ("state", Json::s("VERIFYING")),
        ]),
    );
    assert_eq!(st, 200, "{}", moved.dump());
    assert_eq!(moved.get_str("state"), Some("VERIFYING"));
    assert_eq!(moved.get_i64("version"), Some(3));

    let (st, stale) = call(
        t.addr,
        "POST",
        &format!("/v1/sync-sessions/{sid}/transition"),
        Some(&admin),
        &Json::obj(vec![
            ("expected_version", Json::Num(1)),
            ("state", Json::s("APPLYING")),
        ]),
    );
    assert_eq!(st, 409, "{}", stale.dump());
}

#[test]
fn cors_is_disabled_by_default_and_allowlisted_per_origin() {
    use lo_server_core::HttpRequest;
    let dir = tmpdir("cors");
    let srv = Server::new(ServerConfig::loopback("127.0.0.1:0", dir)).unwrap();
    let req = HttpRequest::new("GET", "/health").with_header("origin", "https://app.example");
    let resp = srv.handle(&req);
    assert_eq!(resp.status, 200);
    assert!(resp
        .headers
        .iter()
        .all(|(name, _)| name != "access-control-allow-origin"));

    let dir = tmpdir("cors-allow");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir);
    cfg.cors_allow_origins = vec!["https://app.example".to_string()];
    let srv = Server::new(cfg).unwrap();
    let allowed = srv.handle(&req);
    assert_eq!(allowed.status, 200);
    assert!(allowed
        .headers
        .iter()
        .any(|(name, value)| name == "access-control-allow-origin" && value == "https://app.example"));
    assert!(allowed
        .headers
        .iter()
        .any(|(name, value)| name == "vary" && value.contains("Origin")));
    assert!(allowed.headers.iter().any(|(name, value)| {
        name == "access-control-expose-headers"
            && value.contains("x-lore-mesh-content-sha256")
            && value.contains("etag")
    }));

    let denied = srv.handle(&HttpRequest::new("GET", "/health").with_header("origin", "https://evil.example"));
    assert!(denied
        .headers
        .iter()
        .all(|(name, _)| name != "access-control-allow-origin"));

    let preflight = srv.handle(
        &HttpRequest::new("OPTIONS", "/v1/sync-sessions")
            .with_header("origin", "https://app.example")
            .with_header("access-control-request-method", "POST")
            .with_header("access-control-request-headers", "authorization, content-type"),
    );
    assert_eq!(preflight.status, 204);
    assert!(preflight
        .headers
        .iter()
        .any(|(name, value)| name == "access-control-allow-origin" && value == "https://app.example"));
    assert!(preflight
        .headers
        .iter()
        .any(|(name, value)| name == "access-control-allow-methods" && value.contains("POST")));
    assert!(preflight
        .headers
        .iter()
        .any(|(name, value)| name == "access-control-allow-headers" && value.contains("authorization")));
}

#[test]
fn cors_wildcard_echoes_origin_and_rejects_invalid_config() {
    use lo_server_core::HttpRequest;
    let dir = tmpdir("cors-wildcard");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir);
    cfg.cors_allow_origins = vec!["*".to_string()];
    cfg.validate().unwrap();
    let srv = Server::new(cfg).unwrap();
    let resp = srv.handle(&HttpRequest::new("GET", "/health").with_header("origin", "https://any.example"));
    assert!(resp
        .headers
        .iter()
        .any(|(name, value)| name == "access-control-allow-origin" && value == "https://any.example"));

    let mut bad = ServerConfig::loopback("127.0.0.1:0", tmpdir("cors-bad"));
    bad.cors_allow_origins = vec!["https://app.example/path".to_string()];
    assert!(bad.validate().is_err());
}

#[derive(Clone)]
struct FakeS3Object {
    bytes: Vec<u8>,
    etag: String,
    last_modified: String,
}

#[derive(Clone)]
struct FakeS3Upload {
    key: String,
    parts: BTreeMap<u32, (Vec<u8>, String)>,
}

struct FakeS3State {
    objects: BTreeMap<String, FakeS3Object>,
    uploads: BTreeMap<String, FakeS3Upload>,
    version: u64,
    next_upload: u64,
}

struct FakeS3 {
    addr: SocketAddr,
    state: Arc<std::sync::Mutex<FakeS3State>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl Drop for FakeS3 {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn start_fake_s3() -> FakeS3 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(std::sync::Mutex::new(FakeS3State {
        objects: BTreeMap::new(),
        uploads: BTreeMap::new(),
        version: 1,
        next_upload: 1,
    }));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let state_for_thread = Arc::clone(&state);
    let stop_for_thread = Arc::clone(&stop);
    let join = thread::spawn(move || {
        while !stop_for_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let header_end = loop {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos;
                        }
                        let n = stream.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break 0;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    };
                    if header_end == 0 {
                        continue;
                    }
                    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let mut lines = head.split("\r\n");
                    let first = lines.next().unwrap_or("");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let target = parts.next().unwrap_or("/").to_string();
                    let mut headers = BTreeMap::new();
                    for line in lines {
                        if let Some((name, value)) = line.split_once(':') {
                            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
                        }
                    }
                    let content_len = headers
                        .get("content-length")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);
                    let mut body = buf[header_end + 4..].to_vec();
                    while body.len() < content_len {
                        let n = stream.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&chunk[..n]);
                    }
                    body.truncate(content_len);
                    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                    let query_pairs: BTreeMap<String, String> = query
                        .split('&')
                        .filter(|pair| !pair.is_empty())
                        .map(|pair| {
                            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                            (percent_decode_test(name), percent_decode_test(value))
                        })
                        .collect();
                    let bucket_prefix = "/lore-mesh-test";
                    let key = path
                        .strip_prefix(bucket_prefix)
                        .unwrap_or(path)
                        .trim_start_matches('/')
                        .to_string();
                    let response: Vec<u8> = if method == "PUT" {
                        if let (Some(upload_id), Some(part_number)) =
                            (query_pairs.get("uploadId"), query_pairs.get("partNumber"))
                        {
                            let part_number = part_number.parse::<u32>().unwrap_or(0);
                            let mut state = state_for_thread.lock().unwrap();
                            let version = state.version;
                            state.version += 1;
                            let etag = format!("etag-{version}");
                            let Some(upload) = state.uploads.get_mut(upload_id) else {
                                let body =
                                    "<Error><Code>NoSuchUpload</Code><Message>missing</Message></Error>";
                                let raw = format!(
                                    "HTTP/1.1 404 Not Found\r\ncontent-type: application/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = stream.write_all(raw.as_bytes());
                                continue;
                            };
                            upload
                                .parts
                                .insert(part_number, (body, etag.clone()));
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-length: 0\r\netag: \"{etag}\"\r\nconnection: close\r\n\r\n"
                            )
                            .into_bytes()
                        } else {
                            let mut state = state_for_thread.lock().unwrap();
                            let exists_etag = state
                                .objects
                                .get(&key)
                                .map(|object| format!("\"{}\"", object.etag));
                            if headers.get("if-none-match").map(String::as_str) == Some("*")
                                && exists_etag.is_some()
                            {
                                fake_s3_error(412, "PreconditionFailed", "object exists")
                            } else if let Some(expected) = headers.get("if-match") {
                                if exists_etag.as_deref() != Some(expected.as_str()) {
                                    fake_s3_error(412, "PreconditionFailed", "etag mismatch")
                                } else {
                                    let version = state.version;
                                    state.version += 1;
                                    let etag = format!("etag-{version}");
                                    let stamp = format!("2026-12-31T00:00:00.{version:03}Z");
                                    state.objects.insert(
                                        key.clone(),
                                        FakeS3Object {
                                            bytes: body,
                                            etag: etag.clone(),
                                            last_modified: stamp,
                                        },
                                    );
                                    format!(
                                        "HTTP/1.1 200 OK\r\ncontent-length: 0\r\netag: \"{etag}\"\r\nconnection: close\r\n\r\n"
                                    )
                                    .into_bytes()
                                }
                            } else {
                                let version = state.version;
                                state.version += 1;
                                let etag = format!("etag-{version}");
                                let stamp = format!("2026-12-31T00:00:00.{version:03}Z");
                                state.objects.insert(
                                    key.clone(),
                                    FakeS3Object {
                                        bytes: body,
                                        etag: etag.clone(),
                                        last_modified: stamp,
                                    },
                                );
                                format!(
                                    "HTTP/1.1 200 OK\r\ncontent-length: 0\r\netag: \"{etag}\"\r\nconnection: close\r\n\r\n"
                                )
                                .into_bytes()
                            }
                        }
                    } else if method == "POST" && query_pairs.contains_key("uploads") {
                        let mut state = state_for_thread.lock().unwrap();
                        let upload_id = format!("upload-{}", state.next_upload);
                        state.next_upload += 1;
                        state.uploads.insert(
                            upload_id.clone(),
                            FakeS3Upload {
                                key: key.clone(),
                                parts: BTreeMap::new(),
                            },
                        );
                        let xml = format!(
                            "<InitiateMultipartUploadResult><UploadId>{upload_id}</UploadId></InitiateMultipartUploadResult>"
                        );
                        fake_s3_xml(200, &xml)
                    } else if method == "POST" && query_pairs.contains_key("uploadId") {
                        let upload_id = query_pairs.get("uploadId").unwrap();
                        let text = String::from_utf8_lossy(&body);
                        let mut state = state_for_thread.lock().unwrap();
                        let upload = match state.uploads.get(upload_id).cloned() {
                            Some(upload) => upload,
                            None => {
                                let _ = stream.write_all(&fake_s3_error(
                                    404,
                                    "NoSuchUpload",
                                    "upload missing",
                                ));
                                continue;
                            }
                        };
                        let mut assembled = Vec::new();
                        let mut valid = true;
                        for part_xml in text.split("<Part>").skip(1) {
                            let part_xml = part_xml.split("</Part>").next().unwrap_or(part_xml);
                            let number = part_xml
                                .split("<PartNumber>")
                                .nth(1)
                                .and_then(|v| v.split("</PartNumber>").next())
                                .and_then(|v| v.parse::<u32>().ok())
                                .unwrap_or(0);
                            match upload.parts.get(&number) {
                                Some((bytes, _)) => assembled.extend_from_slice(bytes),
                                None => {
                                    valid = false;
                                    break;
                                }
                            }
                        }
                        if !valid {
                            fake_s3_error(400, "InvalidPart", "part missing")
                        } else {
                            state.uploads.remove(upload_id);
                            let version = state.version;
                            state.version += 1;
                            let etag = format!("etag-{version}");
                            let stamp = format!("2026-12-31T00:00:00.{version:03}Z");
                            state.objects.insert(
                                upload.key.clone(),
                                FakeS3Object {
                                    bytes: assembled,
                                    etag: etag.clone(),
                                    last_modified: stamp,
                                },
                            );
                            fake_s3_xml(
                                200,
                                &format!(
                                    "<CompleteMultipartUploadResult><ETag>\"{etag}\"</ETag></CompleteMultipartUploadResult>"
                                ),
                            )
                        }
                    } else if method == "DELETE" {
                        let mut state = state_for_thread.lock().unwrap();
                        if let Some(upload_id) = query_pairs.get("uploadId") {
                            state.uploads.remove(upload_id);
                        } else {
                            state.objects.remove(&key);
                        }
                        b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                            .to_vec()
                    } else if method == "HEAD" {
                        let state = state_for_thread.lock().unwrap();
                        match state.objects.get(&key) {
                            Some(object) => format!(
                                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: \"{}\"\r\nx-amz-meta-lore-mesh-content-sha256: {}\r\nconnection: close\r\n\r\n",
                                object.bytes.len(),
                                object.etag,
                                sha_hex(&object.bytes)
                            )
                            .into_bytes(),
                            None => b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                                .to_vec(),
                        }
                    } else if path == bucket_prefix {
                        let prefix = query_pairs.get("prefix").cloned().unwrap_or_default();
                        let state = state_for_thread.lock().unwrap();
                        let mut xml = String::from("<ListBucketResult>");
                        for (key, object) in state.objects.iter() {
                            if key.starts_with(&prefix) {
                                xml.push_str(&format!(
                                    "<Contents><Key>{key}</Key><Size>{}</Size><ETag>\"{}\"</ETag><LastModified>{}</LastModified></Contents>",
                                    object.bytes.len(),
                                    object.etag,
                                    object.last_modified
                                ));
                            }
                        }
                        xml.push_str("<IsTruncated>false</IsTruncated></ListBucketResult>");
                        fake_s3_xml(200, &xml)
                    } else if method == "GET" && query_pairs.contains_key("uploadId") {
                        let upload_id = query_pairs.get("uploadId").unwrap();
                        let state = state_for_thread.lock().unwrap();
                        match state.uploads.get(upload_id) {
                            Some(upload) => {
                                let mut xml =
                                    String::from("<ListPartsResult><IsTruncated>false</IsTruncated>");
                                for (number, (bytes, etag)) in &upload.parts {
                                    xml.push_str(&format!(
                                        "<Part><PartNumber>{number}</PartNumber><ETag>\"{etag}\"</ETag><Size>{}</Size></Part>",
                                        bytes.len()
                                    ));
                                }
                                xml.push_str("</ListPartsResult>");
                                fake_s3_xml(200, &xml)
                            }
                            None => fake_s3_error(404, "NoSuchUpload", "upload missing"),
                        }
                    } else if method == "GET" {
                        let found = state_for_thread.lock().unwrap().objects.get(&key).cloned();
                        match found {
                            Some(object) => {
                                let mut response = format!(
                                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: \"{}\"\r\nx-amz-meta-lore-mesh-content-sha256: {}\r\nconnection: close\r\n\r\n",
                                    object.bytes.len(),
                                    object.etag,
                                    sha_hex(&object.bytes)
                                )
                                .into_bytes();
                                response.extend_from_slice(&object.bytes);
                                response
                            }
                            None => fake_s3_error(404, "NoSuchKey", "missing"),
                        }
                    } else {
                        b"HTTP/1.1 405 Method Not Allowed\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                            .to_vec()
                    };
                    let _ = stream.write_all(&response);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    FakeS3 {
        addr,
        state,
        stop,
        join: Some(join),
    }
}

fn fake_s3_xml(status: u16, xml: &str) -> Vec<u8> {
    let body = xml.as_bytes();
    let mut raw = format!(
        "HTTP/1.1 {status} OK\r\ncontent-type: application/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn fake_s3_error(status: u16, code: &str, message: &str) -> Vec<u8> {
    fake_s3_xml(
        status,
        &format!("<Error><Code>{code}</Code><Message>{message}</Message></Error>"),
    )
}

fn percent_decode_test(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[test]
fn objectstore_gateway_uploads_discovers_and_presigns_bundles() {
    let s3 = start_fake_s3();
    let dir = tmpdir("gateway");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let mut gateway = ObjectStoreGatewayConfig::new(
        "s3://lore-mesh-test/p5-gateway",
        "test-access-key-id",
        "test-secret-access-key",
    );
    gateway.provider = "compatible".into();
    gateway.region = "us-east-1".into();
    gateway.endpoint = Some(format!("http://{}", s3.addr));
    gateway.presign_endpoint = Some("https://loremesh-rustfs.orb.local".into());
    gateway.path_style = Some(true);
    cfg.object_store = Some(gateway.clone());
    assert!(!format!("{:?}", cfg).contains("test-secret-access-key"));
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let runner = Arc::clone(&srv);
    thread::spawn(move || runner.serve(listener));
    let admin = srv.admin_token().to_string();

    let (status, created) = call(
        addr,
        "POST",
        "/v1/repositories",
        Some(&admin),
        &Json::obj(vec![("name", Json::s("gateway-repo"))]),
    );
    assert_eq!(status, 201, "{}", created.dump());
    let repo_id = created.get_str("repo_id").unwrap().to_string();
    let base = format!("/v1/repositories/{repo_id}/object-bundles");

    let (status, _, _) = raw(addr, "GET", &format!("{base}/capabilities"), None, b"", &[]);
    assert_eq!(status, 401);

    let (status, caps) = call(
        addr,
        "GET",
        &format!("{base}/capabilities"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", caps.dump());
    assert_eq!(caps.get_bool("configured"), Some(true));
    assert_eq!(caps.get_bool("multi_repository"), Some(true));

    let first = b"LMWB1\0\0\0first-wasm-bundle-payload";
    let second = b"LMWB1\0\0\0second-wasm-bundle-payload";
    let (status, _, uploaded) = raw(
        addr,
        "PUT",
        &format!("{base}/replica-a/objects/first.lmb"),
        Some(&admin),
        first,
        &[("content-type", "application/octet-stream")],
    );
    assert_eq!(status, 201, "{}", String::from_utf8_lossy(&uploaded));
    let (status, _, _) = raw(
        addr,
        "PUT",
        &format!("{base}/replica-a/objects/second.lmb"),
        Some(&admin),
        second,
        &[("content-type", "application/octet-stream")],
    );
    assert_eq!(status, 201);
    let (status, _, _) = raw(
        addr,
        "PUT",
        &format!("{base}/replica-a/objects/bad.lmb"),
        Some(&admin),
        b"not-a-bundle",
        &[],
    );
    assert_eq!(status, 400);

    let (status, latest) = call(
        addr,
        "GET",
        &format!("{base}/replica-a/latest"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", latest.dump());
    assert_eq!(
        latest.get_obj("object").and_then(|v| v.get_str("name")),
        Some("second.lmb")
    );
    let (status, latest_headers, _) = raw(
        addr,
        "GET",
        &format!("{base}/replica-a/latest"),
        Some(&admin),
        b"",
        &[],
    );
    assert_eq!(status, 200);
    assert_eq!(
        latest_headers.get("cache-control").map(String::as_str),
        Some("no-store")
    );
    let latest_url = latest.get_str("url").unwrap();
    assert!(latest_url.starts_with(&format!(
        "https://loremesh-rustfs.orb.local/lore-mesh-test/p5-gateway/lore-mesh/v1/wasm-repos/{repo_id}/replicas/replica-a/bundles/"
    )));
    assert!(latest_url.contains("X-Amz-Signature="));

    let (status, presign) = call(
        addr,
        "POST",
        &format!("{base}/replica-a/presign"),
        Some(&admin),
        &Json::obj(vec![
            ("method", Json::s("GET")),
            ("name", Json::s("first.lmb")),
            ("expires_seconds", Json::Num(60)),
        ]),
    );
    assert_eq!(status, 200, "{}", presign.dump());
    assert!(presign
        .get_str("url")
        .unwrap()
        .starts_with("https://loremesh-rustfs.orb.local/"));

    let (status, headers, downloaded) = raw(
        addr,
        "GET",
        &format!("{base}/replica-a/objects/first.lmb"),
        Some(&admin),
        b"",
        &[],
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&downloaded));
    assert_eq!(downloaded, first);
    assert_eq!(
        headers.get("x-lore-mesh-content-sha256").map(String::as_str),
        Some(sha_hex(first).as_str())
    );

    let (status, _) = call(
        addr,
        "POST",
        &format!("{base}/replica-a/presign"),
        Some(&admin),
        &Json::obj(vec![
            ("method", Json::s("PUT")),
            ("name", Json::s("../escape")),
        ]),
    );
    assert_eq!(status, 400);

    let (status, identity) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s("local")),
            ("subject", Json::s("gateway-reader")),
            (
                "scopes",
                Json::Arr(vec![Json::s(format!("repo:read:{repo_id}"))]),
            ),
        ]),
    );
    assert_eq!(status, 201, "{}", identity.dump());
    let reader = identity.get_str("token").unwrap().to_string();
    let (status, _) = call(
        addr,
        "GET",
        &format!("{base}/replica-a/latest"),
        Some(&reader),
        &Json::Null,
    );
    assert_eq!(status, 200);
    let (status, denied) = call(
        addr,
        "POST",
        &format!("{base}/replica-a/presign"),
        Some(&reader),
        &Json::obj(vec![
            ("method", Json::s("PUT")),
            ("name", Json::s("denied.lmb")),
        ]),
    );
    assert_eq!(status, 403, "{}", denied.dump());

    let (status, events) = call(
        addr,
        "GET",
        "/v1/events?since=0&limit=100",
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200);
    assert!(events
        .get_arr("items")
        .unwrap()
        .iter()
        .any(|event| event.get_str("event_type") == Some("objectstore.bundle.uploaded")));

    let mut invalid = gateway;
    invalid.secret_access_key.clear();
    let mut bad = ServerConfig::loopback("127.0.0.1:0", tmpdir("gateway-bad"));
    bad.object_store = Some(invalid);
    assert!(bad.validate().is_err());
}

#[test]
fn browser_session_cookie_enforces_origin_csrf_and_revocation() {
    let dir = tmpdir("browser-session");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    cfg.cors_allow_origins = vec!["https://web.example".to_string()];
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let runner = Arc::clone(&srv);
    thread::spawn(move || runner.serve(listener));
    let admin = srv.admin_token().to_string();

    let (status, headers, body) = raw(
        addr,
        "POST",
        "/v1/browser-sessions",
        Some(&admin),
        b"{}",
        &[
            ("origin", "https://web.example"),
            ("content-type", "application/json"),
        ],
    );
    assert_eq!(status, 201, "{}", String::from_utf8_lossy(&body));
    let set_cookie = headers.get("set-cookie").expect("set-cookie header");
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.contains("Secure"), "{set_cookie}");
    assert!(set_cookie.contains("SameSite=None"), "{set_cookie}");
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    assert!(cookie.contains('=') && !cookie.starts_with('='));

    let (status, _, body) = raw(
        addr,
        "POST",
        "/v1/browser-sessions",
        Some(&admin),
        b"{}",
        &[("origin", "https://evil.example")],
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&body));

    let (status, _, _) = raw(
        addr,
        "GET",
        "/v1/whoami",
        None,
        b"",
        &[("cookie", &cookie), ("origin", "https://web.example")],
    );
    assert_eq!(status, 200);

    let (status, _, _) = raw(
        addr,
        "GET",
        "/v1/whoami",
        None,
        b"",
        &[("cookie", &cookie)],
    );
    assert_eq!(status, 403, "cookie auth without an origin must be rejected");

    let (status, _, body) = raw(
        addr,
        "GET",
        "/v1/whoami",
        None,
        b"",
        &[("cookie", &cookie), ("origin", "https://evil.example")],
    );
    assert_eq!(status, 403);
    let parsed = lo_server_core::json::parse(std::str::from_utf8(&body).unwrap()).unwrap();
    assert_eq!(parsed.get_str("code"), None);
    assert_eq!(
        parsed
            .get_obj("error")
            .and_then(|error| error.get_str("code")),
        Some("ORIGIN_NOT_ALLOWED")
    );

    let (status, _, body) = raw(
        addr,
        "POST",
        "/v1/repositories",
        None,
        br#"{"name":"cookie-repo"}"#,
        &[
            ("cookie", &cookie),
            ("origin", "https://web.example"),
            ("content-type", "application/json"),
        ],
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&body));
    let parsed = lo_server_core::json::parse(std::str::from_utf8(&body).unwrap()).unwrap();
    assert_eq!(
        parsed
            .get_obj("error")
            .and_then(|error| error.get_str("code")),
        Some("CSRF_HEADER_REQUIRED")
    );

    let (status, _, body) = raw(
        addr,
        "POST",
        "/v1/repositories",
        None,
        br#"{"name":"cookie-repo"}"#,
        &[
            ("cookie", &cookie),
            ("origin", "https://web.example"),
            ("x-lore-mesh-session", "1"),
            ("content-type", "application/json"),
        ],
    );
    assert_eq!(status, 201, "{}", String::from_utf8_lossy(&body));

    let (status, headers, _) = raw(
        addr,
        "OPTIONS",
        "/v1/repositories",
        None,
        b"",
        &[
            ("origin", "https://web.example"),
            ("access-control-request-method", "POST"),
            ("access-control-request-headers", "content-type, x-lore-mesh-session"),
        ],
    );
    assert_eq!(status, 204);
    assert_eq!(
        headers.get("access-control-allow-credentials").map(String::as_str),
        Some("true")
    );
    assert!(headers
        .get("access-control-allow-headers")
        .unwrap()
        .contains("x-lore-mesh-session"));

    let (status, created) = call(
        addr,
        "POST",
        "/v1/identities",
        Some(&admin),
        &Json::obj(vec![
            ("issuer", Json::s("local")),
            ("subject", Json::s("cookie-reader")),
            ("scopes", Json::Arr(vec![])),
        ]),
    );
    assert_eq!(status, 201, "{}", created.dump());
    let identity_id = created
        .get_obj("identity")
        .and_then(|identity| identity.get_str("identity_id"))
        .unwrap()
        .to_string();
    let user_token = created.get_str("token").unwrap().to_string();
    let (status, headers, _) = raw(
        addr,
        "POST",
        "/v1/browser-sessions",
        Some(&user_token),
        b"{}",
        &[("origin", "https://web.example")],
    );
    assert_eq!(status, 201);
    let user_cookie = headers
        .get("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (status, _) = call(
        addr,
        "POST",
        &format!("/v1/identities/{identity_id}/revoke"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200);
    let (status, _, body) = raw(
        addr,
        "GET",
        "/v1/whoami",
        None,
        b"",
        &[("cookie", &user_cookie), ("origin", "https://web.example")],
    );
    assert_eq!(status, 403, "{}", String::from_utf8_lossy(&body));
    let parsed = lo_server_core::json::parse(std::str::from_utf8(&body).unwrap()).unwrap();
    assert_eq!(
        parsed
            .get_obj("error")
            .and_then(|error| error.get_str("code")),
        Some("ACCOUNT_REVOKED")
    );

    let (status, _, body) = raw(
        addr,
        "DELETE",
        "/v1/browser-sessions/current",
        None,
        b"",
        &[
            ("cookie", &cookie),
            ("origin", "https://web.example"),
            ("x-lore-mesh-session", "1"),
        ],
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let parsed = lo_server_core::json::parse(std::str::from_utf8(&body).unwrap()).unwrap();
    assert_eq!(parsed.get_bool("revoked"), Some(true));
    let (status, _, _) = raw(
        addr,
        "GET",
        "/v1/whoami",
        None,
        b"",
        &[("cookie", &cookie), ("origin", "https://web.example")],
    );
    assert_eq!(status, 401);
}

#[test]
fn objectstore_gateway_multipart_resume_index_and_leases() {
    let s3 = start_fake_s3();
    let dir = tmpdir("gateway-multipart");
    let mut cfg = ServerConfig::loopback("127.0.0.1:0", dir.clone());
    let mut gateway = ObjectStoreGatewayConfig::new(
        "s3://lore-mesh-test/p5-gateway-multipart",
        "test-access-key-id",
        "test-secret-access-key",
    );
    gateway.provider = "compatible".into();
    gateway.region = "us-east-1".into();
    gateway.endpoint = Some(format!("http://{}", s3.addr));
    gateway.presign_endpoint = Some(format!("http://{}", s3.addr));
    gateway.path_style = Some(true);
    cfg.object_store = Some(gateway);
    let srv = Arc::new(Server::new(cfg).unwrap());
    let listener = srv.bind().unwrap();
    let addr = listener.local_addr().unwrap();
    let runner = Arc::clone(&srv);
    thread::spawn(move || runner.serve(listener));
    let admin = srv.admin_token().to_string();
    let (status, created) = call(
        addr,
        "POST",
        "/v1/repositories",
        Some(&admin),
        &Json::obj(vec![("name", Json::s("multipart-repo"))]),
    );
    assert_eq!(status, 201, "{}", created.dump());
    let repo_id = created.get_str("repo_id").unwrap().to_string();
    let repo_base = format!("/v1/repositories/{repo_id}/object-bundles");
    let base = format!("{repo_base}/replica-a");

    let part_one = b"LMWB1\0\0\0multipart-part-one-".to_vec();
    let part_two = b"multipart-part-two".to_vec();
    let mut whole = part_one.clone();
    whole.extend_from_slice(&part_two);
    let sha = sha_hex(&whole);

    let (status, started) = call(
        addr,
        "POST",
        &format!("{base}/uploads"),
        Some(&admin),
        &Json::obj(vec![
            ("name", Json::s("multi.lmb")),
            ("content_sha256", Json::s(&sha)),
        ]),
    );
    assert_eq!(status, 201, "{}", started.dump());
    let upload_id = started.get_str("upload_id").unwrap().to_string();
    let upload_base = format!("{base}/uploads/{upload_id}");

    for (part_number, bytes) in [(1u32, &part_one), (2u32, &part_two)] {
        let (status, presigned) = call(
            addr,
            "POST",
            &format!("{upload_base}/parts/{part_number}/presign"),
            Some(&admin),
            &Json::obj(vec![
                ("name", Json::s("multi.lmb")),
                ("content_sha256", Json::s(&sha)),
                ("expires_seconds", Json::Num(60)),
            ]),
        );
        assert_eq!(status, 200, "{}", presigned.dump());
        let url = presigned.get_str("url").unwrap();
        assert!(url.contains(&format!("partNumber={part_number}")));
        assert!(url.contains(&format!("uploadId={upload_id}")));
        let target = url.strip_prefix(&format!("http://{}", s3.addr)).unwrap();
        let (status, headers, body) = raw(
            s3.addr,
            "PUT",
            target,
            None,
            bytes,
            &[("content-type", "application/octet-stream")],
        );
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        assert!(headers.get("etag").is_some());
    }

    let (status, listed) = call(
        addr,
        "GET",
        &format!("{upload_base}/parts?name=multi.lmb&content_sha256={sha}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", listed.dump());
    let parts = listed.get_arr("parts").unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].get_i64("part_number"), Some(1));
    assert_eq!(parts[1].get_i64("part_number"), Some(2));

    let complete_body = Json::obj(vec![
        ("name", Json::s("multi.lmb")),
        ("content_sha256", Json::s(&sha)),
        (
            "parts",
            Json::Arr(
                parts
                    .iter()
                    .map(|part| {
                        Json::obj(vec![
                            (
                                "part_number",
                                Json::Num(part.get_i64("part_number").unwrap()),
                            ),
                            ("etag", Json::s(part.get_str("etag").unwrap())),
                            ("size", Json::Num(part.get_i64("size").unwrap())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]);
    let (status, completed) = call(
        addr,
        "POST",
        &format!("{upload_base}/complete"),
        Some(&admin),
        &complete_body,
    );
    assert_eq!(status, 200, "{}", completed.dump());
    assert_eq!(completed.get_bool("completed"), Some(true));
    assert_eq!(completed.get_str("content_sha256"), Some(sha.as_str()));
    assert!(completed.get_i64("index_revision").unwrap() >= 1);

    let (status, latest) = call(
        addr,
        "GET",
        &format!("{repo_base}/latest"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", latest.dump());
    assert_eq!(latest.get_str("replica"), Some("replica-a"));
    assert_eq!(
        latest
            .get_obj("object")
            .and_then(|object| object.get_str("name")),
        Some("multi.lmb")
    );
    let download_url = latest.get_str("url").unwrap();
    let download_target = download_url
        .strip_prefix(&format!("http://{}", s3.addr))
        .unwrap();
    let (status, _, downloaded) = raw(s3.addr, "GET", download_target, None, b"", &[]);
    assert_eq!(status, 200);
    assert_eq!(downloaded, whole);

    let (status, index) = call(
        addr,
        "GET",
        &format!("{repo_base}/index"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", index.dump());
    assert!(index
        .get_obj("index")
        .and_then(|value| value.get_i64("revision"))
        .unwrap()
        >= 1);
    assert_eq!(
        index
            .get_obj("index")
            .and_then(|value| value.get_obj("replicas"))
            .and_then(|value| value.get_obj("replica-a"))
            .and_then(|value| value.get_str("name")),
        Some("multi.lmb")
    );

    let (status, reconciled) = call(
        addr,
        "POST",
        &format!("{upload_base}/complete"),
        Some(&admin),
        &complete_body,
    );
    assert_eq!(status, 200, "{}", reconciled.dump());
    assert_eq!(reconciled.get_bool("reconciled"), Some(true));

    let (status, lease) = call(
        addr,
        "POST",
        &format!("{repo_base}/lease/acquire"),
        Some(&admin),
        &Json::obj(vec![
            ("owner", Json::s("replica-b")),
            ("ttl_ms", Json::Num(30_000)),
        ]),
    );
    assert_eq!(status, 200, "{}", lease.dump());
    assert!(lease
        .get_obj("lease")
        .and_then(|value| value.get_i64("fencing_token"))
        .unwrap()
        >= 1);
    let (status, unavailable) = call(
        addr,
        "POST",
        &format!("{repo_base}/lease/acquire"),
        Some(&admin),
        &Json::obj(vec![("owner", Json::s("replica-c"))]),
    );
    assert_eq!(status, 409, "{}", unavailable.dump());
    assert_eq!(
        unavailable
            .get_obj("error")
            .and_then(|error| error.get_str("code")),
        Some("OBJECTSTORE_LEASE_UNAVAILABLE")
    );
    let (status, renewed) = call(
        addr,
        "POST",
        &format!("{repo_base}/lease/renew"),
        Some(&admin),
        &Json::obj(vec![
            ("lease", lease.get_obj("lease").unwrap().clone()),
            ("etag", Json::s(lease.get_str("etag").unwrap())),
            ("ttl_ms", Json::Num(30_000)),
        ]),
    );
    assert_eq!(status, 200, "{}", renewed.dump());
    let (status, released) = call(
        addr,
        "POST",
        &format!("{repo_base}/lease/release"),
        Some(&admin),
        &Json::obj(vec![
            ("lease", renewed.get_obj("lease").unwrap().clone()),
            ("etag", Json::s(renewed.get_str("etag").unwrap())),
        ]),
    );
    assert_eq!(status, 200, "{}", released.dump());
    assert_eq!(
        released
            .get_obj("lease")
            .and_then(|value| value.get_bool("released")),
        Some(true)
    );
    let (status, stale) = call(
        addr,
        "POST",
        &format!("{repo_base}/lease/renew"),
        Some(&admin),
        &Json::obj(vec![
            ("lease", lease.get_obj("lease").unwrap().clone()),
            ("etag", Json::s(lease.get_str("etag").unwrap())),
        ]),
    );
    assert_eq!(status, 409, "{}", stale.dump());
    assert_eq!(
        stale
            .get_obj("error")
            .and_then(|error| error.get_str("code")),
        Some("OBJECTSTORE_LEASE_LOST")
    );

    let (status, aborted) = call(
        addr,
        "POST",
        &format!("{base}/uploads"),
        Some(&admin),
        &Json::obj(vec![
            ("name", Json::s("aborted.lmb")),
            ("content_sha256", Json::s(&sha)),
        ]),
    );
    assert_eq!(status, 201);
    let abort_upload = aborted.get_str("upload_id").unwrap();
    let (status, aborted_result) = call(
        addr,
        "DELETE",
        &format!("{base}/uploads/{abort_upload}?name=aborted.lmb&content_sha256={sha}"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", aborted_result.dump());
    assert_eq!(aborted_result.get_bool("aborted"), Some(true));
    let (status, _) = call(
        addr,
        "GET",
        &format!(
            "{base}/uploads/{abort_upload}/parts?name=aborted.lmb&content_sha256={sha}"
        ),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 404);

    let presigned_upload = b"LMWB1\0\0\0presigned-legacy-bundle".to_vec();
    let (status, presigned) = call(
        addr,
        "POST",
        &format!("{base}/presign"),
        Some(&admin),
        &Json::obj(vec![
            ("method", Json::s("PUT")),
            ("name", Json::s("legacy.lmb")),
        ]),
    );
    assert_eq!(status, 200, "{}", presigned.dump());
    let target = presigned
        .get_str("url")
        .unwrap()
        .strip_prefix(&format!("http://{}", s3.addr))
        .unwrap();
    let (status, _, _) = raw(s3.addr, "PUT", target, None, &presigned_upload, &[]);
    assert_eq!(status, 200);
    let (status, indexed) = call(
        addr,
        "POST",
        &format!("{base}/objects/legacy.lmb/index"),
        Some(&admin),
        &Json::Null,
    );
    assert_eq!(status, 200, "{}", indexed.dump());
    assert_eq!(indexed.get_bool("indexed"), Some(true));
}
