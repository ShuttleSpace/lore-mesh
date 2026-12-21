// Generated from contracts/frames/transfer-frame.schema.json. Do not edit.
function typeOk(schema: any, v: unknown): boolean {
  if (schema.const !== undefined) return v === schema.const;
  if (schema.enum) return schema.enum.includes(v as never);
  if (schema.type === 'object') return typeof v === 'object' && v !== null && !Array.isArray(v);
  if (schema.type === 'array') return Array.isArray(v);
  if (schema.type === 'string') return typeof v === 'string';
  if (schema.type === 'integer') return typeof v === 'number' && Number.isInteger(v);
  if (schema.type === 'number') return typeof v === 'number' && Number.isFinite(v);
  if (schema.type === 'boolean') return typeof v === 'boolean';
  return true;
}
function validateJsonSchema(schema: any, v: unknown): boolean {
  if (!typeOk(schema, v)) return false;
  if (schema.type === 'object') {
    const obj = v as Record<string, unknown>;
    for (const req of schema.required || []) if (!(req in obj)) return false;
    for (const [k, sub] of Object.entries(schema.properties || {})) if (k in obj && !validateJsonSchema(sub, obj[k])) return false;
  }
  if (schema.type === 'array' && schema.items) return (v as unknown[]).every((x) => validateJsonSchema(schema.items, x));
  if (schema.type === 'string') {
    const s = v as string;
    if (schema.minLength !== undefined && s.length < schema.minLength) return false;
    if (schema.maxLength !== undefined && s.length > schema.maxLength) return false;
    if (schema.pattern && !new RegExp(schema.pattern).test(s)) return false;
    if (schema.format === 'date-time' && Number.isNaN(Date.parse(s))) return false;
  }
  if (schema.type === 'integer' || schema.type === 'number') {
    const n = v as number;
    if (schema.minimum !== undefined && n < schema.minimum) return false;
    if (schema.maximum !== undefined && n > schema.maximum) return false;
  }
  return true;
}
export interface TransferFrame {
  "protocol_version": 1;
  "operation_id": string;
  "session_id": string;
  "frame_id": number;
  "sequence_no": number;
  "frame_type": "DATA" | "ACK" | "FINISH";
  "payload_length": number;
  "content_hash": string;
  "compression": "none" | "zstd" | "zstd-raw";
  "dictionary_id"?: unknown;
  "declared_uncompressed_len": number;
  "object_id": string;
  "offset": number;
  "total_size": number;
  "payload": string;
}
export const TransferFrameSchema = {
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://loremesh.dev/contracts/frames/transfer-frame-v1.schema.json",
  "title": "Lo Transfer Frame v1",
  "type": "object",
  "required": [
    "protocol_version",
    "operation_id",
    "session_id",
    "frame_id",
    "sequence_no",
    "frame_type",
    "payload_length",
    "content_hash",
    "compression",
    "declared_uncompressed_len",
    "object_id",
    "offset",
    "total_size",
    "payload"
  ],
  "properties": {
    "protocol_version": {
      "const": 1
    },
    "operation_id": {
      "type": "string",
      "minLength": 1
    },
    "session_id": {
      "type": "string",
      "minLength": 1
    },
    "frame_id": {
      "type": "integer",
      "minimum": 1
    },
    "sequence_no": {
      "type": "integer",
      "minimum": 0
    },
    "frame_type": {
      "enum": [
        "DATA",
        "ACK",
        "FINISH"
      ]
    },
    "payload_length": {
      "type": "integer",
      "minimum": 0,
      "maximum": 65536
    },
    "content_hash": {
      "type": "string",
      "pattern": "^[0-9a-fA-F]{64}$"
    },
    "compression": {
      "enum": [
        "none",
        "zstd",
        "zstd-raw"
      ]
    },
    "dictionary_id": {
      "type": [
        "string",
        "null"
      ]
    },
    "declared_uncompressed_len": {
      "type": "integer",
      "minimum": 0,
      "maximum": 67108864
    },
    "object_id": {
      "type": "string",
      "minLength": 1
    },
    "offset": {
      "type": "integer",
      "minimum": 0
    },
    "total_size": {
      "type": "integer",
      "minimum": 1,
      "maximum": 67108864
    },
    "payload": {
      "type": "string",
      "contentEncoding": "base64",
      "maxLength": 87384
    }
  },
  "$comment": "Transfer Capability is a short-lived signed/opaque grant bound to subject, repo_id, direction, max_bytes, TTL, operation_id and object scope. States are QUEUED, SENT, RECEIVED, HASH_VERIFIED, REGISTERED, REMOTE_CONFIRMED; only REMOTE_CONFIRMED completes an object. Max window is 256 KiB and max object 64 MiB."
} as const;
export function validateTransferFrame(value: unknown): value is TransferFrame {
  return validateJsonSchema(TransferFrameSchema, value);
}

