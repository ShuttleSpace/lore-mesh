import assert from 'node:assert/strict';
import { LoServerClient } from '../src/remote.js';
import { normalizeStorageError } from '../src/storage.js';

function jsonResponse(status, body, headers = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json', ...headers },
  });
}

function streamResponse(chunks, { delayMs = 0 } = {}) {
  const encoder = new TextEncoder();
  return new Response(new ReadableStream({
    async start(controller) {
      for (const chunk of chunks) {
        if (delayMs) await new Promise((resolve) => setTimeout(resolve, delayMs));
        controller.enqueue(encoder.encode(chunk));
      }
      controller.close();
    },
  }), { status: 200, headers: { 'content-type': 'text/event-stream' } });
}

{
  assert.throws(
    () => new LoServerClient({ baseUrl: 'file:///tmp/server', token: 'secret' }),
    /http or https/,
  );
  assert.throws(
    () => new LoServerClient({ baseUrl: 'https://server.example', token: '' }),
    /token is required/,
  );
}

{
  const quota = new Error('simulated quota');
  quota.name = 'QuotaExceededError';
  const normalized = normalizeStorageError(quota, 'upload queue write');
  assert.equal(normalized.code, 'STORAGE_QUOTA_EXCEEDED');
  assert.equal(normalized.name, 'QuotaExceededError');
  assert.match(normalized.message, /upload queue write/);
  assert.equal(normalized.cause, quota);
}

{
  const calls = [];
  const client = new LoServerClient({
    baseUrl: 'https://server.example/',
    token: 'synthetic-token',
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      if (url.endsWith('/capabilities')) {
        return jsonResponse(200, { configured: true, multi_repository: true });
      }
      if (url.includes('/objects/snap.lmb') && init.method === 'PUT') {
        return jsonResponse(201, {
          published: true,
          content_sha256: 'abc',
        }, { 'x-operation-id': 'op-1' });
      }
      if (url.includes('/objects/snap.lmb') && init.method === 'GET') {
        return new Response(new Uint8Array([0x4c, 0x4d]), {
          status: 200,
          headers: { 'x-lore-mesh-content-sha256': 'hash' },
        });
      }
      if (url.endsWith('/presign')) {
        return jsonResponse(200, {
          method: 'PUT',
          name: 'snap.lmb',
          url: 'https://objects.example/bucket/key?X-Amz-Signature=secret-signature',
          expires_in: 60,
          expires_at: 123,
        });
      }
      if (url.endsWith('/latest')) {
        return jsonResponse(200, { object: null, url: null });
      }
      return jsonResponse(404, { error: { code: 'NOT_FOUND', message: 'missing' } });
    },
  });

  const caps = await client.capabilities('repo-1');
  assert.equal(caps.configured, true);
  assert.equal(calls[0].init.headers.Authorization, 'Bearer synthetic-token');
  assert.match(calls[0].url, /\/v1\/repositories\/repo-1\/object-bundles\/capabilities$/);

  const uploaded = await client.uploadBundle('repo-1', 'replica-a', 'snap.lmb', new Uint8Array([1, 2]));
  assert.equal(uploaded.content_sha256, 'abc');
  assert.equal(calls[1].init.method, 'PUT');
  assert.equal(calls[1].init.headers['Content-Type'], 'application/octet-stream');
  assert.ok(calls[1].init.headers['Authorization'].startsWith('Bearer '));

  const downloaded = await client.downloadBundle('repo-1', 'replica-a', 'snap.lmb');
  assert.deepEqual(Array.from(downloaded.bytes), [0x4c, 0x4d]);
  assert.equal(downloaded.contentSha256, 'hash');

  const latest = await client.latestBundle('repo-1', 'replica-a');
  assert.equal(latest.object, null);
}

