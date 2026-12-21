# Lo TypeScript SDK (V0.1.0)

Package: `@loremesh/sdk` (`bindings/typescript`)

## Supported contract versions

| Surface | Version |
|---|---|
| SDK | 0.1.0 |
| Control Plane HTTP contract (`contracts/openapi/lo-control-plane-v1.yaml`) | 1.0.0 (OpenAPI 3.0.3) |
| Transfer Frame / protocol | 1 |
| Event envelope schema | 1.0 |

The SDK is generated from contract sources and checked for drift:

- `src/generated/openapi.ts`: 28 component schemas, 34 operations from OpenAPI.
- `src/generated/events.ts`: canonical EventEnvelope validator from `contracts/events/event-envelope.schema.json`.
- `src/generated/frames.ts`: TransferFrame validator from `contracts/frames/transfer-frame.schema.json`.

## Runtime capability matrix

- **Node.js 20+ (verified here on 24.22.0)**: supported V0.1 runtime for Control Plane, SSE, Task Handle and Data Plane transfer; executed against a real Lo Server in conformance tests.
- **Browser Chromium headless (verified smoke)**: ESM bundle import, JSON Schema validators, CapabilityHandle, WebCrypto SHA-256, injected-fetch client call. Cross-origin server SSE and local VCS are not verified.
- **Browser local VCS / WASM / OPFS / IndexedDB**: Experimental/DEFERRED; no Stable claim without dedicated Spike evidence.

## Compatibility and migration

V0.1.0 is the first release, so there is no previous SDK API to migrate from. Compatibility rules:

1. SDK minor versions may add optional fields, methods and generated contracts; they must not remove or rename existing Stable APIs.
2. Breaking changes to required request/response fields, event envelopes or TransferFrame semantics require a new SDK major version.
3. The TypeScript SDK version evolves independently of Lo Server. Contract `1.0.0` is the supported target range for this release.
4. Calls that encounter a newer server contract version should be upgraded via a new SDK minor/patch compatibility release; do not bypass Gateway authorization or authentication.
5. Generated code is immutable output; changes belong in contracts and then `npm run generate`.

### Server wire compatibility note

The Lo Server in this workspace still emits the legacy event wire shape (`seq`, `event_type`, `timestamp`) while `contracts/events/event-envelope.schema.json` defines the canonical envelope (`schema_version`, `sequence`, `kind`, `class`, `occurred_at`, `operation_id`, `correlation_id`). The SDK defaults to strict `wireFormat: 'canonical'`; explicit `wireFormat: 'legacy'` or `'auto'` normalizes the legacy shape and validates the resulting canonical envelope. This is recorded as a server-contract gap, not a silent weakening of strict validation. Server adoption of the canonical envelope is required before removing the adapter.

## Examples

Minimal examples are in `bindings/typescript/README.md`: client/auth injection, capability query, controlled transfer upload, TaskHandle wait/cancel, and SSE resume.

## Verification evidence

- `docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/generated-client-drift.log`
- `docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/typescript-sdk-conformance.log`
- `docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/browser-runtime-smoke.log`
- `docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/typescript-runtime-capability-matrix.json`
- `docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/typescript-sdk-release-manifest.json`
