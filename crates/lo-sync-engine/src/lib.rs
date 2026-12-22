//! Data Plane transfer protocol and remote synchronization engine.
pub mod persist;
pub mod sync;
pub mod transfer;
pub use persist::*;
pub use sync::*;
pub use transfer::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    fn cap(id: &str, scope: &[&str]) -> TransferCapability {
        TransferCapability {
            capability_id: format!("cap-{id}"),
            subject: "alice".into(),
            repo_id: "repo-1".into(),
            direction: Direction::Upload,
            max_bytes: 1000,
            issued_at: 100,
            ttl_secs: 60,
            operation_id: "op-1".into(),
            object_scope: scope.iter().map(|s| s.to_string()).collect(),
        }
    }
    fn frame(seq: u64, offset: u64, data: &[u8], total: u64, hash: String) -> TransferFrame {
        TransferFrame {
            protocol_version: 1,
            operation_id: "op-1".into(),
            session_id: "cap-t1".into(),
            frame_id: seq,
            sequence_no: seq,
            frame_type: FrameType::Data,
            payload_length: data.len() as u32,
            content_hash: hash,
            compression: "none".into(),
            dictionary_id: None,
            declared_uncompressed_len: data.len() as u64,
            object_id: "obj-1".into(),
            offset,
            total_size: total,
            payload: data.to_vec(),
        }
    }
    #[test]
    fn flow_window_payload_and_resume_dedupe() {
        let mut s = TransferSession::new(cap("t1", &["obj-1"]), 8);
        let data = b"hello world";
        let hash = sha256_hex(data);
        let f1 = frame(1, 0, &data[..5], data.len() as u64, hash.clone());
        let f2 = frame(2, 5, &data[5..], data.len() as u64, hash);
        assert_eq!(s.receive(f1.clone()).unwrap(), TransferState::Received);
        // unacknowledged bytes consume window, next frame exceeds window
        assert_eq!(
            s.receive(f2.clone()),
            Err(TransferError::WindowExceeded {
                outstanding: 5,
                window: 8,
                incoming: 6
            })
        );
        s.ack(1, 5).unwrap();
        assert_eq!(s.receive(f2).unwrap(), TransferState::HashVerified);
        // duplicate frame after reconnect is deduped and doesn't bill window/capability
        s.disconnect();
        s.reconnect();
        let before = s.used_bytes;
        assert_eq!(s.receive(f1).unwrap(), TransferState::HashVerified);
        assert_eq!(s.used_bytes, before);
        assert_eq!(s.register("obj-1").unwrap(), TransferState::Registered);
        assert!(!s.is_complete("obj-1"));
        assert_eq!(
            s.confirm_remote("obj-1").unwrap(),
            TransferState::RemoteConfirmed
        );
        assert!(s.is_complete("obj-1"));
        // oversized frame rejected
        let mut big = frame(
            9,
            0,
            &vec![0u8; MAX_FRAME_PAYLOAD + 1],
            100000,
            "0".repeat(64),
        );
        big.payload_length = big.payload.len() as u32;
        big.declared_uncompressed_len = big.payload.len() as u64;
        assert!(matches!(
            big.validate(),
            Err(TransferError::FrameTooLarge(_))
        ));
    }
    #[test]
    fn capability_binding_ttl_size_and_bomb_rejected() {
        let c = cap("t2", &["obj-1"]);
        let mut s = TransferSession::new(c, 100000);
        let data = b"data";
        let hash = sha256_hex(data);
        let f = frame(1, 0, data, 4, hash);
        let wrong_session = TransferFrame {
            session_id: "other-session".into(),
            ..f.clone()
        };
        assert!(matches!(
            s.receive(wrong_session),
            Err(TransferError::CapabilityDenied(_))
        ));
        let mut s2 = TransferSession::new(cap("t3", &["obj-1"]), 1000);
        assert!(matches!(
            s2.receive(TransferFrame {
                session_id: "cap-t3".into(),
                operation_id: "other-op".into(),
                ..f.clone()
            }),
            Err(TransferError::CapabilityDenied(_))
        ));
        // TTL expiry
        let mut s3 = TransferSession::new(cap("t4", &["obj-1"]), 1000);
        s3.now = 1000;
        assert_eq!(
            s3.receive(TransferFrame {
                session_id: "cap-t4".into(),
                ..f.clone()
            }),
            Err(TransferError::CapabilityExpired)
        );
        // object scope
        let mut s4 = TransferSession::new(cap("t5", &["other"]), 1000);
        assert!(matches!(
            s4.receive(TransferFrame {
                session_id: "cap-t5".into(),
                ..f
            }),
            Err(TransferError::CapabilityDenied(_))
        ));
        // compression bomb ratio
        let mut bomb = self::frame(1, 0, &[0u8; 10], 1000000, "0".repeat(64));
        bomb.compression = "zstd-raw".into();
        bomb.declared_uncompressed_len = 1_000_000;
        assert_eq!(bomb.validate(), Err(TransferError::CompressionBomb));
    }
    #[test]
    fn sync_plan_stale_cas_link_closure_resume_cancel_unknown_partial() {
        let mut remote = RemoteStore::new("origin");
        let base = RevisionNode {
            revision_id: "r1".into(),
            parents: vec![],
            links: vec![],
            payload_hash: "h1".into(),
            fragments: vec![],
            attachments: vec![],
        };
        remote.seed_revision(base.clone());
        remote.seed_ref("main", "r1");
        let l2 = RevisionNode {
            revision_id: "r2".into(),
            parents: vec!["r1".into()],
            links: vec![LinkRecord {
                link_id: "l1".into(),
                target_revision: "r1".into(),
                target_path: None,
            }],
            payload_hash: "h2".into(),
            fragments: vec![],
            attachments: vec![],
        };
        let local = LocalRepo {
            revisions: BTreeMap::from([("r1".into(), base.clone()), ("r2".into(), l2.clone())]),
            refs: BTreeMap::from([("main".into(), "r2".into())]),
        };
        let plan = SyncEngine::plan(&remote, &local, "main", "pol1", "cap1");
        assert_eq!(plan.direction, SyncDirection::Push);
        let mut op = SyncEngine::begin("op1", plan.clone());
        // stale policy is rejected
        assert!(matches!(
            SyncEngine::execute(&mut op, &mut remote, "pol2", "cap1", TransportFault::None),
            Err(SyncError::StalePlan { .. })
        ));
        let mut op2 = SyncEngine::begin(
            "op1",
            SyncEngine::plan(&remote, &local, "main", "pol1", "cap1"),
        );
        assert_eq!(
            SyncEngine::execute(
                &mut op2,
                &mut remote,
                "pol1",
                "cap1",
                TransportFault::DropAfterRefCommit
            )
            .unwrap(),
            OpState::OutcomeUnknown
        );
        assert_eq!(
            SyncEngine::reconcile(&mut op2, &remote).unwrap(),
            OpState::RefPublished
        );
        assert_eq!(remote.head("main").unwrap().head, "r2");
        // CAS competition: stale plan cannot overwrite remote new head
        let stale = SyncEngine::plan(
            &RemoteStore {
                refs: BTreeMap::from([(
                    "main".into(),
                    RefState {
                        head: "r1".into(),
                        cas_token: 1,
                    },
                )]),
                next_token: 2,
                ..remote.clone()
            },
            &local,
            "main",
            "pol1",
            "cap1",
        );
        let mut op3 = SyncEngine::begin("op3", stale);
        // expected token from stale remote won't match current remote (token advanced)
        assert!(matches!(
            SyncEngine::execute(&mut op3, &mut remote, "pol1", "cap1", TransportFault::None),
            Err(SyncError::StalePlan { .. })
        ));
        // link closure missing target
        let bad = RevisionNode {
            revision_id: "r3".into(),
            parents: vec!["r2".into()],
            links: vec![LinkRecord {
                link_id: "l2".into(),
                target_revision: "missing".into(),
                target_path: None,
            }],
            payload_hash: "h3".into(),
            fragments: vec![],
            attachments: vec![],
        };
        let mut local_bad = local.clone();
        local_bad.revisions.insert("r3".into(), bad);
        local_bad.refs.insert("main".into(), "r3".into());
        let plan_bad = SyncEngine::plan(&remote, &local_bad, "main", "pol1", "cap1");
        let mut op_bad = SyncEngine::begin("op4", plan_bad);
        assert!(matches!(
            SyncEngine::execute(
                &mut op_bad,
                &mut remote,
                "pol1",
                "cap1",
                TransportFault::None
            ),
            Err(SyncError::LinkClosureIncomplete { .. })
        ));
        assert_eq!(remote.head("main").unwrap().head, "r2");
        // cancel before publish leaves remote untouched
        let mut op_cancel = SyncEngine::begin(
            "op5",
            SyncEngine::plan(&remote, &local, "main", "pol1", "cap1"),
        );
        SyncEngine::cancel(&mut op_cancel).unwrap();
        assert_eq!(
            SyncEngine::execute(
                &mut op_cancel,
                &mut remote,
                "pol1",
                "cap1",
                TransportFault::None
            ),
            Err(SyncError::Cancelled)
        );
        // persistence roundtrip
        let path = std::env::temp_dir().join(format!("lo-sync-op-{}.txt", std::process::id()));
        SyncEngine::save_operation(&op2, &path).unwrap();
        let loaded = SyncEngine::load_operation(&path).unwrap();
        assert_eq!(loaded.state, OpState::RefPublished);
        let _ = std::fs::remove_file(path);
        // divergent plan preserves both heads
        let remote_div = RemoteStore {
            refs: BTreeMap::from([(
                "main".into(),
                RefState {
                    head: "r9".into(),
                    cas_token: 9,
                },
            )]),
            revisions: BTreeMap::from([(
                "r9".into(),
                RevisionNode {
                    revision_id: "r9".into(),
                    parents: vec!["r1".into()],
                    links: vec![],
                    payload_hash: "h9".into(),
                    fragments: vec![],
                    attachments: vec![],
                },
            )]),
            ..RemoteStore::new("origin")
        };
        let div = SyncEngine::plan(&remote_div, &local, "main", "pol1", "cap1");
        assert_eq!(div.direction, SyncDirection::Diverged);
        // multi-remote partial success: one succeeds, one fails link closure
        let mut r_ok = RemoteStore::new("r-ok");
        r_ok.seed_revision(base.clone());
        r_ok.seed_ref("main", "r1");
        let mut r_fail = RemoteStore::new("r-fail");
        r_fail.seed_revision(base.clone());
        r_fail.seed_ref("main", "r1");
        let p_ok = SyncEngine::plan(&r_ok, &local, "main", "pol1", "cap1");
        let p_bad2 = SyncEngine::plan(&r_fail, &local_bad, "main", "pol1", "cap1");
        let mut ops = vec![
            ("r-ok", &mut r_ok, SyncEngine::begin("a", p_ok)),
            ("r-fail", &mut r_fail, SyncEngine::begin("b", p_bad2)),
        ];
        let out = SyncEngine::execute_many(
            &mut ops,
            "pol1",
            "cap1",
            &[TransportFault::None, TransportFault::None],
        );
        assert_eq!(out.overall, OverallOutcome::PartialSuccess);
        drop(ops);
        assert_eq!(r_ok.head("main").unwrap().head, "r2");
        assert_eq!(r_fail.head("main").unwrap().head, "r1");
    }
    fn content_ref(id: &str, byte: char) -> ContentRef {
        ContentRef {
            id: id.into(),
            content_hash: std::iter::repeat(byte).take(64).collect(),
            size: 42,
        }
    }

    #[test]
    fn attachments_and_fragments_preserved_through_push_and_operation_persistence() {
        let mut remote = RemoteStore::new("origin");
        let frag = content_ref("frag-1", 'a');
        let att = content_ref("att-1", 'b');
        let node = RevisionNode {
            revision_id: "r1".into(),
            parents: vec![],
            links: vec![],
            payload_hash: "h1".into(),
            fragments: vec![frag.clone()],
            attachments: vec![att.clone()],
        };
        let local = LocalRepo {
            revisions: BTreeMap::from([("r1".into(), node)]),
            refs: BTreeMap::from([("main".into(), "r1".into())]),
        };
        let mut op = SyncEngine::begin(
            "op-content",
            SyncEngine::plan(&remote, &local, "main", "pol1", "cap1"),
        );
        assert_eq!(
            SyncEngine::execute(&mut op, &mut remote, "pol1", "cap1", TransportFault::None)
                .unwrap(),
            OpState::RefPublished
        );
        assert_eq!(remote.fragments.get("frag-1"), Some(&frag));
        assert_eq!(remote.attachments.get("att-1"), Some(&att));
        assert_eq!(remote.revisions["r1"].fragments, vec![frag.clone()]);
        assert_eq!(remote.revisions["r1"].attachments, vec![att.clone()]);

        let path = std::env::temp_dir().join(format!("lo-sync-content-{}.op", std::process::id()));
        SyncEngine::save_operation(&op, &path).unwrap();
        let loaded = SyncEngine::load_operation(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.plan.upload_revisions.len(), 1);
        assert_eq!(loaded.plan.upload_revisions[0].fragments, vec![frag]);
        assert_eq!(loaded.plan.upload_revisions[0].attachments, vec![att]);
    }

    #[test]
    fn conflict_session_publication_cas_and_content_preservation() {
        use lo_domain::{
            BranchId, ConflictDecision, ConflictResolutionSession, ConflictSessionState, RepoId,
            RevisionId, SessionId, ValidatorStamp,
        };
        let mut remote = RemoteStore::new("origin");
        let remote_node = RevisionNode {
            revision_id: "r-remote".into(),
            parents: vec![],
            links: vec![],
            payload_hash: "hr".into(),
            fragments: vec![],
            attachments: vec![],
        };
        remote.seed_revision(remote_node);
        remote.seed_ref("main", "r-remote");
        let frag = content_ref("frag-local", 'c');
        let att = content_ref("att-local", 'd');
        let local_node = RevisionNode {
            revision_id: "r-local".into(),
            parents: vec!["r-base".into()],
            links: vec![],
            payload_hash: "hl".into(),
            fragments: vec![frag.clone()],
            attachments: vec![att.clone()],
        };
        let local = LocalRepo {
            revisions: BTreeMap::from([
                (
                    "r-base".into(),
                    RevisionNode {
                        revision_id: "r-base".into(),
                        parents: vec![],
                        links: vec![],
                        payload_hash: "hb".into(),
                        fragments: vec![],
                        attachments: vec![],
                    },
                ),
                ("r-local".into(), local_node),
            ]),
            refs: BTreeMap::from([("main".into(), "r-local".into())]),
        };
        let local_id = RevisionId::parse("r-local").unwrap();
        let mut session = ConflictResolutionSession::new(
            SessionId::parse("sess-1").unwrap(),
            RepoId::parse("repo-1").unwrap(),
            BranchId::parse("main").unwrap(),
            None,
            local_id.clone(),
            RevisionId::parse("r-remote").unwrap(),
        )
        .unwrap();
        session
            .resolve(
                1,
                ConflictDecision::KeepLocal {
                    revision: local_id.clone(),
                },
                "rule-1",
                ValidatorStamp::new("validator", "1", "cfg").unwrap(),
            )
            .unwrap();
        let result =
            publish_conflict_session(&mut remote, &local, "main", &mut session, 2).unwrap();
        assert_eq!(result.revision_id, "r-local");
        assert_eq!(result.published_nodes, 2);
        assert_eq!(session.state, ConflictSessionState::Published);
        assert_eq!(remote.head("main").unwrap().head, "r-local");
        assert_eq!(remote.fragments.get("frag-local"), Some(&frag));
        assert_eq!(remote.attachments.get("att-local"), Some(&att));

        // A stale session cannot overwrite a moved remote head.
        let mut stale = ConflictResolutionSession::new(
            SessionId::parse("sess-2").unwrap(),
            RepoId::parse("repo-1").unwrap(),
            BranchId::parse("main").unwrap(),
            None,
            local_id,
            RevisionId::parse("r-remote").unwrap(),
        )
        .unwrap();
        stale
            .resolve(
                1,
                ConflictDecision::KeepRemote {
                    revision: RevisionId::parse("r-remote").unwrap(),
                },
                "rule-1",
                ValidatorStamp::new("validator", "1", "cfg").unwrap(),
            )
            .unwrap();
        let before = remote.clone();
        let err = publish_conflict_session(&mut remote, &local, "main", &mut stale, 2).unwrap_err();
        assert!(matches!(err, SyncError::CasConflict { .. }));
        assert_eq!(remote, before);
        assert_eq!(stale.state, ConflictSessionState::Resolved);
    }
}