{
  let fetchAttempt = 0;
  let presignAttempt = 0;
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl: async (url) => {
      if (url.endsWith('/presign')) {
        presignAttempt += 1;
        return jsonResponse(200, {
          url: `https://objects.example/key?signature=${presignAttempt}`,
          expires_in: 60,
          expires_at: 123,
        });
      }
      fetchAttempt += 1;
      if (fetchAttempt === 1) return new Response('expired', { status: 403 });
      return new Response('', { status: 200 });
    },
  });
  const result = await client.uploadBundleViaPresign(
    'repo-1',
    'replica-a',
    'snap.lmb',
    new Uint8Array([1, 2, 3]),
  );
  assert.equal(result.uploaded, true);
  assert.equal(presignAttempt, 2);
  assert.equal(fetchAttempt, 2);
}

{
  let attempts = 0;
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl: async (url) => {
      if (url.endsWith('/presign')) {
        attempts += 1;
        return jsonResponse(200, {
          url: `https://objects.example/key?signature=${attempts}`,
          expires_in: 60,
          expires_at: 123,
        });
      }
      attempts += 1;
      throw new TypeError('network down');
    },
  });
  await assert.rejects(
    () => client.uploadBundleViaPresign('repo-1', 'replica-a', 'snap.lmb', new Uint8Array([1])),
    (error) => {
      assert.equal(error.code, 'UPLOAD_OUTCOME_UNKNOWN');
      assert.equal(error.outcomeUnknown, true);
      assert.equal(error.retryable, false);
      assert.doesNotMatch(error.message, /signature=/);
      return true;
    },
  );
  assert.equal(attempts, 2, 'one presign plus one PUT, never retry ambiguous PUT');
}

{
  let gets = 0;
  let presigns = 0;
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl: async (url) => {
      if (url.endsWith('/presign')) {
        presigns += 1;
        return jsonResponse(200, {
          url: `https://objects.example/key?signature=${presigns}`,
          expires_in: 60,
          expires_at: 123,
        });
      }
      gets += 1;
      if (gets === 1) throw new TypeError('temporary network failure');
      return new Response('ok', { status: 200 });
    },
  });
  const response = await client.fetchPresignedObject({
    repoId: 'repo-1',
    replicaId: 'replica-a',
    method: 'GET',
    name: 'snap.lmb',
  });
  assert.equal(await response.text(), 'ok');
  assert.equal(gets, 2);
  assert.equal(presigns, 2);
}

{
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'top-secret-token',
    fetchImpl: async () => jsonResponse(500, {
      error: {
        code: 'SERVER_FAILURE',
        message: 'failed with top-secret-token at https://objects.example/key?X-Amz-Signature=leak',
      },
    }),
  });
  await assert.rejects(
    () => client.capabilities('repo-1'),
    (error) => {
      assert.equal(error.code, 'SERVER_FAILURE');
      assert.doesNotMatch(error.message, /top-secret-token/);
      assert.doesNotMatch(error.message, /X-Amz-Signature/);
      return true;
    },
  );
}

{
  const controller = new AbortController();
  const requests = [];
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl: async (url, init) => {
      requests.push({ url, headers: init.headers });
      if (requests.length === 1) {
        return streamResponse([
          'id: evt-1\nevent: repo.created\ndata: {"seq":1,"event_type":"repo.created"}\n\n',
          'id: evt-2\nevent: object.uploaded\ndata: {"seq":2,"event_type":"object.uploaded"}\n\n',
        ]);
      }
      return new Response(new ReadableStream({
        start(stream) {
          stream.enqueue(new TextEncoder().encode(
            'id: evt-3\nevent: object.uploaded\ndata: {"seq":3,"event_type":"object.uploaded"}\n\n',
          ));
        },
      }), { status: 200, headers: { 'content-type': 'text/event-stream' } });
    },
  });
  const events = [];
  for await (const event of client.events({
    since: 0,
    signal: controller.signal,
    retryDelayMs: 1,
  })) {
    events.push(event);
    if (events.length === 3) {
      controller.abort();
      break;
    }
  }
  assert.deepEqual(events.map((event) => event.json.seq), [1, 2, 3]);
  assert.equal(events[0].id, 'evt-1');
  assert.equal(requests.length, 2);
  assert.equal(requests[1].headers['Last-Event-ID'], 'evt-2');
  assert.match(requests[1].url, /\?since=2$/);
  assert.equal(requests[1].headers.Authorization, 'Bearer synthetic-token');
}

