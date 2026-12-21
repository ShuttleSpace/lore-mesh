# Transfer Protocol v1 (P2-03)

- Frame schema: `contracts/frames/transfer-frame.schema.json`; protobuf messages `TransferFrame` and `TransferCapability` in `contracts/protobuf/lo_data_plane.proto`.
- Protocol version is 1. Frames carry protocol_version, operation_id, session_id, frame_id, sequence_no, frame_type (`DATA|ACK|FINISH`), payload_length, 64-hex content_hash, compression (`none|zstd|zstd-raw`), optional dictionary_id, declared_uncompressed_len, object_id, offset, total_size and payload.
- Limits enforced by `TransferFrame::validate` and `TransferReceiver`: max frame payload 64 KiB, max receive window 256 KiB, max object 64 MiB, compression ratio cap 100x (compression-bomb rejection), monotonic offsets and duplicate frame handling.
- Transfer Capability is bound to subject, repo_id, direction, max_bytes, TTL (issued_at/ttl_secs), operation_id and object scope; expiry and binding mismatches are rejected.
- Session states: `QUEUED -> SENT -> RECEIVED -> HASH_VERIFIED -> REGISTERED -> REMOTE_CONFIRMED`. Only explicit remote confirmation marks an object complete; server sessions expose `REGISTERED` until `confirm_remote`.
- Disconnect resume: receiver retains per-object contiguous bytes/hash state and ignores duplicate frame IDs/bytes after reconnect; ACK updates flow-control window.
- Server data plane is exposed through Lo Server `/v1/transfer/sessions/*` (scoped capability token, frames, complete); Lore backend port is never exposed to clients. Browser Fetch Streaming remains a separate deferred capability.
