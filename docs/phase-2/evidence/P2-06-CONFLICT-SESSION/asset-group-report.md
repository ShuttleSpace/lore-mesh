# Asset Group and Binary Conflict Report (P2-06)

- Binary conflicts default to complete-version selection: `ConflictSession::open` emits whole-version `ours`/`theirs` candidates; `accept_candidate` rejects a binary candidate when `whole_version == false`. Candidate bytes from one side are never line-merged.
- Asset Group conflict with mixed member choices (`a=ours`, `b=theirs`) requires trusted validator results and explicit approval IDs. `validate_candidate` returns `ApprovalRequired` without approval; built-in validator rejects empty non-mixed candidate content and untrusted/mismatched validator versions/tiers are rejected (`ValidatorUntrusted`, `ValidatorVersionMismatch`).
- Untrusted resolver candidates are rejected; validation failures (`report.ok == false`) cannot be accepted; acceptance before validation fails `ValidationRequired`; authorization before acceptance fails `AuthorizationRequired`; publish plan requires accepted+validated+valid approval.
- Concurrent decision versioning: two sessions at same version, one accepts, the other's stale-version accept fails `VersionConflict`; stale-version publish confirmation fails `VersionConflict`.
- Validator failure, untrusted validator, version mismatch and stale CAS publish revalidation boundaries are covered by `validator_failure_untrusted_version_and_cas_revalidation_boundaries`.
- Session save/load preserves Published state/version and conflict data for resumability.