{
  const calls = [];
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    session: true,
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      if (url.includes('/lease/acquire')) {
        return jsonResponse(200, { lease: { owner: 'browser' }, etag: 'lease-etag' });
      }
      return jsonResponse(200, { ok: true });
    },
  });
  assert.equal(client.isSessionClient, true);
  await client.acquireIndexLease('repo-1', 'browser', 30000);
  assert.equal(calls[0].init.credentials, 'include');
  assert.equal(calls[0].init.headers.Authorization, undefined);
  assert.equal(calls[0].init.headers['x-lore-mesh-session'], '1');
  const asSession = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl: async () => jsonResponse(200, { ok: true }),
  }).asSessionClient();
  assert.equal(asSession.isSessionClient, true);
}

{
  const content = new Uint8Array(300);
  for (let index = 0; index < content.length; index += 1) content[index] = index & 0xff;
  const contentSha = await (await import('../src/sha256.js')).sha256Hex(content);
  const parts = new Map([[1, { part_number: 1, etag: 'etag-1', size: 100 }]]);
  let completeBody = null;
  let presignCalls = 0;
  let partTwoPuts = 0;
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    const parsed = new URL(url);
    calls.push({ url: parsed.toString(), method: init.method || 'GET', init });
    if (parsed.origin === 'https://server.example') {
      if (parsed.pathname.endsWith('/uploads') && init.method === 'POST') {
        return jsonResponse(201, { upload_id: 'upload-1' });
      }
      if (parsed.pathname.endsWith('/uploads/upload-1/parts') && init.method === 'GET') {
        return jsonResponse(200, {
          parts: Array.from(parts.values()).sort((a, b) => a.part_number - b.part_number),
        });
      }
      if (parsed.pathname.includes('/parts/') && parsed.pathname.endsWith('/presign')) {
        presignCalls += 1;
        const partNumber = Number(parsed.pathname.match(/parts\/(\d+)\/presign/)[1]);
        return jsonResponse(200, {
          url: `https://objects.example/bucket/key?partNumber=${partNumber}&uploadId=upload-1&sig=${presignCalls}`,
          expires_in: 60,
        });
      }
      if (parsed.pathname.endsWith('/uploads/upload-1/complete')) {
        completeBody = JSON.parse(init.body);
        return jsonResponse(200, {
          completed: true,
          content_sha256: contentSha,
          size: content.length,
        });
      }
    }
    if (parsed.origin === 'https://objects.example') {
      const partNumber = Number(parsed.searchParams.get('partNumber'));
      if (partNumber === 2 && partTwoPuts === 0) {
        partTwoPuts += 1;
        return new Response('expired', { status: 403 });
      }
      const start = (partNumber - 1) * 100;
      const slice = content.slice(start, Math.min(content.length, start + 100));
      assert.equal(init.credentials, 'omit');
      assert.equal(init.body.byteLength, slice.byteLength);
      const etag = `etag-${partNumber}-${parsed.searchParams.get('sig')}`;
      parts.set(partNumber, { part_number: partNumber, etag, size: slice.byteLength });
      return new Response('', { status: 200, headers: { etag } });
    }
    return jsonResponse(404, { error: { code: 'NOT_FOUND', message: 'missing' } });
  };
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl,
  });
  const states = [];
  const result = await client.uploadMultipartSource({
    repoId: 'repo-1',
    replicaId: 'replica-a',
    name: 'multi.lmb',
    contentSha256: contentSha,
    size: content.length,
    partSize: 100,
    readRange: async (start, length) => content.slice(start, start + length),
    state: {
      upload_id: 'upload-1',
      part_size: 100,
      parts: [{ part_number: 1, etag: 'etag-1', size: 100 }],
    },
    onStateChange: async (state) => states.push(state),
    requestTimeoutMs: 1000,
  });
  assert.equal(result.completed, true);
  assert.equal(completeBody.parts.length, 3);
  assert.deepEqual(completeBody.parts.map((part) => part.part_number), [1, 2, 3]);
  assert.equal(presignCalls, 3, 'resumed part 1 skipped; part 2 refreshed after 403');
  assert.equal(states.length, 3);
  assert.equal(states.at(-1).parts.length, 3);
  assert.equal(calls.some((call) => call.url.endsWith('/uploads')), false);
}

