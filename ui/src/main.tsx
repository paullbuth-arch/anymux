import { Fragment, useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import { Boxes, Copy, Gauge, Plug, Plus, RefreshCw, Server, X } from 'lucide-react';
import './styles.css';
import { copyText, del, fmtContext, fmtInt, fmtMs, get, initToken, post, PROTOCOLS } from './api';

/* ------------------------------------------------------------------ shared */

type Page = 'overview' | 'providers' | 'models' | 'connect';

interface Toast { id: number; text: string; err?: boolean }
type PushToast = (text: string, err?: boolean) => void;

function useToasts() {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const push = useCallback((text: string, err = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, err }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 3200);
  }, []);
  return { toasts, push };
}

function useEscape(onClose: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose(); };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);
}

function ProtoBadges({ protocols, tried }: { protocols: Record<string, string>; tried?: any[] }) {
  const merged = { ...protocols };
  for (const p of PROTOCOLS) {
    const t = (tried || []).find((x: any) => x.protocol === p.id);
    if (t?.ok) merged[p.id] = 'native';
  }
  return (
    <span className="proto-badges">
      {PROTOCOLS.map((p) => {
        const st = merged[p.id] || 'translate';
        const cls = st === 'native' ? 'native' : st === 'unsupported' ? 'unsupported' : 'translate';
        const title = st === 'native' ? '原生支持（透传）' : st === 'unsupported' ? '不支持' : '可转换（自动翻译）';
        return <span key={p.id} className={`proto-badge ${cls}`} title={title}>{p.short}</span>;
      })}
    </span>
  );
}

function CopyBtn({ text, label = '复制', onToast }: { text: string; label?: string; onToast: PushToast }) {
  const [done, setDone] = useState(false);
  return (
    <button
      className="btn small ghost"
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        copyText(text);
        onToast('已复制到剪贴板');
        setDone(true);
        setTimeout(() => setDone(false), 1400);
      }}
    >
      <Copy size={13} />
      {done ? '已复制' : label}
    </button>
  );
}

function EndpointRow({ label, value, copyValue, onToast }: { label: string; value: string; copyValue: string; onToast: PushToast }) {
  return (
    <div className="endpoint-row">
      <span className="label">{label}</span>
      <code>{value}</code>
      <CopyBtn text={copyValue} onToast={onToast} />
    </div>
  );
}

/* ------------------------------------------------------------------ overview */

function OverviewPage({ status, onNav, push }: { status: any; onNav: (p: Page) => void; push: PushToast }) {
  const base = location.origin;
  const providers = status?.providers ?? 0;
  const models = status?.models_routed ?? 0;
  const token: string = status?.ui_token || '';
  return (
    <div className="page">
      <div className="card hero">
        <div className="status-dot" />
        <div className="grow">
          <h2>{status ? '网关运行中' : '连接中…'}</h2>
          <p>万能协议转接头 · 任何工具 × 任何模型{status ? ` · 端口 ${status.port}` : ''}</p>
        </div>
      </div>

      <div className="card">
        <div className="card-head"><h2>端点</h2><span className="sub">把工具的 Base URL 指到下面任一项</span></div>
        <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <EndpointRow label="Anthropic" value={base} copyValue={base} onToast={push} />
          <EndpointRow label="OpenAI" value={`${base}/v1`} copyValue={`${base}/v1`} onToast={push} />
          <EndpointRow label="API Key" value={token ? `${token.slice(0, 8)}…` : '…'} copyValue={token} onToast={push} />
        </div>
      </div>

      {providers === 0 ? (
        <div className="card">
          <div className="card-head"><h2>三步开始使用</h2></div>
          <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <div className="step">
              <span className="step-num">1</span>
              <div className="grow"><div className="step-title">添加上游</div><div className="hint-text">填入任意 Anthropic / OpenAI 兼容网关的 Base URL 与 API Key</div></div>
              <button className="btn primary small" onClick={() => onNav('providers')}>添加上游</button>
            </div>
            <div className="step">
              <span className="step-num">2</span>
              <div className="grow"><div className="step-title">自动探测</div><div className="hint-text">保存后自动识别每个模型原生支持的协议与能力</div></div>
            </div>
            <div className="step">
              <span className="step-num">3</span>
              <div className="grow"><div className="step-title">接入工具</div><div className="hint-text">Claude Code 一键写入，其他工具复制配置即可</div></div>
              <button className="btn small" onClick={() => onNav('connect')}>去接入</button>
            </div>
          </div>
        </div>
      ) : (
        <div className="card">
          <div className="card-head"><h2>概览</h2><span className="sub">{providers} 个上游 · {models} 个模型已接入</span></div>
          <div className="card-body row wrap gap-12">
            <button className="btn" onClick={() => onNav('providers')}>管理上游</button>
            <button className="btn" onClick={() => onNav('models')}>查看模型</button>
            <button className="btn primary" onClick={() => onNav('connect')}>接入工具</button>
          </div>
        </div>
      )}
    </div>
  );
}

