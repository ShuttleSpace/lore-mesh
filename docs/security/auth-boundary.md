# V0.1 Authentication Boundary

V0.1 ships as a local single-admin, single-organization deployment.

- Bootstrap access uses a locally generated high-entropy administrator token stored with owner-only permissions (`state/admin.token`, mode `0600`); `LO_ADMIN_TOKEN` is an explicit operator override.
- Repository capabilities and identity records carry stable `issuer` + `subject` identifiers, so a future OIDC adapter can map them without rewriting authorization checks.
- Token hashes, online revocation checks, and owner/role checks apply to critical control-plane operations. Audit events record the acting subject.
- V0.1 does **not** implement full OIDC device authorization, refresh-token rotation/family replay detection, or organization key recovery. These are integration boundaries, not claimed capabilities.
- TLS termination and trusted-proxy deployment are the operator's responsibility until the HTTP protocol replacement (review P0-02) lands; bind to loopback for local use.
