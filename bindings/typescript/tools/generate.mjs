import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import YAML from 'yaml';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..', '..');
const outDir = process.env.LO_GEN_OUT ? path.resolve(process.env.LO_GEN_OUT) : path.resolve(here, '..', 'src', 'generated');
fs.mkdirSync(outDir, { recursive: true });

const openapi = YAML.parse(fs.readFileSync(path.join(root, 'contracts/openapi/lo-control-plane-v1.yaml'), 'utf8'));
const events = JSON.parse(fs.readFileSync(path.join(root, 'contracts/events/event-envelope.schema.json'), 'utf8'));
const frames = JSON.parse(fs.readFileSync(path.join(root, 'contracts/frames/transfer-frame.schema.json'), 'utf8'));

function ident(s) { return s.replace(/[^A-Za-z0-9_$]/g, '_'); }
function tsType(s) {
  if (!s) return 'unknown';
  if (s.$ref) return ident(s.$ref.split('/').pop());
  if (s.oneOf || s.anyOf) return (s.oneOf || s.anyOf).map(tsType).join(' | ');
  if (s.enum) return s.enum.map((v) => JSON.stringify(v)).join(' | ');
  if (s.type === 'integer' || s.type === 'number') return 'number';
  if (s.type === 'boolean') return 'boolean';
  if (s.type === 'string') return 'string';
  if (s.type === 'array') return `Array<${tsType(s.items)}>`;
  if (s.type === 'object') {
    if (s.properties) {
      const req = new Set(s.required || []);
      const fields = Object.entries(s.properties).map(([k, v]) => `${JSON.stringify(k)}${req.has(k) ? '' : '?'}: ${tsType(v)};`).join(' ');
      return `{ ${fields} }`;
    }
    return 'Record<string, unknown>';
  }
  return 'unknown';
}
function schemaInterface(name, s) {
  const req = new Set(s.required || []);
  const props = Object.entries(s.properties || {}).map(([k, v]) => {
    const comment = v.description ? `  /** ${String(v.description).replace(/\*\//g, '* /')} */\n` : '';
    return `${comment}  ${JSON.stringify(k)}${req.has(k) ? '' : '?'}: ${tsType(v)};`;
  }).join('\n');
  return `export interface ${ident(name)} {\n${props}\n}\n`;
}

const schemaNames = Object.keys(openapi.components?.schemas || {});
const schemasTs = schemaNames.map((n) => schemaInterface(n, openapi.components.schemas[n])).join('\n');

const ops = [];
for (const [p, item] of Object.entries(openapi.paths || {})) {
  for (const method of ['get', 'post', 'put', 'patch', 'delete']) {
    const op = item[method];
    if (!op) continue;
    const params = [...(item.parameters || []), ...(op.parameters || [])].map((x) => x.$ref ? openapi.components.parameters[x.$ref.split('/').pop()] : x);
    const pathParams = params.filter((x) => x.in === 'path').map((x) => x.name);
    const queryParams = params.filter((x) => x.in === 'query').map((x) => ({ name: x.name, type: tsType(x.schema) }));
    const bodySchema = op.requestBody?.content?.['application/json']?.schema;
    const body = bodySchema ? tsType(bodySchema) : null;
    let resp = 'unknown';
    for (const status of ['200', '201', '202', '204']) {
      const r = op.responses?.[status];
      if (r) {
        const content = r.content?.['application/json']?.schema || r.content?.['text/event-stream']?.schema;
        if (status === '204') resp = 'void';
        else if (content) resp = tsType(content);
        break;
      }
    }
    ops.push({
      operationId: op.operationId,
      method: method.toUpperCase(),
      path: p,
      pathParams,
      queryParams,
      body,
      response: resp,
      summary: op.summary || '',
    });
  }
}
ops.sort((a, b) => a.operationId.localeCompare(b.operationId));
const opTable = ops.map((o) => `  ${JSON.stringify(o.operationId)}: { method: ${JSON.stringify(o.method)}, path: ${JSON.stringify(o.path)}, pathParams: ${JSON.stringify(o.pathParams)}, queryParams: [${o.queryParams.map((q) => `{ name: ${JSON.stringify(q.name)}, type: ${JSON.stringify(q.type)} }`).join(', ')}], body: ${o.body ? JSON.stringify(o.body) : 'null'}, response: ${JSON.stringify(o.response)} },`).join('\n');
const opIds = ops.map((o) => JSON.stringify(o.operationId)).join(' | ');