/* ------------------------------------------------------------------ providers */

const PROVIDER_TEMPLATES = [
  { id: 'openai', name: 'OpenAI 兼容', base_url: '', prefix: '', protocol_order: ['openai_chat_completions', 'openai_responses', 'anthropic_messages'] },
  { id: 'anthropic', name: 'Anthropic 兼容', base_url: '', prefix: '', protocol_order: ['anthropic_messages', 'openai_chat_completions', 'openai_responses'] },
  { id: 'deepseek', name: 'DeepSeek', base_url: 'https://api.deepseek.com/anthropic', prefix: 'ds', protocol_order: ['anthropic_messages', 'openai_chat_completions'] },
  { id: 'custom', name: '自定义', base_url: '', prefix: '', protocol_order: [] },
];

function ProviderModal({ editing, knownModels, onClose, onSaved, push }: { editing: any | null; knownModels: string[]; onClose: () => void; onSaved: () => void; push: PushToast }) {
  const isNew = !editing;
  const [form, setForm] = useState<any>({
    id: editing?.id || '',
    name: editing?.name || '',
    base_url: editing?.base_url || '',
    prefix: editing?.prefix || '',
    api_key: '',
    protocol_order: editing?.protocol_order?.join(',') || '',
    note: editing?.note || '',
    auth: editing?.auth || 'auto',
  });
  const [allNames, setAllNames] = useState<string[]>(() => Array.from(new Set<string>([...(editing?.models || []), ...knownModels])).sort());
  const [selected, setSelected] = useState<Set<string>>(new Set(editing?.models || []));
  const [whitelist, setWhitelist] = useState<boolean>(!!editing?.models_whitelist);
  const [discovering, setDiscovering] = useState(false);
  const [modelQuery, setModelQuery] = useState('');
  const [manualInput, setManualInput] = useState('');
  const [busy, setBusy] = useState(false);
  const [probeAfter, setProbeAfter] = useState(true);
  useEscape(onClose);
  const keySet = !!editing?.has_key;

  const discover = async () => {
    if (!form.base_url.trim()) { push('请先填写 Base URL', true); return; }
    setDiscovering(true);
    try {
      const r = await post('/ui/api/provider/discover', {
        id: editing?.id || undefined,
        base_url: form.base_url,
        api_key: form.api_key || undefined,
        auth: form.auth || undefined,
      });
      const live: string[] = (r.models || []).map((x: any) => x.id);
      if (live.length) {
        setAllNames((prev) => Array.from(new Set([...prev, ...live])).sort());
        setSelected((prev) => (prev.size === 0 ? new Set(live) : prev));
        push(`获取到 ${live.length} 个模型`);
      } else {
        push('上游未返回模型列表，可手动添加', true);
      }
    } catch (e: any) {
      push(String(e.message || e), true);
    } finally { setDiscovering(false); }
  };

  const toggle = (name: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name); else next.add(name);
      return next;
    });
  };

  const addManual = () => {
    const names = manualInput.split(/[\n,]/).map((x) => x.trim()).filter(Boolean);
    if (!names.length) return;
    setAllNames((prev) => Array.from(new Set([...prev, ...names])).sort());
    setSelected((prev) => new Set([...prev, ...names]));
    setWhitelist(true);
    setManualInput('');
  };

  const submit = async () => {
    const list = Array.from(selected).sort();
    if (effectiveWhitelist && list.length === 0) { push('请至少勾选一个模型', true); return; }
    setBusy(true);
    try {
      const body: any = {
        id: form.id || undefined,
        name: form.name || form.id || 'provider',
        base_url: form.base_url,
        prefix: form.prefix || undefined,
        api_key: form.api_key || undefined,
        auth: form.auth,
        models: list,
        models_whitelist: whitelist || (editing?.models_whitelist ?? false),
        protocol_order: form.protocol_order ? form.protocol_order.split(',').map((s: string) => s.trim()).filter(Boolean) : [],
        note: form.note,
      };
      const r = await post('/ui/api/providers', body);
      push(`已保存上游 ${r.id}`);
      if (probeAfter) { await post('/ui/api/probe', { providers: [r.id], force: false }); push('已开始探测'); }
      onSaved();
      onClose();
    } catch (e: any) { push(String(e.message || e), true); }
    finally { setBusy(false); }
  };

  const q = modelQuery.trim().toLowerCase();
  const visible = q ? allNames.filter((n) => n.toLowerCase().includes(q)) : allNames;
  const effectiveWhitelist = whitelist || (editing?.models_whitelist ?? false);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" style={{ width: 'min(680px, 100%)' }} onClick={(e) => e.stopPropagation()}>
        <div className="modal-head"><h2>{isNew ? '添加上游' : '编辑上游'}</h2><button className="btn small ghost" onClick={onClose} title="关闭 (Esc)"><X size={15} />关闭</button></div>
        <div className="modal-body">
          {isNew && (
            <div className="row wrap gap-6">
              {PROVIDER_TEMPLATES.map((t) => (
                <button key={t.id} className="btn small" onClick={() => setForm({ ...form, base_url: t.base_url, prefix: form.prefix || t.prefix, protocol_order: t.protocol_order.join(','), name: form.name || (t.id !== 'custom' ? t.name : form.name) })}>{t.name}</button>
              ))}
            </div>
          )}
          <label className="field">名称<input className="input" placeholder="例如 DeepSeek" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} /></label>
          <label className="field">Base URL<input className="input mono" placeholder="https://api.example.com" value={form.base_url} onChange={(e) => setForm({ ...form, base_url: e.target.value })} /></label>
          <label className="field">API Key{keySet && <span className="hint-text">已保存，留空表示保持不变</span>}
            <input className="input" type="password" placeholder={keySet ? '（保持不变）' : 'sk-… 或 env:VAR'} value={form.api_key} onChange={(e) => setForm({ ...form, api_key: e.target.value })} />
          </label>

          <details className="advanced">
            <summary>高级选项</summary>
            <div className="form-grid" style={{ marginTop: 10 }}>
              <label className="field">ID<input className="input" placeholder="自动生成" value={form.id} disabled={!isNew} onChange={(e) => setForm({ ...form, id: e.target.value })} /></label>
              <label className="field">模型前缀<input className="input" placeholder="默认取 ID 前 8 位" value={form.prefix} onChange={(e) => setForm({ ...form, prefix: e.target.value })} /></label>
              <label className="field span-2">协议探测顺序（逗号分隔，可留空）<input className="input mono" placeholder="anthropic_messages,openai_chat_completions" value={form.protocol_order} onChange={(e) => setForm({ ...form, protocol_order: e.target.value })} /></label>
              <label className="field span-2">备注<input className="input" value={form.note} onChange={(e) => setForm({ ...form, note: e.target.value })} /></label>
            </div>
          </details>

          <div className="model-pick">
            <div className="row wrap gap-6">
              <strong style={{ fontSize: 13 }}>模型</strong>
              <span className="hint-text">{allNames.length ? `已选 ${selected.size} / ${allNames.length}` : '尚未获取'}</span>
              <span className="spacer" />
              <button className="btn small" disabled={discovering || !form.base_url} onClick={discover}>{discovering ? '获取中…' : '从上游获取模型'}</button>
            </div>
            <label className="row gap-6" style={{ fontSize: 12.5, color: 'var(--muted-foreground)' }}>
              <input type="checkbox" checked={effectiveWhitelist} onChange={(e) => setWhitelist(e.target.checked)} />
              只启用勾选的模型
            </label>
            {allNames.length > 0 && (
              <>
                <div className="row gap-6">
                  <input className="input" style={{ flex: 1 }} placeholder="搜索模型…" value={modelQuery} onChange={(e) => setModelQuery(e.target.value)} />
                  <button className="btn small" onClick={() => setSelected(new Set([...selected, ...visible]))}>全选</button>
                  <button className="btn small" onClick={() => { const next = new Set(selected); visible.forEach((n) => next.delete(n)); setSelected(next); }}>取消</button>
                </div>
                <div className="model-pick-list">
                  {visible.length === 0 && <div className="hint-text" style={{ padding: 10 }}>没有匹配的模型</div>}
                  {visible.map((name) => (
                    <label key={name} className="model-pick-row">
                      <input type="checkbox" checked={selected.has(name)} onChange={() => toggle(name)} />
                      <span className="mono grow">{name}</span>
                    </label>
                  ))}
                </div>
              </>
            )}
            <div className="row wrap gap-6">
              <input className="input mono" style={{ flex: 1, minWidth: 200 }} placeholder="手动添加模型名（逗号分隔）" value={manualInput}
                onChange={(e) => setManualInput(e.target.value)}
                onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); addManual(); } }} />
              <button className="btn small" onClick={addManual} disabled={!manualInput.trim()}>添加</button>
            </div>
          </div>

          <label className="row gap-6" style={{ fontSize: 13, color: 'var(--muted-foreground)' }}>
            <input type="checkbox" checked={probeAfter} onChange={(e) => setProbeAfter(e.target.checked)} /> 保存后立即探测
          </label>
        </div>
        <div className="modal-foot"><button className="btn ghost" onClick={onClose}>取消</button><button className="btn primary" disabled={busy || !form.base_url} onClick={submit}>{busy ? '保存中…' : '保存'}</button></div>
      </div>
    </div>
  );
}

