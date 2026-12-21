# Sync State Matrix (P2-04)

| State | Trigger | Effect | Recovery |
|---|---|---|---|
| PLANNED | plan from local/remote heads, policy version, capability snapshot | read-only plan, no mutation | rebuild plan |
| TRANSFERRING | content upload/pull after revalidate | files/objects only | resume from object/frame state |
| TRANSFER_VERIFIED | hashes verified against plan | no refs mutated | continue closure |
| LINK_CLOSURE_VERIFIED | all revision/link dependencies present | ready for CAS | continue or fail |
| REF_PUBLISHED | CAS succeeds on remote | head updated | done |
| PARTIAL_SUCCESS | multiple remotes: some succeed, some fail | successful remotes kept, failed retained | retry failed remotes independently |
| CANCELLED | explicit cancel before publication | no partial ref publish | replan |
| OUTCOME_UNKNOWN | transport/CAS response ambiguous | no guessed success; remote reconciled before retry | read remote state, reconcile OperationId |
| FAILED | stale plan/CAS conflict/link closure error | remote head preserved | replan from fresh heads |

## Guarantees tested

- Stale plan detects changed remote head, policy version or capability snapshot; CAS conflict never overwrites a newer remote head.
- Link closure is verified before publishing dependent refs.
- Remote coordination is per-remote with independent failure; default `integration_remote`, explicit `--all` in API (`execute_many` / all remotes).
- No remote-to-remote bridge; Lore adapter remains the only path to Lore.
- Two clients: client A pushes rev-2; client B Pull applies to UpToDate; divergent heads both preserved; concurrent CAS second client gets StalePlan rather than last-writer-wins.
