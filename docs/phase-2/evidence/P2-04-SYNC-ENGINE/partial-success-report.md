# Partial Success and Recovery Report (P2-04)

Tested by `sync_plan_stale_cas_link_closure_resume_cancel_unknown_partial` and `two_clients_push_pull_and_cas_without_last_writer_wins`.

- Multi-remote run with one healthy remote and one failing remote returns `PARTIAL_SUCCESS`: healthy remote publishes, failing remote retains its previous head and error, and a subsequent retry publishes without republishing/overwriting the successful remote.
- Transport fault `disconnect_before_confirm` yields `OUTCOME_UNKNOWN` with no publication; reconciliation reads remote state and returns to a safe state. `lost_after_commit` reconciles as published.
- Cancellation before publish returns `CANCELLED` and preserves remote heads.
- Resume after interruption preserves already verified transfer state and continues without duplicate object registration.
- Stale plan/CAS tests confirm remote newer head is preserved and caller receives a structured stale-plan/CAS error.
