# ADR-011 Direct TLS Termination with rustls

- Status: Accepted
- Date: 2026-12-22

## Decision
`lo-server-core` uses `rustls` with the `ring` provider and `rustls-pemfile` to terminate TLS directly when `--tls-cert` and `--tls-key` are configured. The listener accepts TLS connections only in this mode; plaintext requests are not served on the TLS port. Reverse-proxy deployment with `--trusted-proxy` remains supported.

## Consequences
- Public binds can satisfy the transport requirement without an external reverse proxy.
- The TLS implementation stays in-process and blocks one thread per connection, consistent with the current blocking server architecture.
- Certificate rotation requires restart until a reload hook is added.
