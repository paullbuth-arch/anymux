let token = '';

export async function initToken(): Promise<void> {
  try {
    const r = await fetch('/ui/api/bootstrap');
    if (r.ok) {
      const j = await r.json();
      token = j.token || '';
    }
  } catch {
    token = '';
  }
}

export function headers(extra: Record<string, string> = {}): Record<string, string> {
  return { ...extra, 'x-anymux-token': token };
}

export async function api<T = any>(path: string, opts: RequestInit = {}): Promise<T> {
  const method = (opts.method || 'GET').toUpperCase();
  const init: RequestInit = { ...opts, headers: headers({ ...(opts.headers as any) }) };
  if (method !== 'GET' && init.body && typeof init.body === 'string') {
    (init.headers as any)['content-type'] = 'application/json';
  }
  const r = await fetch(path, init);
  const text = await r.text();
  let data: any;
  try { data = JSON.parse(text); } catch { data = { raw: text }; }
  if (!r.ok) throw new Error(data?.error || `HTTP ${r.status}`);
  return data;
}

export const get = <T = any>(path: string) => api<T>(path);
export const post = <T = any>(path: string, body: unknown) =>
  api<T>(path, { method: 'POST', body: JSON.stringify(body) });
export const del = <T = any>(path: string) => api<T>(path, { method: 'DELETE' });

export type Protocol = 'anthropic_messages' | 'openai_chat_completions' | 'openai_responses';

export const PROTOCOLS: { id: Protocol; short: string; name: string }[] = [
  { id: 'anthropic_messages', short: 'Anthropic', name: 'Anthropic Messages' },
  { id: 'openai_chat_completions', short: 'Chat', name: 'OpenAI Chat Completions' },
  { id: 'openai_responses', short: 'Responses', name: 'OpenAI Responses' },
];

export function copyText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) return navigator.clipboard.writeText(text).catch(() => fallbackCopy(text));
  return Promise.resolve(fallbackCopy(text));
}
function fallbackCopy(text: string) {
  const ta = document.createElement('textarea');
  ta.value = text;
  document.body.appendChild(ta);
  ta.select();
  try { document.execCommand('copy'); } catch {}
  document.body.removeChild(ta);
}

export function fmtMs(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return '—';
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(2)}s`;
}

export function fmtInt(n: number | null | undefined): string {
  if (n === null || n === undefined) return '—';
  return n.toLocaleString('en-US');
}

export function fmtContext(ctx: number | null | undefined): string {
  if (!ctx) return '—';
  if (ctx >= 1_000_000) return `${(ctx / 1_000_000).toFixed(ctx % 1_000_000 === 0 ? 0 : 1)}M`;
  return `${Math.round(ctx / 1000)}k`;
}

export function fmtTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  const now = Date.now();
  const diff = now - d.getTime();
  if (diff >= 0 && diff < 60_000) return `${Math.max(0, Math.floor(diff / 1000))}s 前`;
  if (diff >= 0 && diff < 3_600_000) return `${Math.floor(diff / 60_000)}m 前`;
  return d.toLocaleTimeString('zh-CN', { hour12: false });
}
