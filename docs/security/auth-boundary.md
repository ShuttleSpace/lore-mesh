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

## Explicit non-claims / remaining integration boundaries

- External OIDC discovery/JWKS validation, PKCE/authorization-code flow, and third-party IdP session mapping are **not** implemented in V0.1. The built-in device flow uses a client identifier and admin approval; production deployments should put an authenticating identity provider in front of or replace this boundary before claiming external OIDC interoperability.
- The local admin token path remains an explicit development/local mode.
- Direct TLS termination is supported with `--tls-cert`/`--tls-key` (rustls); a TLS listener does not serve plaintext requests. Trusted reverse-proxy deployment with `--trusted-proxy` remains supported. HTTP/2, gRPC and Datagram transports are not implemented yet; the server speaks HTTP/1.1.

## Audit key lifecycle

- `state/audit-signing.key` is the active Ed25519 checkpoint-signing key.
- `state/audit-keyring.json` retains previous public verification keys. `POST /v1/audit/rotate-key` creates a new active key, preserves old keys for checkpoint/anchor verification, and signs the current audit head with the new key.
- `state/audit-checkpoint.json` is the latest signed checkpoint. With `LO_AUDIT_ANCHOR` configured, every checkpoint is appended to the external anchor file; startup fails closed if the ledger, checkpoint, anchor, or keyring verification fails.
- The file anchor is the implemented WORM-style append adapter; an HTTP/WORM service adapter remains an explicit deployment integration boundary.
