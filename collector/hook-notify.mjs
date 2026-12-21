#!/usr/bin/env node
/**
 * Ultra-lightweight hook notifier for Claude Code, Codex and Antigravity.
 * Reads stdin JSON, posts to the WSL2 Win Dynamic Island collector on 127.0.0.1:47822,
 * and ALWAYS exits with code 0 so it never blocks or slows down agent execution.
 */
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const MAX_STDIN_BYTES = 2_000_000;
const FALLBACK_STRING_FIELDS = [
  'hook_event_name',
  'session_id',
  'conversation_id',
  'conversationId',
  'cwd',
  'transcript_path',
  'tool_name',
  'toolName',
  'notification_type',
  'notificationType',
  'terminationReason',
  'reason',
];

const port = Number(process.env.ISLAND_HOOK_PORT || 47822);
const args = process.argv.slice(2);

let provider = 'claude';
let account = '';
let event = 'unknown';
for (const arg of args) {
  if (arg.startsWith('--provider=')) provider = arg.slice('--provider='.length);
  if (arg.startsWith('--account=')) account = arg.slice('--account='.length);
  if (arg.startsWith('--event=')) event = arg.slice('--event='.length);
}
// Hooks installed before accounts existed carry no --account: they belong to the default one.
if (!account) account = provider;

/**
 * Keep only the fields `hookServer.mjs` consumes so huge `tool_input` / `tool_response`
 * blobs never exceed the server's 256 KB body limit or get dropped.
 */
export function compactPayload(payload) {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) return {};
  const out = {};
  for (const key of [
    'hook_event_name',
    'session_id',
    'conversation_id',
    'conversationId',
    'cwd',
    'transcript_path',
    'tool_name',
    'toolName',
    'model',
    'modelName',
    'notification_type',
    'notificationType',
    'terminationReason',
  ]) {
    if (typeof payload[key] === 'string' && payload[key]) out[key] = payload[key];
  }
  if (payload.toolCall && typeof payload.toolCall === 'object' && typeof payload.toolCall.name === 'string') {
    out.toolCall = { name: payload.toolCall.name };
  }
  if (typeof payload.message === 'string' && payload.message) {
    out.message = payload.message.slice(0, 500);
  }
  if (typeof payload.error === 'string' && payload.error) {
    out.error = payload.error.slice(0, 300);
  }
  if (typeof payload.reason === 'string' && payload.reason) {
    out.reason = payload.reason.slice(0, 120);
  }
  if (payload.invocationNum !== undefined && Number.isFinite(Number(payload.invocationNum))) {
    out.invocationNum = Number(payload.invocationNum);
  }
  if (typeof payload.is_interrupt === 'boolean') {
    out.is_interrupt = payload.is_interrupt;
  }
  return out;
}

/**
 * Parse hook stdin JSON and compact it. When a massive payload is truncated before EOF,
 * salvage key top-level identifiers from the head so `session_id` is not lost to `'default'`.
 */
export function parseHookInput(raw) {
  if (typeof raw !== 'string' || !raw.trim()) return {};
  try {
    return compactPayload(JSON.parse(raw));
  } catch {
    const head = raw.slice(0, 8192);
    const out = {};
    for (const key of FALLBACK_STRING_FIELDS) {
      const m = head.match(new RegExp(`"${key}"\\s*:\\s*"((?:\\\\.|[^"\\\\])*)"`));
      if (!m) continue;
      try {
        out[key] = JSON.parse(`"${m[1]}"`);
      } catch {
        out[key] = m[1];
      }
    }
    const interruptMatch = head.match(/"is_interrupt"\s*:\s*(true|false)/);
    if (interruptMatch) {
      out.is_interrupt = interruptMatch[1] === 'true';
    }
    return compactPayload(out);
  }
}

async function readStdin(timeoutMs = 250) {
  if (process.stdin.isTTY) return '';
  return new Promise((resolve) => {
    let data = '';
    let capped = false;
    const timer = setTimeout(() => resolve(data), timeoutMs);
    process.stdin.setEncoding('utf8');
    process.stdin.on('data', (chunk) => {
      if (capped) return;
      if (data.length + chunk.length > MAX_STDIN_BYTES) {
        data += chunk.slice(0, Math.max(0, MAX_STDIN_BYTES - data.length));
        capped = true;
        return;
      }
      data += chunk;
    });
    process.stdin.on('end', () => {
      clearTimeout(timer);
      resolve(data);
    });
    process.stdin.on('error', () => {
      clearTimeout(timer);
      resolve(data);
    });
  });
}

async function main() {
  try {
    const raw = await readStdin();
    const payload = parseHookInput(raw);

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 300);
    await fetch(`http://127.0.0.1:${port}/event`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ provider, account, event, payload }),
      signal: controller.signal,
    }).catch(() => {});
    clearTimeout(timer);
  } catch {
    // Always silent
  }
  // Antigravity parses every hook's stdout as JSON. `{}` is the documented no-op for every event.
  // For PreToolUse it does NOT approve the tool: agy's changelog says JSON without `decision`
  // defaults to "allow" *with normal permission checks*, so prompts still show. Never write a
  // `decision` here: an explicit "allow" would skip them.
  // Codex and Claude read nothing from a silent hook: their normal approval flow goes on.
  if (provider === 'antigravity') process.stdout.write('{}\n');
  process.exit(0);
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename)) {
  main();
}
