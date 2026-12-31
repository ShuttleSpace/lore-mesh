// Incremental SHA-256 for browser bundle streaming. WebCrypto only exposes a
// one-shot digest, which would force the whole bundle into memory.

const INITIAL_STATE = [
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
  0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const ROUND_CONSTANTS = [
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const ROUND_WORDS = new Uint32Array(64);

function rotateRight(value, bits) {
  return (value >>> bits) | (value << (32 - bits));
}

function compress(state, block, offset) {
  for (let index = 0; index < 16; index += 1) {
    const position = offset + index * 4;
    ROUND_WORDS[index] = (
      (block[position] << 24)
      | (block[position + 1] << 16)
      | (block[position + 2] << 8)
      | block[position + 3]
    ) >>> 0;
  }
  for (let index = 16; index < 64; index += 1) {
    const first = ROUND_WORDS[index - 15];
    const second = ROUND_WORDS[index - 2];
    const sigma0 = rotateRight(first, 7) ^ rotateRight(first, 18) ^ (first >>> 3);
    const sigma1 = rotateRight(second, 17) ^ rotateRight(second, 19) ^ (second >>> 10);
    ROUND_WORDS[index] = (ROUND_WORDS[index - 16] + sigma0 + ROUND_WORDS[index - 7] + sigma1) >>> 0;
  }

  let a = state[0];
  let b = state[1];
  let c = state[2];
  let d = state[3];
  let e = state[4];
  let f = state[5];
  let g = state[6];
  let h = state[7];

  for (let index = 0; index < 64; index += 1) {
    const sum1 = rotateRight(e, 6) ^ rotateRight(e, 11) ^ rotateRight(e, 25);
    const choice = (e & f) ^ (~e & g);
    const temp1 = (h + sum1 + choice + ROUND_CONSTANTS[index] + ROUND_WORDS[index]) >>> 0;
    const sum0 = rotateRight(a, 2) ^ rotateRight(a, 13) ^ rotateRight(a, 22);
    const majority = (a & b) ^ (a & c) ^ (b & c);
    const temp2 = (sum0 + majority) >>> 0;
    h = g;
    g = f;
    f = e;
    e = (d + temp1) >>> 0;
    d = c;
    c = b;
    b = a;
    a = (temp1 + temp2) >>> 0;
  }

  state[0] = (state[0] + a) >>> 0;
  state[1] = (state[1] + b) >>> 0;
  state[2] = (state[2] + c) >>> 0;
  state[3] = (state[3] + d) >>> 0;
  state[4] = (state[4] + e) >>> 0;
  state[5] = (state[5] + f) >>> 0;
  state[6] = (state[6] + g) >>> 0;
  state[7] = (state[7] + h) >>> 0;
}

function toBytes(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  throw new TypeError('SHA-256 input must be bytes');
}

function hexDigest(state) {
  return state.map((word) => word.toString(16).padStart(8, '0')).join('');
}

export class IncrementalSha256 {
  constructor() {
    this._state = INITIAL_STATE.slice();
    this._buffer = new Uint8Array(64);
    this._bufferLength = 0;
    this._byteLength = 0;
  }

  update(value) {
    const bytes = toBytes(value);
    this._byteLength += bytes.length;
    let offset = 0;

    if (this._bufferLength > 0) {
      const needed = 64 - this._bufferLength;
      const take = Math.min(needed, bytes.length);
      this._buffer.set(bytes.subarray(0, take), this._bufferLength);
      this._bufferLength += take;
      offset += take;
      if (this._bufferLength === 64) {
        compress(this._state, this._buffer, 0);
        this._bufferLength = 0;
      }
    }

    while (bytes.length - offset >= 64) {
      compress(this._state, bytes, offset);
      offset += 64;
    }

    if (offset < bytes.length) {
      this._buffer.set(bytes.subarray(offset), 0);
      this._bufferLength = bytes.length - offset;
    }
    return this;
  }

  digestHex() {
    const state = this._state.slice();
    const tail = new Uint8Array(128);
    tail.set(this._buffer.subarray(0, this._bufferLength), 0);
    tail[this._bufferLength] = 0x80;
    const paddedLength = this._bufferLength < 56 ? 64 : 128;
    const bitLength = this._byteLength * 8;
    const high = Math.floor(bitLength / 0x100000000) >>> 0;
    const low = bitLength % 0x100000000;
    const lengthOffset = paddedLength - 8;
    tail[lengthOffset] = (high >>> 24) & 0xff;
    tail[lengthOffset + 1] = (high >>> 16) & 0xff;
    tail[lengthOffset + 2] = (high >>> 8) & 0xff;
    tail[lengthOffset + 3] = high & 0xff;
    tail[lengthOffset + 4] = (low >>> 24) & 0xff;
    tail[lengthOffset + 5] = (low >>> 16) & 0xff;
    tail[lengthOffset + 6] = (low >>> 8) & 0xff;
    tail[lengthOffset + 7] = low & 0xff;
    compress(state, tail, 0);
    if (paddedLength === 128) compress(state, tail, 64);
    return hexDigest(state);
  }
}

export async function sha256Hex(value) {
  const bytes = toBytes(value);
  const subtle = globalThis.crypto?.subtle;
  if (subtle?.digest) {
    const digest = await subtle.digest('SHA-256', bytes);
    return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
  }
  return new IncrementalSha256().update(bytes).digestHex();
}
