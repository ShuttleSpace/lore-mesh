use lo_contracts_generated::data_plane::{
    BundleManifest, DataPlaneEvent, DataPlaneEventEventType, FragmentChunk, FragmentHeader, Link,
    Revision, TransferCapability, TransferFrame, TransferFrameFrameType,
};
use prost::Message;

#[test]
fn protobuf_data_plane_messages_roundtrip() {
    let frame = TransferFrame {
        protocol_version: 1,
        operation_id: "op-1".into(),
        session_id: "session-1".into(),
        frame_id: 7,
        sequence_no: 3,
        frame_type: TransferFrameFrameType::Data as i32,
        payload_length: 4,
        content_hash: "a".repeat(64),
        compression: "zstd".into(),
        dictionary_id: Some("dict-1".into()),
        declared_uncompressed_len: 4,
        object_id: "obj-1".into(),
        offset: 0,
        total_size: 4,
        payload: b"data".to_vec(),
    };
    let bytes = frame.encode_to_vec();
    let decoded = TransferFrame::decode(bytes.as_slice()).unwrap();
    assert_eq!(decoded, frame);
    assert_eq!(decoded.frame_type(), TransferFrameFrameType::Data);

    let event = DataPlaneEvent {
        protocol_version: 1,
        event_id: "evt-1".into(),
        session_id: "session-1".into(),
        sequence_no: 3,
        event_type: DataPlaneEventEventType::FrameAck as i32,
        content_hash: "b".repeat(64),
        payload: b"ack".to_vec(),
    };
    let decoded = DataPlaneEvent::decode(event.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded, event);

    let manifest = BundleManifest {
        bundle_id: "bundle-1".into(),
        format_version: 1,
        fragments: vec![FragmentHeader {
            fragment_id: "frag-1".into(),
            format_version: 1,
            payload_size: 4,
            content_hash: "c".repeat(64),
            compression: Some("none".into()),
        }],
        links: vec![Link {
            link_id: "link-1".into(),
            source_revision: "r1".into(),
            target_revision: "r2".into(),
            link_kind: 1,
            target_path: None,
        }],
        revisions: vec![Revision {
            revision_id: "r2".into(),
            repository_id: "repo-1".into(),
            parent_revision_id: "r1".into(),
            fragment_ids: vec!["frag-1".into()],
            message: Some("commit".into()),
        }],
        requires_clone_semantics: false,
    };
    assert_eq!(
        BundleManifest::decode(manifest.encode_to_vec().as_slice()).unwrap(),
        manifest
    );
    let chunk = FragmentChunk {
        fragment_id: "frag-1".into(),
        offset: 0,
        data: vec![1, 2, 3],
        final_chunk: true,
    };
    assert_eq!(
        FragmentChunk::decode(chunk.encode_to_vec().as_slice()).unwrap(),
        chunk
    );
    let cap = TransferCapability {
        capability_id: "cap-1".into(),
        subject: "alice".into(),
        repo_id: "repo-1".into(),
        direction: 1,
        max_bytes: 64,
        issued_at: 1,
        ttl_secs: 60,
        operation_id: "op-1".into(),
        object_scope: vec!["obj-1".into()],
    };
    assert_eq!(
        TransferCapability::decode(cap.encode_to_vec().as_slice()).unwrap(),
        cap
    );
}
