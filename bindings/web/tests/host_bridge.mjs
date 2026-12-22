import assert from 'node:assert/strict';
import { createWebHostBridge } from '../src/host_bridge.js';

class FakeRoot {
  constructor() { this.files = new Map(); }
  async readFile(path) {
    if (!this.files.has(path)) { const e = new Error('missing'); e.name = 'NotFoundError'; throw e; }
    return this.files.get(path).slice();
  }
  async writeFile(path, bytes) { this.files.set(path, bytes.slice()); }
  async atomicWrite(path, bytes) { this.files.set(path, bytes.slice()); }
}

const root = new FakeRoot();
const bridge = createWebHostBridge({ root });
await bridge.atomicReplace('opfs://repo/state.bin', new Uint8Array([1, 2, 3]));
const handle = await bridge.open('opfs://repo/state.bin', true, true);
assert.equal(handle.kind, 'file');
assert.deepEqual(await bridge.read(handle.opaque_id, 1, 2), new Uint8Array([2, 3]));
assert.equal(await bridge.write(handle.opaque_id, 1, new Uint8Array([9, 8, 7, 6])), 4);
assert.equal(await bridge.size(handle.opaque_id), 5);
assert.equal(await bridge.seek(handle.opaque_id, -1, 'end'), 4);
const handle2 = await bridge.open('opfs://repo/state.bin', true, false);
await bridge.lock(handle.opaque_id, true);
await assert.rejects(() => bridge.lock(handle2.opaque_id, true), /locked/);
await bridge.unlock(handle.opaque_id);
await bridge.lock(handle2.opaque_id, false);
await bridge.unlock(handle2.opaque_id);
await bridge.close(handle2.opaque_id);
await bridge.fsync(handle.opaque_id);
assert.deepEqual([...root.files.get('repo/state.bin')], [1, 9, 8, 7, 6]);
await bridge.close(handle.opaque_id);
await assert.rejects(() => bridge.read(handle.opaque_id, 0, 1), /closed or unknown/);
await assert.rejects(() => bridge.call('missingMethod', []), /UNSUPPORTED|unknown host method/);
console.log('web host bridge passed');