const openapiTs = `// Generated from contracts/openapi/lo-control-plane-v1.yaml. Do not edit.\nexport const contractVersion = ${JSON.stringify(openapi.info?.version || '')};\nexport const openapiVersion = ${JSON.stringify(openapi.openapi)};\nexport const schemaNames = ${JSON.stringify(schemaNames)} as const;\n\n${schemasTs}\nexport type OperationId = ${opIds};\nexport interface OperationSpec { method: string; path: string; pathParams: readonly string[]; queryParams: readonly { name: string; type: string }[]; body: string | null; response: string }\nexport const operations: Record<OperationId, OperationSpec> = {\n${opTable}\n};\n`;

function jsonSchemaTs(name, s) {
  const req = new Set(s.required || []);
  const props = Object.entries(s.properties || {}).map(([k, v]) => {
    let t = tsType(v);
    if (v.const !== undefined) t = JSON.stringify(v.const);
    return `  ${JSON.stringify(k)}${req.has(k) ? '' : '?'}: ${t};`;
  }).join('\n');
  return `export interface ${ident(name)} {\n${props}\n}\nexport const ${ident(name)}Schema = ${JSON.stringify(s, null, 2)} as const;\nexport function validate${ident(name)}(value: unknown): value is ${ident(name)} {\n  return validateJsonSchema(${ident(name)}Schema, value);\n}\n`;
}
function validatorHelper() {
  return `function typeOk(schema: any, v: unknown): boolean {\n  if (schema.const !== undefined) return v === schema.const;\n  if (schema.enum) return schema.enum.includes(v as never);\n  if (schema.type === 'object') return typeof v === 'object' && v !== null && !Array.isArray(v);\n  if (schema.type === 'array') return Array.isArray(v);\n  if (schema.type === 'string') return typeof v === 'string';\n  if (schema.type === 'integer') return typeof v === 'number' && Number.isInteger(v);\n  if (schema.type === 'number') return typeof v === 'number' && Number.isFinite(v);\n  if (schema.type === 'boolean') return typeof v === 'boolean';\n  return true;\n}\nfunction validateJsonSchema(schema: any, v: unknown): boolean {\n  if (!typeOk(schema, v)) return false;\n  if (schema.type === 'object') {\n    const obj = v as Record<string, unknown>;\n    for (const req of schema.required || []) if (!(req in obj)) return false;\n    for (const [k, sub] of Object.entries(schema.properties || {})) if (k in obj && !validateJsonSchema(sub, obj[k])) return false;\n  }\n  if (schema.type === 'array' && schema.items) return (v as unknown[]).every((x) => validateJsonSchema(schema.items, x));\n  if (schema.type === 'string') {\n    const s = v as string;\n    if (schema.minLength !== undefined && s.length < schema.minLength) return false;\n    if (schema.maxLength !== undefined && s.length > schema.maxLength) return false;\n    if (schema.pattern && !new RegExp(schema.pattern).test(s)) return false;\n    if (schema.format === 'date-time' && Number.isNaN(Date.parse(s))) return false;\n  }\n  if (schema.type === 'integer' || schema.type === 'number') {\n    const n = v as number;\n    if (schema.minimum !== undefined && n < schema.minimum) return false;\n    if (schema.maximum !== undefined && n > schema.maximum) return false;\n  }\n  return true;\n}\n`;
}
const eventsTs = `// Generated from contracts/events/event-envelope.schema.json. Do not edit.\n${validatorHelper()}${jsonSchemaTs('EventEnvelope', events)}\n`;
const framesTs = `// Generated from contracts/frames/transfer-frame.schema.json. Do not edit.\n${validatorHelper()}${jsonSchemaTs('TransferFrame', frames)}\n`;
fs.writeFileSync(path.join(outDir, 'openapi.ts'), openapiTs);
fs.writeFileSync(path.join(outDir, 'events.ts'), eventsTs);
fs.writeFileSync(path.join(outDir, 'frames.ts'), framesTs);
fs.writeFileSync(path.join(outDir, 'index.ts'), `export * from './openapi.js';\nexport * from './events.js';\nexport { TransferFrameSchema, validateTransferFrame } from './frames.js';\nexport type { TransferFrame as TransferFrameContract } from './frames.js';\n`);
console.log(JSON.stringify({ schemas: schemaNames.length, operations: ops.length, events: Object.keys(events.properties || {}).length, frames: Object.keys(frames.properties || {}).length }));
