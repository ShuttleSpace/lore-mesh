# Transfer Resume and Fault Report (P2-03)

- Dedupe/resume: `flow_window_payload_and_resume_dedupe` sends chunks, injects duplicate frame IDs/chunks, disconnects and reconnects, then asserts contiguous received bytes, no double-count and completion only after `confirm_remote`.
- Flow control: receiver rejects payloads above window (`WindowExceeded`) and payloads above 64 KiB (`FrameTooLarge`); credit/window restored by ACK. Server enforces 1 MiB request limit and capability `max_bytes`.
- Capability scope: `capability_binding_ttl_size_and_bomb_rejected` rejects wrong subject/repo/direction/operation/object, expired TTL, oversize bytes and compression-bomb declared lengths.
- Server session test `transfer_capability_window_dedupe_hash_limits_and_confirmation` validates scoped token, hash mismatch, duplicate/replay frame, early complete rejection (409), byte-limit enforcement (413), REGISTERED state without remote confirmation, expired capability rejection (403 CAPABILITY_EXPIRED), and audit verification after transfer.
- Interrupted sessions remain resumable by session/object state and are persisted by server store. Memory budget: receiver caps window/object sizes; server caps request body (1 MiB) and payload (64 KiB).