function ProvidersPage({ push }: { push: PushToast }) {
  const [providers, setProviders] = useState<any[]>([]);
  const [models, setModels] = useState<any[]>([]);
  const [editing, setEditing] = useState<any | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [job, setJob] = useState<any>(null);

  const refresh = useCallback(async () => {
    const d = await get('/ui/api/providers');
    setProviders(d.providers || []);
    setModels(d.models || []);
    setJob(d.job);
  }, []);
  useEffect(() => { refresh(); const t = setInterval(refresh, 3000); return () => clearInterval(t); }, [refresh]);

  const remove = async (p: any) => {
    if (!confirm(`删除上游 ${p.id}？对应的探测结果和模型路由也会移除。`)) return;
    await del(`/ui/api/providers/${encodeURIComponent(p.id)}`);
    push(`已删除 ${p.id}`);
    refresh();
  };

  return (
    <div className="page">
      <div className="row wrap gap-12">
        <span className="sub">{providers.length} 个上游 · {models.length} 个模型</span>
        <span className="spacer" />
        {job?.running && <span className="pill info"><span className="spin" />{job.label} {job.done}/{job.total || '?'}</span>}
        <button className="btn primary" onClick={() => { setEditing(null); setModalOpen(true); }}><Plus size={15} />添加上游</button>
      </div>

      {providers.length === 0 ? (
        <div className="card"><div className="empty"><div className="big">还没有上游</div>添加任意 Anthropic / OpenAI 兼容网关，anymux 会自动探测模型支持哪些协议。</div></div>
      ) : (
        <div className="provider-grid">
          {providers.map((p) => {
            const count = models.filter((m) => m.provider_id === p.id).length;
            return (
              <div key={p.id} className="provider-card">
                <div className="title">
                  <span className="grow">{p.name || p.id}</span>
                  <span className={`pill ${p.enabled ? 'ok' : ''}`}><i className="dot" />{p.enabled ? '启用' : '停用'}</span>
                </div>
                <div className="url">{p.base_url}</div>
                <div className="row wrap gap-6">
                  <span className="chip mono">前缀 {p.prefix}</span>
                  <span className="chip">{p.models_whitelist ? `仅启用 ${count} 个模型` : `${count} 个模型`}</span>
                  <span className={`chip ${p.has_key ? 'green' : 'red'}`}>{p.has_key ? 'Key 已配置' : '缺少 Key'}</span>
                </div>
                {p.note && <div className="hint-text">{p.note}</div>}
                <div className="row gap-6" style={{ marginTop: 'auto' }}>
                  <button className="btn small" onClick={() => { setEditing(p); setModalOpen(true); }}>编辑</button>
                  <button className="btn small" disabled={job?.running} onClick={async () => { await post('/ui/api/probe', { providers: [p.id], force: true }); push(`正在重探 ${p.id}`); }}>重探</button>
                  <span className="spacer" />
                  <button className="btn small danger" onClick={() => remove(p)}>删除</button>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {modalOpen && <ProviderModal editing={editing} knownModels={editing?.discovered || []} onClose={() => setModalOpen(false)} onSaved={refresh} push={push} />}
    </div>
  );
}

/* ------------------------------------------------------------------ models */

const ALL_LEVELS = ['off', 'low', 'medium', 'high', 'xhigh', 'max'];

function sourceTag(source?: string) {
  if (!source) return null;
  const label: Record<string, string> = { catalog: '目录', probe: '实测', manual: '手动', learned: '学习', upstream: '上游' };
  return <span className={`source-tag ${source}`}>{label[source] || source}</span>;
}

function fmtCapValue(v: any): string {
  if (v === null || v === undefined) return '未知';
  if (typeof v === 'boolean') return v ? '支持' : '不支持';
  if (Array.isArray(v)) return v.join(' / ');
  return String(v);
}

function ModelDrawer({ modelId, onClose, onChanged, push }: { modelId: string; onClose: () => void; onChanged: () => void; push: PushToast }) {
  const [data, setData] = useState<any>(null);
  const [form, setForm] = useState<any>({});
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    const d = await get(`/ui/api/model/profile?model_id=${encodeURIComponent(modelId)}`);
    setData(d);
    setForm({
      levels: d.manual?.levels ?? null,
      default_level: d.manual?.default_level ?? '',
      context_window: d.manual?.context_window ?? '',
      max_output: d.manual?.max_output ?? '',
      vision: d.manual?.vision === undefined ? '' : String(d.manual.vision),
      json_schema: d.manual?.json_schema === undefined ? '' : String(d.manual.json_schema),
      json_object: d.manual?.json_object === undefined ? '' : String(d.manual.json_object),
    });
  }, [modelId]);

  useEffect(() => { load().catch((e) => push(String(e), true)); }, [load, push]);
  useEscape(onClose);

  const save = async () => {
    const manual: any = {};
    if (form.levels) manual.levels = form.levels;
    if (form.default_level) manual.default_level = form.default_level;
    if (form.context_window !== '' && form.context_window !== null) manual.context_window = Number(form.context_window);
    if (form.max_output !== '' && form.max_output !== null) manual.max_output = Number(form.max_output);
    if (form.vision !== '') manual.vision = form.vision === 'true';
    if (form.json_schema !== '') manual.json_schema = form.json_schema === 'true';
    if (form.json_object !== '') manual.json_object = form.json_object === 'true';
    setBusy(true);
    try {
      await post('/ui/api/model/override', { model_id: modelId, manual });
      push('已保存手动覆盖');
      await load();
      onChanged();
    } catch (e: any) { push(String(e.message || e), true); }
    finally { setBusy(false); }
  };

  const reset = async () => {
    await post('/ui/api/model/override', { model_id: modelId, reset: true });
    push('已恢复自动能力档案');
    await load();
    onChanged();
  };

  if (!data) return <div className="drawer-backdrop" onClick={onClose}><div className="drawer" onClick={(e) => e.stopPropagation()}><div className="drawer-body">加载中…</div></div></div>;
  const eff = data.effective || {};
  const effLevels: string[] = eff.levels?.value || [];
  const toggleLevel = (l: string) => {
    const cur: string[] = form.levels ?? [...effLevels];
    const next = cur.includes(l) ? cur.filter((x) => x !== l) : [...cur, l].sort((a, b) => ALL_LEVELS.indexOf(a) - ALL_LEVELS.indexOf(b));
    setForm({ ...form, levels: next.length ? next : null });
  };

  const rows: { key: string; label: string; value: string }[] = [
    { key: 'levels', label: '思考等级', value: fmtCapValue(eff.levels?.value) },
    { key: 'default_level', label: '默认思考等级', value: fmtCapValue(eff.default_level?.value) },
    { key: 'context_window', label: '上下文窗口', value: eff.context_window?.value ? `${fmtInt(eff.context_window.value)} (${fmtContext(eff.context_window.value)})` : '未知' },
    { key: 'max_output', label: '最大输出', value: eff.max_output?.value ? fmtInt(eff.max_output.value) : '未知' },
    { key: 'vision', label: '图片输入', value: fmtCapValue(eff.vision?.value) },
    { key: 'json_schema', label: 'JSON Schema', value: fmtCapValue(eff.json_schema?.value) },
    { key: 'json_object', label: 'JSON Object', value: fmtCapValue(eff.json_object?.value) },
    { key: 'tools', label: '工具调用', value: fmtCapValue(eff.tools?.value) },
  ];
  const tried: any[] = data.tried || [];
  const protoName = (id: string) => PROTOCOLS.find((p) => p.id === id)?.name || id;

  return (
    <div className="drawer-backdrop" onClick={onClose}>
      <div className="drawer" onClick={(e) => e.stopPropagation()}>
        <div className="drawer-head">
          <div className="grow">
            <h2>{data.model_id}</h2>
            <div className="hint-text">{data.provider_id} · 上游模型 {data.upstream_model} · 原生 {protoName(data.native_protocol)}</div>
          </div>
          <button className="btn small ghost" onClick={onClose} title="关闭 (Esc)"><X size={15} />关闭</button>
        </div>
        <div className="drawer-body">
          <div className="drawer-section">
            <h3>原生协议探测</h3>
            {tried.length === 0 ? <div className="hint-text">暂无探测记录</div> : (
              <div className="checks">
                {tried.map((t: any) => (
                  <div key={t.protocol} className={`check-row ${t.ok ? 'ok' : 'bad'}`}>
                    <span className="mark">{t.ok ? '✓' : '✕'}</span>
                    <div>
                      <div className="name">{protoName(t.protocol)} <span className="faint" style={{ fontWeight: 400 }}>HTTP {t.status} · {fmtMs(t.latency_ms)}</span></div>
                      {!t.ok && t.error && <div className="detail">{t.error}</div>}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          <div className="drawer-section">
            <h3>能力档案</h3>
            <div className="cap-list">
              {rows.map((r) => (
                <div key={r.key} className="cap-row">
                  <span className="k">{r.label}</span>
                  <span className="v">{r.value}{sourceTag(eff[r.key]?.source)}</span>
                </div>
              ))}
            </div>
          </div>

          <div className="drawer-section">
            <h3>手动覆盖</h3>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <label className="field">支持的思考等级
                <div className="row wrap gap-6" style={{ marginTop: 2 }}>
                  {ALL_LEVELS.map((l) => {
                    const cur = form.levels ?? effLevels;
                    const on = cur.includes(l);
                    return <button key={l} type="button" className={`btn small ${on ? 'primary' : 'ghost'}`} onClick={() => toggleLevel(l)}>{l}</button>;
                  })}
                </div>
                {form.levels && <span className="hint-text">已手动设定：{form.levels.join(', ')}（<a href="#" onClick={(e) => { e.preventDefault(); setForm({ ...form, levels: null }); }}>改回自动</a>）</span>}
              </label>
              <div className="form-grid">
                <label className="field">默认思考等级
                  <select className="input" value={form.default_level} onChange={(e) => setForm({ ...form, default_level: e.target.value })}>
                    <option value="">（自动）</option>
                    {ALL_LEVELS.map((l) => <option key={l} value={l}>{l}</option>)}
                  </select>
                </label>
                <label className="field">上下文窗口
                  <input className="input" type="number" placeholder="自动" value={form.context_window} onChange={(e) => setForm({ ...form, context_window: e.target.value })} />
                </label>
                <label className="field">最大输出 tokens
                  <input className="input" type="number" placeholder="自动" value={form.max_output} onChange={(e) => setForm({ ...form, max_output: e.target.value })} />
                </label>
                <label className="field">图片输入
                  <select className="input" value={form.vision} onChange={(e) => setForm({ ...form, vision: e.target.value })}>
                    <option value="">（自动）</option><option value="true">支持</option><option value="false">不支持</option>
                  </select>
                </label>
                <label className="field">JSON Schema 输出
                  <select className="input" value={form.json_schema} onChange={(e) => setForm({ ...form, json_schema: e.target.value })}>
                    <option value="">（自动）</option><option value="true">支持</option><option value="false">不支持</option>
                  </select>
                </label>
                <label className="field">JSON Object 模式
                  <select className="input" value={form.json_object} onChange={(e) => setForm({ ...form, json_object: e.target.value })}>
                    <option value="">（自动）</option><option value="true">支持</option><option value="false">不支持</option>
                  </select>
                </label>
              </div>
              <div className="row gap-6">
                <button className="btn primary small" disabled={busy} onClick={save}>{busy ? '保存中…' : '保存'}</button>
                {data.manual && <button className="btn small ghost" onClick={reset}>清除手动覆盖</button>}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function ModelsPage({ push }: { push: PushToast }) {
  const [models, setModels] = useState<any[]>([]);
  const [job, setJob] = useState<any>(null);
  const [q, setQ] = useState('');
  const [drawer, setDrawer] = useState('');
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(async () => {
    const d = await get('/ui/api/models');
    setModels(d.models || []);
    setJob(d.job);
    setLoading(false);
  }, []);
  useEffect(() => { refresh(); const t = setInterval(refresh, 2500); return () => clearInterval(t); }, [refresh]);

  const filtered = useMemo(() => models.filter((m) => {
    if (!q) return true;
    return `${m.model_id} ${m.upstream_model} ${m.provider_name}`.toLowerCase().includes(q.toLowerCase());
  }), [models, q]);

  const grouped: Record<string, any[]> = {};
  for (const m of filtered) (grouped[m.provider_id] ||= []).push(m);

  return (
    <div className="page">
      <div className="row wrap gap-12">
        <div className="grow" style={{ maxWidth: 340 }}><input className="input" placeholder="搜索模型 / 上游…" value={q} onChange={(e) => setQ(e.target.value)} /></div>
        <span className="spacer" />
        {job?.running && <span className="pill info"><span className="spin" />{job.label} {job.done}/{job.total || '?'}</span>}
        <button className="btn primary" disabled={job?.running} onClick={async () => { await post('/ui/api/probe', { force: true }); push('已开始重新探测'); }}><RefreshCw size={14} />重新探测</button>
      </div>

      <div className="card">
        <div className="card-head"><h2>模型</h2><span className="sub">绿 = 原生透传 · 蓝 = 自动转换 · 点击行查看详情</span></div>
        {loading ? <div className="empty">加载中…</div> : filtered.length === 0 ? (
          <div className="empty"><div className="big">没有模型</div>先到「上游」添加上游并探测。</div>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead><tr><th>模型</th><th>协议</th><th>上下文</th><th>思考等级</th><th></th></tr></thead>
              <tbody>
                {Object.entries(grouped).map(([pid, list]) => (
                  <Fragment key={pid}>
                    <tr className="group-row"><td colSpan={5}>{list[0].provider_name} <span className="mono faint" style={{ marginLeft: 6, fontWeight: 400, textTransform: 'none' }}>{pid}</span><span style={{ marginLeft: 8, fontWeight: 400, color: 'var(--muted-foreground)' }}>· {list.length} 个模型</span></td></tr>
                    {list.map((m) => <ModelRow key={m.model_id} m={m} onOpen={() => setDrawer(m.model_id)} />)}
                  </Fragment>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
      {drawer && <ModelDrawer modelId={drawer} onClose={() => setDrawer('')} onChanged={refresh} push={push} />}
    </div>
  );
}

function ModelRow({ m, onOpen }: { m: any; onOpen: () => void }) {
  const p = m.profile || {};
  const levels: string[] = p.levels?.value || [];
  const def = p.default_level?.value;
  return (
    <tr className="clickable" onClick={onOpen}>
      <td><div className="cell-model"><span className="name">{m.upstream_model}</span><span className="up">{m.model_id}</span></div></td>
      <td><ProtoBadges protocols={m.protocols} tried={m.tried} /></td>
      <td>{fmtContext(m.ctx)}</td>
      <td>
        {levels.length > 0 ? (
          <span className="chips">{levels.map((l) => <span key={l} className={`chip mono ${l === def ? 'green' : ''}`}>{l}{l === def ? ' ★' : ''}</span>)}</span>
        ) : <span className="faint">未知</span>}
      </td>
      <td className="faint" style={{ textAlign: 'right' }}>›</td>
    </tr>
  );
}

/* ------------------------------------------------------------------ connect */

const TOOL_SHORT: Record<string, string> = {
  claude: 'Claude Code',
  codex: 'Codex',
  cursor: 'Cursor / OpenAI 兼容',
  anthropic: '通用 Anthropic',
};

function toolHint(tool: string) {
  if (tool === 'claude') return '写入 ~/.claude 配置（保留 hooks/plugins，自动备份）';
  if (tool === 'codex') return '把片段加入 ~/.codex/config.toml';
  if (tool === 'cursor') return '填入 Base URL 与 API Key';
  return '设置 ANTHROPIC_BASE_URL 与 ANTHROPIC_AUTH_TOKEN';
}

function ConnectPage({ push }: { push: PushToast }) {
  const [info, setInfo] = useState<any>(null);
  const [tool, setTool] = useState('claude');
  const [applying, setApplying] = useState(false);

  const refresh = useCallback(async () => {
    const d = await get(`/ui/api/connect?tool=${encodeURIComponent(tool)}`);
    setInfo(d);
  }, [tool]);
  useEffect(() => { refresh(); }, [refresh]);

  const apply = async () => {
    setApplying(true);
    try {
      const r = await post('/ui/api/connect/apply', { tool });
      if (r.ok) push(`已写入 Claude Code 配置${r.backup ? '（已备份原文件）' : ''}`);
      else push(r.note || '无法自动写入，请复制配置', true);
      refresh();
    } catch (e: any) { push(String(e.message || e), true); }
    finally { setApplying(false); }
  };

  const tools = info?.tools || [];
  const snippet = info?.snippet || '';

  return (
    <div className="page">
      <div className="card">
        <div className="card-head"><h2>端点</h2><span className="sub">支持 Anthropic / OpenAI 兼容接口的工具都可直接使用</span></div>
        <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <EndpointRow label="Anthropic" value={info?.base_url_anthropic || '…'} copyValue={info?.base_url_anthropic || ''} onToast={push} />
          <EndpointRow label="OpenAI" value={info?.base_url_openai || '…'} copyValue={info?.base_url_openai || ''} onToast={push} />
        </div>
      </div>

      <div className="card">
        <div className="card-head">
          <h2>接入工具</h2>
          <div className="row wrap gap-6">
            {tools.map((t: any) => (
              <button key={t.id} className={`btn small ${tool === t.id ? 'primary' : ''}`} onClick={() => setTool(t.id)}>{TOOL_SHORT[t.id] || t.name}</button>
            ))}
          </div>
        </div>
        <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="row gap-6">
            <span className="hint-text grow">{toolHint(tool)}</span>
            <CopyBtn text={snippet} label="复制配置" onToast={push} />
          </div>
          <pre className="code-box">{snippet || '加载中…'}</pre>
          {tool === 'claude' && (
            <div className="row gap-6">
              <button className="btn primary" disabled={applying} onClick={apply}>{applying ? '写入中…' : '一键写入 Claude Code 配置'}</button>
              <span className="hint-text">会先备份原 settings.json</span>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ app */

function App() {
  const [page, setPage] = useState<Page>('overview');
  const [ready, setReady] = useState(false);
  const [status, setStatus] = useState<any>(null);
  const { toasts, push } = useToasts();

  useEffect(() => {
    initToken().then(() => setReady(true));
  }, []);
  useEffect(() => {
    if (!ready) return;
    const load = () => get('/ui/api/status').then(setStatus).catch(() => {});
    load();
    const t = setInterval(load, 4000);
    return () => clearInterval(t);
  }, [ready]);

  if (!ready) return <div className="empty"><span className="spin" style={{ marginRight: 8 }} />正在连接 anymux…</div>;

  const navItems: { id: Page; label: string; icon: ReactNode }[] = [
    { id: 'overview', label: '总览', icon: <Gauge size={16} /> },
    { id: 'providers', label: '上游', icon: <Server size={16} /> },
    { id: 'models', label: '模型', icon: <Boxes size={16} /> },
    { id: 'connect', label: '接入', icon: <Plug size={16} /> },
  ];
  const subs: Record<Page, string> = {
    overview: 'anymux · 本地协议网关',
    providers: '上游网关与密钥',
    models: '模型与协议支持',
    connect: '把工具接到 anymux',
  };
  const title = navItems.find((n) => n.id === page)?.label || '';

  return (
    <div className="app">
      <aside className="sidebar" data-app-sidebar="">
        <div className="brand">
          <div className="brand-mark">a</div>
          <div className="brand-text">
            <div className="brand-name">anymux</div>
            <div className="brand-sub">万能协议转接头</div>
          </div>
        </div>
        {navItems.map((n) => (
          <button key={n.id} className={`nav-item ${page === n.id ? 'active' : ''}`} onClick={() => setPage(n.id)}>
            <span className="ico">{n.icon}</span>
            <span>{n.label}</span>
          </button>
        ))}
        <div className="nav-spacer" />
        <div className="side-foot">
          <div className="status-line">
            <span className={`pill ${status ? 'ok' : ''}`}><i className={`dot ${status ? 'live' : ''}`} />{status ? '运行中' : '未连接'}</span>
          </div>
          :{status?.port || '…'} · v{status?.version || '…'}
        </div>
      </aside>
      <div className="main">
        <header className="topbar">
          <h1>{title}</h1>
          <span className="sub">{subs[page]}</span>
        </header>
        <main className="content">
          {page === 'overview' && <OverviewPage status={status} onNav={setPage} push={push} />}
          {page === 'providers' && <ProvidersPage push={push} />}
          {page === 'models' && <ModelsPage push={push} />}
          {page === 'connect' && <ConnectPage push={push} />}
        </main>
      </div>
      <div className="toast-wrap">
        {toasts.map((t) => <div key={t.id} className={`toast ${t.err ? 'err' : ''}`}>{t.text}</div>)}
      </div>
    </div>
  );
}

createRoot(document.getElementById('root')!).render(<App />);
