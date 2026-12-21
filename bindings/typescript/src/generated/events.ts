// Generated from contracts/events/event-envelope.schema.json. Do not edit.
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
export interface EventEnvelope {
  "schema_version": "1.0";
  "event_id": string;
  "sequence": number;
  "kind": string;
  "class": "domain" | "task" | "audit" | "progress";
  "durability"?: "persistent" | "coalescable";
  "occurred_at": string;
  "operation_id": unknown;
  "correlation_id": unknown;
  "payload": Record<string, unknown>;
}
export const EventEnvelopeSchema = {
  "$schema": "http://json-schema.org/draft-07/schema#",
  "$id": "https://lo.dev/schemas/events/event-envelope-v1.json",
  "title": "Lo Event Envelope (Domain/Task/Audit/Progress)",
  "type": "object",
  "required": [
    "schema_version",
    "event_id",
    "sequence",
    "kind",
    "class",
    "occurred_at",
    "operation_id",
    "correlation_id",
    "payload"
  ],
  "additionalProperties": false,
  "properties": {
    "schema_version": {
      "const": "1.0"
    },
    "event_id": {
      "type": "string",
      "minLength": 1
    },
    "sequence": {
      "type": "integer",
      "minimum": 0
    },
    "kind": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9_.-]{1,63}$"
    },
    "class": {
      "type": "string",
      "enum": [
        "domain",
        "task",
        "audit",
        "progress"
      ]
    },
    "durability": {
      "type": "string",
      "enum": [
        "persistent",
        "coalescable"
      ],
      "default": "persistent"
    },
    "occurred_at": {
      "type": "string",
      "minLength": 1
    },
    "operation_id": {
      "type": [
        "string",
        "null"
      ]
    },
    "correlation_id": {
      "type": [
        "string",
        "null"
      ]
    },
    "payload": {
      "type": "object"
    }
  }
} as const;
export function validateEventEnvelope(value: unknown): value is EventEnvelope {
  return validateJsonSchema(EventEnvelopeSchema, value);
}