{
  const content = new Uint8Array(200).fill(7);
  const contentSha = await (await import('../src/sha256.js')).sha256Hex(content);
  let uploadFailures = 1;
  const listedParts = new Map();
  let completeCalls = 0;
  const client = new LoServerClient({
    baseUrl: 'https://server.example',
    token: 'synthetic-token',
    fetchImpl: async (url, init = {}) => {
      const parsed = new URL(url);
      if (parsed.origin === 'https://server.example') {
        if (parsed.pathname.endsWith('/uploads') && init.method === 'POST') {
          return jsonResponse(201, { upload_id: 'upload-2' });
        }
        if (parsed.pathname.endsWith('/uploads/upload-2/parts') && init.method === 'GET') {
          return jsonResponse(200, { parts: Array.from(listedParts.values()) });
        }
        if (parsed.pathname.includes('/parts/') && parsed.pathname.endsWith('/presign')) {
          const partNumber = Number(parsed.pathname.match(/parts\/(\d+)\/presign/)[1]);
          return jsonResponse(200, {
            url: `https://objects.example/bucket/key?partNumber=${partNumber}&sig=ok`,
            expires_in: 60,
          });
        }
        if (parsed.pathname.endsWith('/uploads/upload-2/complete')) {
          completeCalls += 1;
          return jsonResponse(200, { completed: true, content_sha256: contentSha });
        }
      }
      if (parsed.origin === 'https://objects.example') {
        if (uploadFailures > 0) {
          uploadFailures -= 1;
          throw new TypeError('lost response');
        }
        const partNumber = Number(parsed.searchParams.get('partNumber'));
        const start = (partNumber - 1) * 100;
        const size = content.length - start;
        listedParts.set(partNumber, { part_number: partNumber, etag: `e${partNumber}`, size });
        return new Response('', { status: 200, headers: { etag: `e${partNumber}` } });
      }
      return jsonResponse(404, { error: { code: 'NOT_FOUND', message: 'missing' } });
    },
  });
  let state = null;
  await assert.rejects(
    () => client.uploadMultipartSource({
      repoId: 'repo-1',
      replicaId: 'replica-a',
      name: 'resume.lmb',
      contentSha256: contentSha,
      size: content.length,
      partSize: 100,
      readRange: async (start, length) => content.slice(start, start + length),
      onStateChange: async (next) => { state = next; },
    }),
    (error) => {
      assert.equal(error.code, 'MULTIPART_PART_NOT_UPLOADED');
      assert.equal(error.retryable, true);
      return true;
    },
  );
  assert.ok(state?.upload_id);
  const resumed = await client.uploadMultipartSource({
    repoId: 'repo-1',
    replicaId: 'replica-a',
    name: 'resume.lmb',
    contentSha256: contentSha,
    size: content.length,
    partSize: 100,
    readRange: async (start, length) => content.slice(start, start + length),
    state,
    onStateChange: async (next) => { state = next; },
  });
  assert.equal(resumed.completed, true);
  assert.equal(listedParts.size, 2);
  assert.equal(completeCalls, 1);
}

console.log('REMOTE_CLIENT_UNIT PASS');
