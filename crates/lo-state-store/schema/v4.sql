-- Lo control-state SQLite schema v4: durable domain aggregate snapshots with version CAS.
CREATE TABLE IF NOT EXISTS domain_aggregates (
  kind TEXT NOT NULL,
  aggregate_id TEXT NOT NULL,
  version INTEGER NOT NULL CHECK (version >= 0),
  state_json TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (kind, aggregate_id)
);
