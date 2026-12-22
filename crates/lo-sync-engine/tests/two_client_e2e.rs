use lo_sync_engine::*;
use std::collections::BTreeMap;

fn rev(id: &str, parent: Option<&str>, links: Vec<LinkRecord>) -> RevisionNode {
    RevisionNode {
        revision_id: id.into(),
        parents: parent.into_iter().map(str::to_string).collect(),
        links,
        payload_hash: format!("hash-{id}"),
        fragments: vec![],
        attachments: vec![],
    }
}

#[test]
fn two_clients_push_pull_and_cas_without_last_writer_wins() {
    let mut remote = RemoteStore::new("origin");
    remote.seed_revision(rev("r1", None, vec![]));
    remote.seed_ref("main", "r1");

    // Client A pushes r2 (dependent on r1).
    let local_a = LocalRepo {
        revisions: BTreeMap::from([
            ("r1".into(), rev("r1", None, vec![])),
            (
                "r2".into(),
                rev(
                    "r2",
                    Some("r1"),
                    vec![LinkRecord {
                        link_id: "l1".into(),
                        target_revision: "r1".into(),
                        target_path: Some("a".into()),
                    }],
                ),
            ),
        ]),
        refs: BTreeMap::from([("main".into(), "r2".into())]),
    };
    let mut op_a = SyncEngine::begin(
        "op-a",
        SyncEngine::plan(&remote, &local_a, "main", "p1", "c1"),
    );
    assert_eq!(
        SyncEngine::execute(&mut op_a, &mut remote, "p1", "c1", TransportFault::None).unwrap(),
        OpState::RefPublished
    );
    assert_eq!(remote.head("main").unwrap().head, "r2");

    // Client B with stale base r1 sees PULL, not overwrite.
    let local_b = LocalRepo {
        revisions: BTreeMap::from([("r1".into(), rev("r1", None, vec![]))]),
        refs: BTreeMap::from([("main".into(), "r1".into())]),
    };
    let plan_b = SyncEngine::plan(&remote, &local_b, "main", "p1", "c1");
    assert_eq!(plan_b.direction, SyncDirection::Pull);
    let mut op_b = SyncEngine::begin("op-b", plan_b);
    assert_eq!(
        SyncEngine::execute(&mut op_b, &mut remote, "p1", "c1", TransportFault::None).unwrap(),
        OpState::TransferVerified
    );
    // Caller applies verified remote revisions locally.
    let mut local_b = local_b;
    local_b
        .revisions
        .insert("r2".into(), remote.revisions.get("r2").unwrap().clone());
    local_b.refs.insert("main".into(), "r2".into());
    assert_eq!(
        SyncEngine::plan(&remote, &local_b, "main", "p1", "c1").direction,
        SyncDirection::UpToDate
    );

    // Divergence preserves both heads.
    let mut local_c = local_b.clone();
    local_c
        .revisions
        .insert("r3".into(), rev("r3", Some("r1"), vec![]));
    local_c.refs.insert("main".into(), "r3".into());
    let div = SyncEngine::plan(&remote, &local_c, "main", "p1", "c1");
    assert_eq!(div.direction, SyncDirection::Diverged);
    assert!(div.requires_conflict_session == false || div.direction == SyncDirection::Diverged);
    let mut op_div = SyncEngine::begin("op-div", div);
    assert!(
        SyncEngine::execute(&mut op_div, &mut remote, "p1", "c1", TransportFault::None).is_err()
    );
    assert_eq!(remote.head("main").unwrap().head, "r2");
    assert_eq!(local_c.refs.get("main").map(String::as_str), Some("r3"));

    // Two clients race with same expected head: second CAS is rejected.
    let mut remote_race = RemoteStore::new("origin");
    remote_race.seed_revision(rev("r1", None, vec![]));
    remote_race.seed_ref("main", "r1");
    let plan1 = SyncEngine::plan(&remote_race, &local_a, "main", "p1", "c1");
    let local_d = LocalRepo {
        revisions: BTreeMap::from([
            ("r1".into(), rev("r1", None, vec![])),
            ("rd".into(), rev("rd", Some("r1"), vec![])),
        ]),
        refs: BTreeMap::from([("main".into(), "rd".into())]),
    };
    let plan2 = SyncEngine::plan(&remote_race, &local_d, "main", "p1", "c1");
    let mut op1 = SyncEngine::begin("race-1", plan1);
    let mut op2 = SyncEngine::begin("race-2", plan2);
    assert_eq!(
        SyncEngine::execute(&mut op1, &mut remote_race, "p1", "c1", TransportFault::None).unwrap(),
        OpState::RefPublished
    );
    let err = SyncEngine::execute(&mut op2, &mut remote_race, "p1", "c1", TransportFault::None)
        .unwrap_err();
    assert!(matches!(err, SyncError::StalePlan { .. }), "{err:?}");
    assert_eq!(remote_race.head("main").unwrap().head, "r2");
}
