# @loremesh/sdk

Official TypeScript SDK for the Lo remote Control Plane and controlled Data Plane.

## Install

```bash
npm install @loremesh/sdk
```

Requires a WHATWG `fetch`, `AbortSignal`, `crypto.subtle`, and ESM support (Node.js 20+ is the verified V0.1 runtime).

## Quick start

```ts
import { LoClient } from '@loremesh/sdk';

const lo = new LoClient({
  baseUrl: 'https://lo.example.com',
  token: async () => await credentialBroker.getToken(), // injected per request, never stored in logs
});

const repo = await lo.createRepository({ name: 'my-repo' });
console.log(repo.repo_id, await lo.listBranches(repo.repo_id));
```

## Controlled transfer upload

```ts
const capability = await lo.createTransferCapability(repo.repo_id, {
  direction: 'upload',
  objects: ['objects/hello.txt'],
  max_bytes: 1024 * 1024,
  ttl_seconds: 300,
  operation_id: 'op-upload-1',
});

// Capability Query: check direction, object scope, byte budget and expiry.
if (!lo.queryCapability(capability, { direction: 'upload', objectId: 'objects/hello.txt', bytes: data.length })) {
  throw new Error('capability does not allow this transfer');
}

const session = await lo.transfer.upload(capability, {
  objectId: 'objects/hello.txt',
  data, // Uint8Array; frames are bounded to 64 KiB and validated against the contract
  onProgress: (sent, total) => console.log(sent, total),
});
console.log(session.state); // REGISTERED
```

## Tasks and cancellation

```ts
const task = lo.taskHandle(operationId);
const state = await task.wait({ timeoutMs: 30_000, pollMs: 200 });
// AbortSignal or task.cancel() cancels local polling/waits; server-side task cancellation is not exposed by v1.
```

## Event stream

```ts
const controller = new AbortController();
for await (const event of lo.streamEvents({
  lastEventId: 42,
  signal: controller.signal,
  reconnect: true,
  wireFormat: 'canonical', // strict EventEnvelope validation
})) {
  console.log(event.sequence, event.kind, event.payload);
}
```

The canonical event contract is `contracts/events/event-envelope.schema.json`. The Phase 2/3 Lo Server currently emits a legacy wire shape (`seq`/`event_type`); until the server adopts the canonical envelope, opt in explicitly with `wireFormat: 'legacy'` or `'auto'`. The adapter is tested and validates the normalized canonical envelope; strict mode rejects legacy frames.

## Generated sources

DTOs and the operation table are generated from `contracts/openapi/lo-control-plane-v1.yaml`; event and frame validators are generated from their JSON Schemas. Do not edit `src/generated/**` by hand.

```bash
npm run generate
npm run check-drift
npm run build
npm test
```

## Compatibility and versioning

- SDK version `0.1.0` targets Lo Control Plane contract `1.0.0` (OpenAPI 3.0.3), Transfer protocol version `1`, EventEnvelope schema version `1.0`.
- SDK releases follow semantic versioning independently of Lo Server. Breaking contracts require a new SDK major; additive contract fields are backward-compatible.
- Browser ESM/schema/crypto smoke is verified, but browser local VCS/WASM/OPFS/IndexedDB are Experimental/DEFERRED. Node control-plane and transfer conformance against a real Lo Server is the V0.1 supported target.

See `docs/sdk/typescript/README.md` for compatibility, migration notes and verification evidence.
