# Conflict Session Schema (P2-06)

A durable conflict session (`lo-merge-core`, line-oriented canonical record) contains:

- Identity: `session_id`, `conflict` (`path`, `kind` in Content/DeleteModify/PathCollision/Link/AssetGroup, binary flag, base/ours/theirs entries).
- Policy binding: `policy_hash`, `validator_version`, `config`.
- Candidates: `id`, `label`, `source_revision`, `source_path`, `content_hash` (SHA-256 recomputed by host), bytes, asset-group member choices, `whole_version`; candidates added only via trusted-tier resolver or explicit host record.
- Validations: candidate id, trusted flag, validator id/version/config/policy hash, ok/reasons.
- Decisions: accepted candidate, actor, expected_version, new version, accepted flag.
- Approvals: approval id, approver, candidate id, content hash, policy hash, validator version, expiry sequence.
- Publish plan: candidate/content hash/source revision/policy hash/validator version/approval id/session version; host confirms CAS publish separately (`mark_published`) and no Lore state is written by the session.

State transitions: Open -> Accepted -> Authorized -> PublishPlanned -> Published, with versioned optimistic concurrency on every decision/validation/authorization/publish action. Validation, acceptance, authorization and publication are distinct steps; a stale version conflict never overwrites a concurrent decision. Sessions save/load (`save`/`load`) preserve state for resume.

## Boundaries

- Resolver proposes candidates only; Validator validates only; neither accepts/authorizes/publishes.
- Third-party resolver/validator automatic installation is disabled in V0.1; only built-in Provider/Validator plus explicitly trusted registered tiers are executable.
- Mixed asset-group choices require a trusted validator, explicit approval ID(s), and are accepted/authorized/published via separate steps.
