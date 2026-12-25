# V0.1 Authentication Boundary

V0.1 ships as a local single-admin, single-organization deployment with an optional built-in device-authorization flow.

## Implemented

- Bootstrap access uses a locally generated high-entropy administrator token stored with owner-only permissions (`state/admin.token`, mode `0600`); `LO_ADMIN_TOKEN` is an explicit operator override.
- Repository capabilities and identity records carry stable `issuer` + `subject` identifiers, so an OIDC adapter can map them without rewriting authorization checks.
- Device authorization endpoints implement the device-code lifecycle:
  - `POST /v1/oauth/device_authorization` starts a pending request with a one-time user code.
  - `POST /v1/oauth/device/approve` (admin-authenticated) approves it.
  - `POST /v1/oauth/token` exchanges the approved device code for an access token and a refresh token.
- Refresh tokens are single-use and rotate on every exchange. Replay of a spent refresh token revokes the entire token family and the device, and fails closed with `REFRESH_REPLAY`.
- Access-token authentication re-checks device and identity status online, so device revocation takes effect immediately.
- Organization recovery keys can be rotated by an admin and consumed once to issue a recovery administrator credential; each use rotates the recovery key again.
- Token hashes, online revocation checks, and owner/role checks apply to critical control-plane operations. Audit events record the acting subject.
- External OIDC validation is supported with `--oidc-issuer`, optional `--oidc-audience`, and optional pinned `--oidc-jwks <jwks.json>`. Without a pinned file, the server fetches `/.well-known/openid-configuration`, verifies the configured issuer matches, and loads `jwks_uri`; issuer and `jwks_uri` URLs require HTTPS outside loopback (plain HTTP is accepted only for localhost tests); an unknown `kid` triggers a rate-limited JWKS refresh (minimum 30 seconds between refreshes). Bearer JWTs must match a provisioned `issuer` + `subject`, have a valid `kid`/`alg` signature (Ed25519 `EdDSA` or RSA `RS256`), satisfy `exp`/`nbf` and audience checks, and pass the same online identity/device checks as local tokens. Revoking the provisioned identity takes effect immediately; unknown subjects fail closed.
- The built-in PKCE authorization-code flow (`POST /v1/oauth/authorize` then `authorization_code` at `/v1/oauth/token`) is implemented with one-time S256-verified codes.

## Explicit non-claims / remaining integration boundaries

- Third-party IdP browser session mapping, issuer TLS/trust policy and production identity provisioning remain deployment integration boundaries. Operators must provision identities with matching `issuer` + `subject`; discovery/JWKS fetching and unknown-`kid` refresh are available, but the production deployment still needs a reviewed issuer trust, key-rotation and clock policy before claiming full external OIDC interoperability.
- The local admin token path remains an explicit development/local mode.
- Direct TLS termination is supported with `--tls-cert`/`--tls-key` (rustls); a TLS listener does not serve plaintext requests. Trusted reverse-proxy deployment with `--trusted-proxy` remains supported. HTTP/2 and gRPC data-plane streaming are supported (see `ADR-014`); Datagram transports are not implemented.

## Audit key lifecycle

- `state/audit-signing.key` is the active Ed25519 checkpoint-signing key.
- `state/audit-keyring.json` retains previous public verification keys. `POST /v1/audit/rotate-key` creates a new active key, preserves old keys for checkpoint/anchor verification, and signs the current audit head with the new key.
- `state/audit-checkpoint.json` is the latest signed checkpoint. With `LO_AUDIT_ANCHOR` configured, every checkpoint is appended to the external anchor file; startup fails closed if the ledger, checkpoint, anchor, or keyring verification fails.
- The file anchor is the implemented WORM-style append adapter; `--audit-worm-url` configures an HTTP(S) WORM sink that receives signed audit checkpoints via idempotent POST and fails closed when unavailable. `--audit-worm-auth-env <VAR>` reads the complete `Authorization` header value from an environment variable at send time (never from argv or logs) and sends it with every checkpoint POST. The external store must enforce authentication/authorization, object-lock and retention semantics; production object-lock policy and credential provisioning remain a deployment integration boundary.

Audit checkpoints remain verifiable after tail retention: `/v1/audit/verify` reloads and verifies the full `audit.jsonl` chain plus `audit-archive.jsonl` prefix against signed checkpoints/anchors.

Audit WORM anchors are sent with `X-WORM-Mode: COMPLIANCE` and optional `X-WORM-Retention-Seconds` (`--audit-worm-retention-secs`); non-loopback WORM URLs and OIDC issuers require HTTPS, zero retention is rejected at startup, and WORM authentication fails closed when the configured environment variable is missing or empty. The server still relies on the external WORM store enforcing object lock/retention semantics.
