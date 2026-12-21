Policy is stored as JSON at `tools/architecture-check/crate-admission-policy.json` and copied below for audit.

```json
{
  "schema_version": "1.0",
  "approved_crates": {
    "lo-domain": {"owner": "Domain Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-contracts-generated": {"owner": "API/Contract Lead", "phase": "Phase 0", "admission_adr": "ADR-001"},
    "lo-host": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-api": {"owner": "API/Contract Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-host-native": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-host-apple": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-host-android": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-host-ohos": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-host-web": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-state-store": {"owner": "Persistence Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-testkit": {"owner": "Quality Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "lo-cli": {"owner": "API/Contract Lead", "phase": "Phase 0", "admission_adr": "ADR-002"},
    "host-matrix": {"owner": "Platform Lead", "phase": "Phase 0", "admission_adr": "ADR-002"}
  },
  "allowed_edges": {
    "lo-domain": [],
    "lo-contracts-generated": [],
    "lo-host": ["lo-domain"],
    "lo-api": ["lo-domain", "lo-host"],
    "lo-host-native": ["lo-host"],
    "lo-host-apple": ["lo-host"],
    "lo-host-android": ["lo-host"],
    "lo-host-ohos": ["lo-host"],
    "lo-host-web": ["lo-host"],
    "lo-state-store": ["lo-domain", "lo-api", "rusqlite", "sha2"],
    "lo-testkit": ["lo-domain", "lo-api", "lo-host", "lo-state-store"],
    "lo-cli": ["lo-domain", "lo-api", "lo-host", "lo-state-store"],
    "host-matrix": ["lo-host", "lo-host-native", "lo-host-apple", "lo-host-android", "lo-host-ohos", "lo-host-web"]
  },
  "forbidden_dependencies": {
    "*": ["tokio", "lore", "lore-core", "lore-store", "lore-internal"],
    "lo-domain": ["tokio", "rusqlite", "sqlite3", "serde", "axum", "tauri", "gtk", "winapi", "lore"]
  }
}
```
