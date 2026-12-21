import React, { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import {
  Activity,
  Boxes,
  ClipboardList,
  Copy,
  FlaskConical,
  Gauge,
  Moon,
  Plug,
  PanelLeftClose,
  PanelLeftOpen,
  Plus,
  RefreshCw,
  Search,
  Server,
  Stethoscope,
  Sun,
  SunMoon,
  X,
} from 'lucide-react';
import './styles.css';
import { api, copyText, del, fmtContext, fmtInt, fmtMs, fmtTime, get, initToken, post, PROTOCOLS, Protocol } from './api';

/* ------------------------------------------------------------------ shared state */

type Page = 'overview' | 'models' | 'providers' | 'requests' | 'playground' | 'connect' | 'doctor';

interface Toast { id: number; text: string; err?: boolean }

function useToasts() {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const push = useCallback((text: string, err = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, err }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 3800);
  }, []);
  return { toasts, push };
}
type PushToast = (text: string, err?: boolean) => void;

/** Close overlays on Escape; restores nothing so callers just pass their close fn. */
function useEscape(onClose: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);
}

type ThemePref = 'system' | 'light' | 'dark';

function useTheme() {
  const [pref, setPref] = useState<ThemePref>(() => {
    const saved = localStorage.getItem('anymux:theme');
    return saved === 'light' || saved === 'dark' ? saved : 'system';
  });
  useEffect(() => {
    if (pref === 'system') document.documentElement.removeAttribute('data-theme');
    else document.documentElement.setAttribute('data-theme', pref);
    localStorage.setItem('anymux:theme', pref);
  }, [pref]);
  const cycle = () => setPref((p) => (p === 'system' ? 'light' : p === 'light' ? 'dark' : 'system'));
  const label = pref === 'system' ? '跟随系统' : pref === 'light' ? '浅色' : '深色';
  return { pref, label, cycle };
}

function StatusPill({ status }: { status: string }) {
  if (status === 'ok') return <span className="pill ok"><i className="dot" />成功</span>;
  if (status === 'error') return <span className="pill err"><i className="dot" />错误</span>;
  return <span className="pill warn"><i className="dot" />降级</span>;
}

function nativeSet(m: any): Record<string, string> {
  const set: Record<string, string> = {};
  for (const p of PROTOCOLS) {
    const tried = (m.tried || []).find((t: any) => t.protocol === p.id);
    if (tried?.ok) set[p.id] = 'native';
  }
  return set;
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

function CopyBtn({ text, label = '复制', small = true, onToast }: { text: string; label?: string; small?: boolean; onToast: PushToast }) {
  const [done, setDone] = useState(false);
  return (
    <button
      className={`btn ${small ? 'small' : ''} ghost`}
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        copyText(text);
        onToast('已复制到剪贴板');
        setDone(true);
        setTimeout(() => setDone(false), 1400);
      }}
    >
      <Copy size={small ? 13 : 14} />
      {done ? '已复制' : label}
    </button>
  );
}

/* ------------------------------------------------------------------ Overview */

function OverviewPage({ onNav, push }: { onNav: (p: Page) => void; push: PushToast }) {
  const [status, setStatus] = useState<any>(null);
  const [stats, setStats] = useState<any>(null);
  const [recent, setRecent] = useState<any[]>([]);
  const [models, setModels] = useState<any[]>([]);

  const refresh = useCallback(async () => {
    const s = await get('/ui/api/status').catch(() => null);
    if (s) setStatus(s);
    const st = await get('/ui/api/stats').catch(() => null);
    if (st) setStats(st);
    const lg = await get('/ui/api/logs?limit=8').catch(() => null);
    if (lg) setRecent(lg.requests || []);
    const md = await get('/ui/api/models').catch(() => null);
    if (md) setModels(md.models || []);
  }, []);

  useEffect(() => {
    refresh();
    const t = setInterval(refresh, 4000);
    return () => clearInterval(t);
  }, [refresh]);

  const job = status?.job;
  const base = `${location.origin}`;
  const openaiBase = `${location.origin}/v1`;
  const providers = status?.providers ?? 0;
  const totals = stats?.totals || {};

  return (
    <div className="page">
      <div className="card hero">
        <div className="status-dot" />
        <div className="grow">
          <h2>{status ? '网关运行中' : '连接中…'}</h2>
          <p>
            本地万能协议转接头 · 任何工具 × 任何模型 · v{status?.version || '…'}
            {status ? ` · 端口 ${status.port}` : ''}
          </p>
        </div>
        <div className="row wrap gap-12">
          <div className="endpoint-box"><span>Anthropic</span><b>{base}</b><CopyBtn text={base} onToast={push} /></div>
          <div className="endpoint-box"><span>OpenAI</span><b>{openaiBase}</b><CopyBtn text={openaiBase} onToast={push} /></div>
        </div>
      </div>

      {(providers === 0 || models.length === 0) && (
        <div className="card">
          <div className="empty">
            <div className="big">三步开始使用</div>
            <ol className="steps">
              <li>在 <a href="#" onClick={(e) => { e.preventDefault(); onNav('providers'); }}>上游</a> 添加上游网关（base URL + API key）</li>
              <li>运行探测，自动识别每个模型原生支持的协议和能力</li>
              <li>在 <a href="#" onClick={(e) => { e.preventDefault(); onNav('connect'); }}>接入</a> 里一键写入 Claude Code / 复制其他工具配置</li>
            </ol>
            <div style={{ marginTop: 16 }}>
              <button className="btn primary" onClick={() => onNav('providers')}>添加上游</button>
            </div>
          </div>
        </div>
      )}

      <div className="kpis">
        <div className="kpi"><div className="label">已接入模型</div><div className="value">{models.length}</div><div className="hint">{status?.probe_ok ?? 0} / {status?.probe_total ?? 0} 探测成功</div></div>
        <div className="kpi"><div className="label">上游</div><div className="value">{status?.providers_enabled ?? 0}<span style={{ fontSize: 13, color: 'var(--muted-foreground)', fontWeight: 400 }}> / {providers}</span></div><div className="hint">启用 / 全部</div></div>
        <div className="kpi"><div className="label">请求总数</div><div className="value">{fmtInt(totals.requests)}</div><div className="hint">{totals.requests ? `成功率 ${Math.round((totals.ok || 0) / totals.requests * 100)}%` : '暂无请求'}</div></div>
        <div className="kpi"><div className="label">平均首字延迟</div><div className="value">{fmtMs(totals.avg_ttft_ms)}</div><div className="hint">TTFT</div></div>
        <div className="kpi"><div className="label">平均吞吐</div><div className="value">{totals.avg_tokens_per_sec ? `${Math.round(totals.avg_tokens_per_sec)}` : '—'}<span style={{ fontSize: 12, color: 'var(--muted-foreground)', fontWeight: 400 }}> tok/s</span></div><div className="hint">输出 tokens</div></div>
      </div>

      <div className="grid-2">
        <div className="card">
          <div className="card-head"><h2>快速操作</h2></div>
          <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="row wrap gap-12">
              <button className="btn primary" disabled={job?.running} onClick={async () => { await post('/ui/api/probe', { force: false }); push('探测已开始'); }}>探测全部上游</button>
              <button className="btn" disabled={job?.running} onClick={async () => { await post('/ui/api/probe', { force: true }); push('全量重探已开始'); }}>全量重探</button>
              <button className="btn ghost" onClick={() => onNav('providers')}>管理上游</button>
            </div>
            {job?.running ? (
              <div>
                <div className="row gap-6" style={{ marginBottom: 6 }}><span className="spin" /><span>{job.label}… {job.done}/{job.total || '?'}</span></div>
                <div className="progress"><div style={{ width: `${job.total ? (job.done / job.total) * 100 : 10}%` }} /></div>
              </div>
            ) : job?.finished_at ? (
              <div className="hint-text">上次探测：{job.ok} 成功 / {job.total} 个模型 · {fmtTime(job.finished_at)}</div>
            ) : null}
          </div>
        </div>
        <div className="card">
          <div className="card-head"><h2>最近请求</h2><button className="btn small ghost" onClick={() => onNav('requests')}>查看全部 →</button></div>
          <div className="table-wrap">
            <table className="table">
              <thead><tr><th>时间</th><th>模型</th><th>协议</th><th>状态</th><th className="num">tok/s</th><th className="num">耗时</th></tr></thead>
              <tbody>
                {recent.length === 0 && <tr><td colSpan={6} className="dim" style={{ textAlign: 'center', padding: 24 }}>暂无请求</td></tr>}
                {recent.map((r, i) => (
                  <tr key={i}>
                    <td className="faint">{fmtTime(r.ts)}</td>
                    <td className="mono">{r.model_id || r.model || '—'}</td>
                    <td className="faint mono">{r.passthrough ? '透传' : '转换'}</td>
                    <td><StatusPill status={r.status >= 400 ? 'error' : r.warnings?.length ? 'warn' : 'ok'} /></td>
                    <td className="num">{r.tokens_per_sec ? Math.round(r.tokens_per_sec) : '—'}</td>
                    <td className="num">{fmtMs(r.ms)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      </div>

      {models.length > 0 && (
        <div className="card">
          <div className="card-head"><h2>协议矩阵速览</h2><span className="sub">按上游分组的模型原生支持 / 可转换情况</span></div>
          <div className="table-wrap">
            <table className="table">
              <thead><tr><th>模型</th><th>上游</th><th>协议</th><th>上下文</th><th>思考等级</th></tr></thead>
              <tbody>
                {models.slice(0, 8).map((m) => (
                  <ModelRowCells key={m.model_id} m={m} />
                ))}
              </tbody>
            </table>
          </div>
          {models.length > 8 && <div className="card-body" style={{ textAlign: 'center' }}><button className="btn small" onClick={() => onNav('models')}>查看全部 {models.length} 个模型</button></div>}
        </div>
      )}
    </div>
  );
}

function ModelRowCells({ m }: { m: any }) {
  const p = m.profile || {};
  const levels: string[] = p.levels?.value || [];
  const def = p.default_level?.value;
  return (
    <>
      <td><div className="cell-model"><span className="name">{m.model_id}</span></div></td>
      <td className="dim">{m.provider_name}</td>
      <td><ProtoBadges protocols={m.protocols} tried={m.tried} /></td>
      <td>{fmtContext(m.ctx)}</td>
      <td>
        {levels.length > 0 ? (
          <span className="chips">
            {levels.map((l) => <span key={l} className={`chip mono ${l === def ? 'green' : ''}`}>{l}{l === def ? ' ★' : ''}</span>)}
          </span>
        ) : <span className="faint">未知</span>}
      </td>
    </>
  );
}

/* ------------------------------------------------------------------ Models + Drawer */

const ALL_LEVELS = ['off', 'low', 'medium', 'high', 'xhigh', 'max'];

const CAP_GROUP: Record<string, [string, string]> = {
  levels: ['思考', '思考等级支持范围'],
  default_level: ['思考', '默认思考等级（未指定时自动注入）'],
  context_window: ['上下文', '上下文窗口'],
  max_output: ['上下文', '最大输出 tokens'],
  vision: ['多模态', '图片输入'],
  pdf: ['多模态', 'PDF 输入'],
  json_schema: ['结构化输出', 'JSON Schema 严格模式'],
  json_object: ['结构化输出', 'JSON Object 模式'],
  tools: ['工具', '工具调用'],
  behaves_as: ['其他', 'Claude Code behavesAs 映射'],
};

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

function FieldRow({ label, effKey, k, value, eff, baseline, manual }: any) {
  const f = eff[effKey];
  const base = baseline?.[effKey];
  const man = manual?.[effKey] !== undefined && manual?.[effKey] !== null;
  return (
    <>
      <div className="k">{label}</div>
      <div>
        {value}
        {sourceTag(f?.source)}
        {f?.confidence !== undefined && <span className="faint" style={{ fontSize: 11 }}> · 置信 {Math.round(f.confidence * 100)}%</span>}
        {f?.at && <span className="faint" style={{ fontSize: 11 }}> · {fmtTime(f.at)}</span>}
        {man && <span className="chip amber" style={{ marginLeft: 6 }}>已手动覆盖</span>}
        {!f && base && <span className="hint-text" style={{ marginLeft: 6 }}>未探测，沿用内置基线</span>}
      </div>
    </>
  );
}

function ModelDrawer({ modelId, onClose, onChanged, push }: { modelId: string; onClose: () => void; onChanged: () => void; push: PushToast }) {
  const [data, setData] = useState<any>(null);
  const [form, setForm] = useState<any>({});
  const [busy, setBusy] = useState<string>('');
  const [showProbeSummary, setShowProbeSummary] = useState<any>(null);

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
      behaves_as: d.manual?.behaves_as ?? '',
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
    if (form.behaves_as) manual.behaves_as = form.behaves_as;
    await post('/ui/api/model/override', { model_id: modelId, manual });
    push('已保存手动覆盖');
    await load();
    onChanged();
  };

  const reset = async () => {
    await post('/ui/api/model/override', { model_id: modelId, reset: true });
    push('已恢复自动能力档案');
    await load();
    onChanged();
  };

  const probeOptions = async (options: string[]) => {
    setBusy(options.join(','));
    try {
      const r = await post('/ui/api/model/probe-options', { model_id: modelId, options });
      setShowProbeSummary(r.summary);
      push('实测完成');
      await load();
      onChanged();
    } catch (e: any) { push(String(e.message || e), true); }
    finally { setBusy(''); }
  };

  if (!data) return <div className="drawer-backdrop" onClick={onClose}><div className="drawer" onClick={(e) => e.stopPropagation()}><div className="drawer-body">加载中…</div></div></div>;
  const eff = data.effective || {};
  const effLevels: string[] = eff.levels?.value || [];
  const toggleLevel = (l: string) => {
    const cur: string[] = form.levels ?? [...effLevels];
    const next = cur.includes(l) ? cur.filter((x) => x !== l) : [...cur, l].sort((a, b) => ALL_LEVELS.indexOf(a) - ALL_LEVELS.indexOf(b));
    setForm({ ...form, levels: next.length ? next : null });
  };

  const capRows: { key: string; label: string; value: string }[] = [
    { key: 'levels', label: '思考等级', value: fmtCapValue(eff.levels?.value) },
    { key: 'default_level', label: '默认思考等级', value: fmtCapValue(eff.default_level?.value) },
    { key: 'context_window', label: '上下文窗口', value: eff.context_window?.value ? `${fmtInt(eff.context_window.value)} (${fmtContext(eff.context_window.value)})` : '未知' },
    { key: 'max_output', label: '最大输出', value: eff.max_output?.value ? fmtInt(eff.max_output.value) : '未知' },
    { key: 'vision', label: '图片输入', value: fmtCapValue(eff.vision?.value) },
    { key: 'pdf', label: 'PDF 输入', value: fmtCapValue(eff.pdf?.value) },
    { key: 'json_schema', label: 'JSON Schema 严格模式', value: fmtCapValue(eff.json_schema?.value) },
    { key: 'json_object', label: 'JSON Object 模式', value: fmtCapValue(eff.json_object?.value) },
    { key: 'tools', label: '工具调用', value: fmtCapValue(eff.tools?.value) },
  ];
  const groups: Record<string, { key: string; label: string; value: string }[]> = {};
  for (const r of capRows) {
    const g = (CAP_GROUP[r.key] || ['其他', ''])[0];
    (groups[g] ||= []).push(r);
  }
  const tried: any[] = data.tried || [];
  const testedAt = data.probed_at || '';

  return (
    <div className="drawer-backdrop" onClick={onClose}>
      <div className="drawer" onClick={(e) => e.stopPropagation()}>
        <div className="drawer-head">
          <div className="grow"><h2>{data.model_id}</h2><div className="faint" style={{ fontSize: 12 }}>{data.provider_id} · 上游模型 {data.upstream_model} · 原生 {data.native_protocol}</div></div>
          <button className="btn small ghost" onClick={onClose} title="关闭 (Esc)"><X size={15} />关闭</button>
        </div>
        <div className="drawer-body">
          <div className="drawer-section">
            <h3>原生协议探测（各协议一次真实小请求）</h3>
            {tried.length === 0 ? <div className="hint-text">暂无探测记录（重新探测后可见每个协议的实测结果）</div> : (
              <div className="checks">
                {tried.map((t: any) => (
                  <div key={t.protocol} className={`check-row ${t.ok ? 'ok' : 'bad'}`}>
                    <span className="mark">{t.ok ? '✓' : '✕'}</span>
                    <div><div className="name">{PROTOCOLS.find((p) => p.id === t.protocol)?.name || t.protocol} <span className="faint" style={{ fontWeight: 400 }}>HTTP {t.status} · {fmtMs(t.latency_ms)}</span></div>
                      {!t.ok && t.error && <div className="detail">{t.error}</div>}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          <div className="drawer-section">
            <h3>生效能力档案（按能力分组 · 含来源）</h3>
            {Object.entries(groups).map(([g, rows]) => (
              <div key={g} style={{ marginBottom: 12 }}>
                <div className="hint-text" style={{ fontWeight: 600, marginBottom: 4 }}>{g}</div>
                <div className="kv">
                  {rows.map((r) => (
                    <FieldRow key={r.key} effKey={r.key} label={r.label} value={r.value} eff={eff} baseline={data.baseline} manual={data.manual} />
                  ))}
                </div>
              </div>
            ))}
            {eff.behaves_as?.value && (
              <div className="kv"><div className="k">behavesAs</div><div className="mono">{eff.behaves_as.value}{sourceTag(eff.behaves_as.source)}</div></div>
            )}
          </div>

          <div className="drawer-section">
            <h3>实测能力（真实请求）</h3>
            <div className="row wrap gap-6">
              <button className="btn small" disabled={!!busy} onClick={() => probeOptions(['effort'])}>测思考等级</button>
              <button className="btn small" disabled={!!busy} onClick={() => probeOptions(['vision'])}>测图片</button>
              <button className="btn small" disabled={!!busy} onClick={() => probeOptions(['json'])}>测结构化输出</button>
              {busy && <span className="row gap-6 faint"><span className="spin" />正在实测…</span>}
            </div>
            {showProbeSummary && <pre className="code-box" style={{ marginTop: 8 }}>{JSON.stringify(showProbeSummary, null, 2)}</pre>}
          </div>

          <div className="drawer-section">
            <h3>手动覆盖（最高优先级）</h3>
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
                <button className="btn primary small" onClick={save}>保存覆盖</button>
                {data.manual && <button className="btn small ghost" onClick={reset}>清除手动覆盖</button>}
              </div>
            </div>
          </div>

          {data.learnings?.length > 0 && (
            <div className="drawer-section">
              <h3>被动学习记录（来自上游报错）</h3>
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                {data.learnings.map((l: any, i: number) => (
                  <div key={i} className="check-row">
                    <span className="mark">i</span>
                    <div><div className="name">{l.kind}</div><div className="detail">{l.detail} · {fmtTime(l.at)}</div></div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function ModelsPage({ push }: { push: PushToast }) {
  const [models, setModels] = useState<any[]>([]);
  const [job, setJob] = useState<any>(null);
  const [q, setQ] = useState('');
  const [proto, setProto] = useState<string>('all');
  const [drawer, setDrawer] = useState<string>('');
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(async () => {
    const d = await get('/ui/api/models');
    setModels(d.models || []);
    setJob(d.job);
    setLoading(false);
  }, []);
  useEffect(() => { refresh(); const t = setInterval(refresh, 2000); return () => clearInterval(t); }, [refresh]);

  const filtered = useMemo(() => models.filter((m) => {
    if (q && !`${m.model_id} ${m.upstream_model} ${m.provider_name}`.toLowerCase().includes(q.toLowerCase())) return false;
    if (proto !== 'all' && m.protocols[proto] === 'unsupported') return false;
    return true;
  }), [models, q, proto]);

  const grouped: Record<string, any[]> = {};
  for (const m of filtered) (grouped[m.provider_id] ||= []).push(m);

  return (
    <div className="page">
      <div className="row wrap gap-12">
        <div className="grow" style={{ maxWidth: 360 }}><input className="input" placeholder="搜索模型 / 上游…" value={q} onChange={(e) => setQ(e.target.value)} /></div>
        <select className="input" style={{ width: 180 }} value={proto} onChange={(e) => setProto(e.target.value)}>
          <option value="all">全部协议可用</option>
          {PROTOCOLS.map((p) => <option key={p.id} value={p.id}>仅看 {p.short} 路径</option>)}
        </select>
        <span className="spacer" />
        {job?.running && <span className="pill info"><span className="spin" />{job.label} {job.done}/{job.total || '?'}</span>}
        <button className="btn primary" disabled={job?.running} onClick={async () => { await post('/ui/api/probe', { force: false }); push('探测已开始'); }}>重新探测</button>
        <button className="btn" disabled={job?.running} onClick={async () => { await post('/ui/api/probe', { force: true }); push('全量重探已开始'); }}>全量重探</button>
      </div>

      <div className="card">
        <div className="card-head"><h2>模型矩阵</h2><span className="sub">绿色 = 原生透传 · 蓝色 = 自动转换 · 点击行查看能力档案</span></div>
        {loading ? <div className="empty">加载中…</div> : filtered.length === 0 ? (
          <div className="empty"><div className="big">没有模型</div>还没有探测到可用模型。先到「上游」添加上游，再运行探测。</div>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead><tr><th>模型</th><th>协议</th><th>上下文</th><th>思考等级（★ 默认）</th><th>能力</th><th></th></tr></thead>
              <tbody>
                {Object.entries(grouped).map(([pid, list]) => (
                  <React.Fragment key={pid}>
                    <tr className="group-row"><td colSpan={6}>{list[0].provider_name} <span className="mono faint" style={{ marginLeft: 6, fontWeight: 400, textTransform: 'none' }}>{pid}</span><span style={{ marginLeft: 8, fontWeight: 400, color: 'var(--muted-foreground)' }}>· {list.length} 个模型</span></td></tr>
                    {list.map((m) => <ModelRow key={m.model_id} m={m} onOpen={() => setDrawer(m.model_id)} />)}
                  </React.Fragment>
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
  const caps: { label: string; cls: string }[] = [];
  if (p.vision?.value === true) caps.push({ label: '图片', cls: 'green' });
  if (p.vision?.value === false) caps.push({ label: '无图片', cls: '' });
  if (p.json_schema?.value === true) caps.push({ label: 'JSON Schema', cls: 'green' });
  if (p.json_schema?.value === false) caps.push({ label: '无 Schema', cls: 'amber' });
  if (m.has_override) caps.push({ label: '已手动覆盖', cls: 'amber' });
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
      <td><span className="chips">{caps.map((c) => <span key={c.label} className={`chip ${c.cls}`}>{c.label}</span>)}</span></td>
      <td className="faint">详情 →</td>
    </tr>
  );
}

/* ------------------------------------------------------------------ Providers */

const PROVIDER_TEMPLATES = [
  { id: 'openai', name: 'OpenAI 兼容', base_url: '', prefix: '', protocol_order: ['openai_chat_completions', 'openai_responses', 'anthropic_messages'] },
  { id: 'anthropic', name: 'Anthropic 兼容', base_url: '', prefix: '', protocol_order: ['anthropic_messages', 'openai_chat_completions', 'openai_responses'] },
  { id: 'deepseek', name: 'DeepSeek 官方', base_url: 'https://api.deepseek.com/anthropic', prefix: 'ds', protocol_order: ['anthropic_messages', 'openai_chat_completions'] },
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
  // Model selection: `selected` is the kept list, `whitelist` decides whether unlisted models are hidden.
  const initialList: string[] = useMemo(() => {
    const set = new Set<string>([...(editing?.models || []), ...knownModels]);
    return Array.from(set).sort();
  }, [editing, knownModels]);
  const [allNames, setAllNames] = useState<string[]>(initialList);
  const [selected, setSelected] = useState<Set<string>>(new Set(editing?.models || []));
  const [whitelist, setWhitelist] = useState<boolean>(!!editing?.models_whitelist);
  const [discovering, setDiscovering] = useState(false);
  const [modelQuery, setModelQuery] = useState('');
  const [manualInput, setManualInput] = useState('');
  const [busy, setBusy] = useState(false);
  const [probeAfter, setProbeAfter] = useState(true);
  useEscape(onClose);
  const keySet = !!editing?.has_key;

  const discover = async (announce = true) => {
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
        // New model list: keep current selections, and auto-select everything when nothing chosen yet.
        setSelected((prev) => {
          if (prev.size === 0) return new Set(live);
          return prev;
        });
        if (announce) push(`从上游获取到 ${live.length} 个模型`);
      } else if (announce) {
        push('上游 /v1/models 未返回模型（可手动添加）', true);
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
    if (effectiveWhitelist && list.length === 0) { push('已开启“只启用勾选的模型”，请至少勾选一个模型', true); return; }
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
  const hiddenCount = allNames.length - selected.size;
  const effectiveWhitelist = whitelist || (editing?.models_whitelist ?? false);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" style={{ width: 'min(760px, 100%)' }} onClick={(e) => e.stopPropagation()}>
        <div className="modal-head"><h2>{isNew ? '添加上游' : `编辑上游 · ${editing.id}`}</h2><button className="btn small ghost" onClick={onClose} title="关闭 (Esc)"><X size={15} />关闭</button></div>
        <div className="modal-body">
          {isNew && (
            <div className="row wrap gap-6">
              {PROVIDER_TEMPLATES.map((t) => (
                <button key={t.id} className="btn small" onClick={() => setForm({ ...form, base_url: t.base_url, prefix: form.prefix || t.prefix, protocol_order: t.protocol_order.join(','), name: form.name || (t.id !== 'custom' ? t.name : form.name) })}>{t.name}</button>
              ))}
            </div>
          )}
          <div className="form-grid">
            <label className="field">ID（短标识，用于前缀和配置）<input className="input" placeholder="自动从名称生成" value={form.id} disabled={!isNew} onChange={(e) => setForm({ ...form, id: e.target.value })} /></label>
            <label className="field">显示名称<input className="input" placeholder="例如 公司网关" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} /></label>
            <label className="field span-2">Base URL（根地址，自动拼接 /v1/messages 等）<input className="input mono" placeholder="https://api.example.com 或 http://192.168.1.10:3000" value={form.base_url} onChange={(e) => setForm({ ...form, base_url: e.target.value })} /></label>
            <label className="field">模型前缀<input className="input" placeholder="默认取 ID 前 8 位" value={form.prefix} onChange={(e) => setForm({ ...form, prefix: e.target.value })} /></label>
            <label className="field">API Key{keySet && <span className="hint-text">已保存；留空表示保持不变</span>}
              <input className="input" type="password" placeholder={keySet ? '（保持不变）' : 'sk-… 或 env:VAR'} value={form.api_key} onChange={(e) => setForm({ ...form, api_key: e.target.value })} />
            </label>
            <label className="field">协议探测顺序（可留空自动）
              <input className="input mono" placeholder="anthropic_messages,openai_chat_completions" value={form.protocol_order} onChange={(e) => setForm({ ...form, protocol_order: e.target.value })} />
            </label>
            <label className="field">备注<input className="input" value={form.note} onChange={(e) => setForm({ ...form, note: e.target.value })} /></label>
          </div>

          <div className="model-pick">
            <div className="row wrap gap-6">
              <strong style={{ fontSize: 13 }}>可用模型</strong>
              <span className="hint-text">{allNames.length ? `已选 ${selected.size} / ${allNames.length}` : '尚未获取模型列表'}</span>
              <span className="spacer" />
              <button className="btn small" disabled={discovering || !form.base_url} onClick={() => discover()}>{discovering ? <><span className="spin" /> 获取中…</> : '⟳ 从上游获取模型'}</button>
            </div>
            <label className="row gap-6" style={{ fontSize: 12.5, color: 'var(--muted-foreground)' }}>
              <input type="checkbox" checked={effectiveWhitelist}
                onChange={(e) => setWhitelist(e.target.checked)} />
              只启用勾选的模型（未勾选的不出现在模型矩阵，也不参与探测）
            </label>
            {allNames.length > 0 && (
              <>
                <div className="row gap-6">
                  <input className="input" style={{ flex: 1 }} placeholder="搜索模型…" value={modelQuery} onChange={(e) => setModelQuery(e.target.value)} />
                  <button className="btn small" onClick={() => setSelected(new Set([...selected, ...visible]))}>全选</button>
                  <button className="btn small" onClick={() => { const next = new Set(selected); visible.forEach((n) => next.delete(n)); setSelected(next); }}>取消全选</button>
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
              <input className="input mono" style={{ flex: 1, minWidth: 220 }} placeholder="手动添加模型名（多个用逗号分隔）" value={manualInput}
                onChange={(e) => setManualInput(e.target.value)}
                onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); addManual(); } }} />
              <button className="btn small" onClick={addManual} disabled={!manualInput.trim()}>＋ 添加</button>
            </div>
            {effectiveWhitelist && hiddenCount > 0 && (
              <div className="hint-text">将隐藏 {hiddenCount} 个未勾选的模型；保存后探测只针对勾选的模型。</div>
            )}
            {!effectiveWhitelist && allNames.length > selected.size && (
              <div className="hint-text">未开启“只启用勾选的模型”：保存后上游 /v1/models 返回的模型都会参与探测{selected.size > 0 ? `；你选的 ${selected.size} 个会在上游列表不可用时兜底使用` : ''}。</div>
            )}
          </div>

          <label className="row gap-6" style={{ fontSize: 13, color: 'var(--muted-foreground)' }}><input type="checkbox" checked={probeAfter} onChange={(e) => setProbeAfter(e.target.checked)} /> 保存后立即探测该上游</label>
        </div>
        <div className="modal-foot"><button className="btn ghost" onClick={onClose}>取消</button><button className="btn primary" disabled={busy || !form.base_url} onClick={submit}>{busy ? '保存中…' : '保存'}</button></div>
      </div>
    </div>
  );
}

function ProvidersPage({ push, reloadConfig }: { push: PushToast; reloadConfig: () => void }) {
  const [providers, setProviders] = useState<any[]>([]);
  const [models, setModels] = useState<any[]>([]);
  const [editing, setEditing] = useState<any | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [job, setJob] = useState<any>(null);

  const refresh = useCallback(async () => {
    const d = await get('/ui/api/providers');
    setProviders(d.providers || []);
    setModels((d.models || []));
    setJob(d.job);
    reloadConfig();
  }, [reloadConfig]);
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
        <div className="row gap-6">
          {providers.length > 0 && <span className="sub">{providers.length} 个上游 · {models.length} 个模型</span>}
          <span className="spacer" />
          {job?.running && <span className="pill info"><span className="spin" />{job.label} {job.done}/{job.total || '?'}</span>}
          <button className="btn primary" onClick={() => { setEditing(null); setModalOpen(true); }}>＋ 添加上游</button>
        </div>
      </div>

      {providers.length === 0 ? (
        <div className="card"><div className="empty"><div className="big">还没有上游</div>把任意 Anthropic / OpenAI 兼容网关的 base URL 与 API key 填进来，anymux 会自动探测每个模型支持哪些协议。</div></div>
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

      {modalOpen && <ProviderModal editing={editing} knownModels={editing?.discovered || []} onClose={() => setModalOpen(false)} onSaved={() => refresh()} push={push} />}
    </div>
  );
}

/* ------------------------------------------------------------------ Requests */

function RequestDetail({ r, onClose }: { r: any; onClose: () => void }) {
  useEscape(onClose);
  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head"><h2>请求详情</h2><button className="btn small ghost" onClick={onClose} title="关闭 (Esc)"><X size={15} />关闭</button></div>
        <div className="modal-body">
          <div className="kv">
            <div className="k">时间</div><div>{r.ts}</div>
            <div className="k">路径</div><div className="mono">{r.path}</div>
            <div className="k">状态</div><div><StatusPill status={r.status >= 400 ? 'error' : r.warnings?.length ? 'warn' : 'ok'} /> <span className="mono">HTTP {r.status}</span></div>
            <div className="k">请求模型</div><div className="mono">{r.model || '—'}</div>
            <div className="k">路由目标</div><div className="mono">{r.model_id || '—'} → {r.provider_id} / {r.upstream_model}</div>
            <div className="k">协议</div><div className="mono">{r.inbound} → {r.outbound} {r.passthrough ? '（原生透传）' : '（协议转换）'}</div>
            <div className="k">耗时 / TTFT</div><div>{fmtMs(r.ms)} / {fmtMs(r.ttft_ms)} {r.ttfb_ms !== null && <span className="faint">（TTFB {fmtMs(r.ttfb_ms)}）</span>}</div>
            <div className="k">Tokens</div><div>输入 {fmtInt(r.input_tokens)} · 输出 {fmtInt(r.output_tokens)} · 缓存读 {fmtInt(r.cache_read_tokens)} {r.cache_creation_tokens > 0 ? `· 缓存写 ${fmtInt(r.cache_creation_tokens)}` : ''}</div>
            <div className="k">吞吐</div><div>{r.tokens_per_sec ? `${r.tokens_per_sec} tok/s` : '—'}</div>
            <div className="k">思考等级</div><div>请求 {r.effort_requested || '未指定'} → 生效 {r.effort_applied || '未发送'}{r.effort_requested ? '' : (r.effort_applied ? '（自动注入）' : '')}</div>
          </div>
          {r.warnings?.length > 0 && (
            <div>
              <h3 style={{ fontSize: 12, textTransform: 'uppercase', color: 'var(--muted-foreground)', margin: '0 0 6px' }}>转换告警 / 降级</h3>
              <div className="checks">{r.warnings.map((w: string, i: number) => <div key={i} className="check-row"><span className="mark" style={{ color: 'var(--warning-foreground)' }}>!</span><div className="detail">{w}</div></div>)}</div>
            </div>
          )}
          {r.error && (
            <div>
              <h3 style={{ fontSize: 12, textTransform: 'uppercase', color: 'var(--muted-foreground)', margin: '0 0 6px' }}>错误</h3>
              <div className="code-box" style={{ borderColor: 'var(--error)' }}>{r.error}</div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function RequestsPage({ push }: { push: PushToast }) {
  const [rows, setRows] = useState<any[]>([]);
  const [stats, setStats] = useState<any>(null);
  const [modelFilter, setModelFilter] = useState('');
  const [statusFilter, setStatusFilter] = useState('');
  const [auto, setAuto] = useState(true);
  const [detail, setDetail] = useState<any>(null);
  const [modelIds, setModelIds] = useState<string[]>([]);

  const refresh = useCallback(async () => {
    const qs = new URLSearchParams({ limit: '200' });
    if (modelFilter) qs.set('model', modelFilter);
    if (statusFilter) qs.set('status', statusFilter);
    const d = await get(`/ui/api/logs?${qs.toString()}`).catch(() => null);
    if (d) setRows(d.requests || []);
    const s = await get('/ui/api/stats').catch(() => null);
    if (s) setStats(s);
    const m = await get('/ui/api/models').catch(() => null);
    if (m) setModelIds((m.models || []).map((x: any) => x.model_id));
  }, [modelFilter, statusFilter]);

  useEffect(() => { refresh(); }, [refresh]);
  useEffect(() => { if (!auto) return; const t = setInterval(refresh, 2500); return () => clearInterval(t); }, [auto, refresh]);

  const totals = stats?.totals || {};
  const models = stats?.models || [];

  return (
    <div className="page">
      <div className="kpis">
        <div className="kpi"><div className="label">请求数</div><div className="value">{fmtInt(totals.requests)}</div></div>
        <div className="kpi"><div className="label">成功率</div><div className="value">{totals.requests ? `${Math.round((totals.ok || 0) / totals.requests * 100)}%` : '—'}</div></div>
        <div className="kpi"><div className="label">平均 TTFT</div><div className="value">{fmtMs(totals.avg_ttft_ms)}</div></div>
        <div className="kpi"><div className="label">平均吞吐</div><div className="value">{totals.avg_tokens_per_sec ? Math.round(totals.avg_tokens_per_sec) : '—'}<span style={{ fontSize: 12, fontWeight: 400, color: 'var(--muted-foreground)' }}> tok/s</span></div></div>
      </div>

      {models.length > 0 && (
        <div className="card">
          <div className="card-head"><h2>按模型统计</h2></div>
          <div className="table-wrap">
            <table className="table">
              <thead><tr><th>模型</th><th className="num">请求</th><th className="num">成功率</th><th className="num">平均 TTFT</th><th className="num">平均 tok/s</th><th className="num">输入 tokens</th><th className="num">输出 tokens</th></tr></thead>
              <tbody>
                {models.map((m: any) => (
                  <tr key={m.model_id} className="clickable" onClick={() => setModelFilter(m.model_id)}>
                    <td className="mono">{m.model_id}</td>
                    <td className="num">{fmtInt(m.requests)}</td>
                    <td className="num">{m.requests ? `${Math.round((m.ok / m.requests) * 100)}%` : '—'}</td>
                    <td className="num">{fmtMs(m.avg_ttft_ms)}</td>
                    <td className="num">{m.avg_tokens_per_sec ? Math.round(m.avg_tokens_per_sec) : '—'}</td>
                    <td className="num">{fmtInt(m.input_tokens)}</td>
                    <td className="num">{fmtInt(m.output_tokens)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      <div className="card">
        <div className="card-head">
          <h2>请求流</h2>
          <div className="row gap-6">
            <select className="input" style={{ width: 220 }} value={modelFilter} onChange={(e) => setModelFilter(e.target.value)}>
              <option value="">全部模型</option>
              {[...new Set([...modelIds, ...rows.map((r) => r.model_id).filter(Boolean)])].map((id) => <option key={id} value={id}>{id}</option>)}
            </select>
            <select className="input" style={{ width: 110 }} value={statusFilter} onChange={(e) => setStatusFilter(e.target.value)}>
              <option value="">全部状态</option><option value="ok">成功</option><option value="error">错误</option>
            </select>
            <label className="row gap-6" style={{ fontSize: 12.5 }}><input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} /> 自动刷新</label>
            <button className="btn small" onClick={refresh}>刷新</button>
          </div>
        </div>
        <div className="table-wrap">
          <table className="table">
            <thead><tr><th>时间</th><th>模型</th><th>协议</th><th>状态</th><th>思考等级</th><th className="num">TTFT</th><th className="num">tok/s</th><th className="num">输入 / 输出</th><th className="num">耗时</th></tr></thead>
            <tbody>
              {rows.length === 0 && <tr><td colSpan={9} className="dim" style={{ textAlign: 'center', padding: 30 }}>暂无请求记录</td></tr>}
              {rows.map((r, i) => (
                <tr key={i} className="clickable" onClick={() => setDetail(r)}>
                  <td className="faint" style={{ whiteSpace: 'nowrap' }}>{fmtTime(r.ts)}</td>
                  <td><div className="cell-model"><span className="name">{r.model_id || r.model || '—'}</span></div></td>
                  <td><span className="chip mono">{r.inbound} → {r.outbound}</span>{!r.passthrough && <span className="chip" style={{ marginLeft: 4 }}>转换</span>}</td>
                  <td><StatusPill status={r.status >= 400 ? 'error' : r.warnings?.length ? 'warn' : 'ok'} /></td>
                  <td className="mono">{r.effort_applied || '—'}</td>
                  <td className="num">{fmtMs(r.ttft_ms)}</td>
                  <td className="num">{r.tokens_per_sec ? Math.round(r.tokens_per_sec) : '—'}</td>
                  <td className="num">{fmtInt(r.input_tokens)} / {fmtInt(r.output_tokens)}</td>
                  <td className="num">{fmtMs(r.ms)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
      {detail && <RequestDetail r={detail} onClose={() => setDetail(null)} />}
    </div>
  );
}

/* ------------------------------------------------------------------ Playground */

function PlaygroundPage({ push }: { push: PushToast }) {
  const [models, setModels] = useState<any[]>([]);
  const [model, setModel] = useState('');
  const [protocol, setProtocol] = useState<Protocol>('anthropic_messages');
  const [effort, setEffort] = useState('default');
  const [prompt, setPrompt] = useState('用一句话介绍你自己。');
  const [system, setSystem] = useState('');
  const [maxTokens, setMaxTokens] = useState(512);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ status: number; ms: number; text: string; meta: string } | null>(null);
  const [lastLog, setLastLog] = useState<any>(null);

  useEffect(() => {
    get('/ui/api/models').then((d) => {
      setModels(d.models || []);
      if (!model && d.models?.length) setModel(d.models[0].model_id);
    });
  }, []);

  const run = async () => {
    if (!model) return;
    setBusy(true);
    setResult(null);
    try {
      const logBefore = new Date().toISOString();
      const r = await post('/ui/api/playground', {
        model, protocol, prompt, system: system || undefined,
        effort: effort === 'default' ? undefined : effort,
        max_tokens: maxTokens, stream: true,
      });
      let text = '';
      const body: string = r.body || '';
      if (body.trim().startsWith('{') && !body.includes('\ndata:') && !body.includes('event:')) {
        try {
          const j = JSON.parse(body);
          text = extractText(protocol, j);
        } catch { text = body; }
      } else {
        text = extractSseText(protocol, body);
      }
      setResult({ status: r.status, ms: r.ms, text, meta: r.ok ? '成功' : `HTTP ${r.status}` });
      if (!r.ok) push(`请求失败：HTTP ${r.status}`, true);
      // fetch latest log for this model
      const lg = await get(`/ui/api/logs?limit=5&model=${encodeURIComponent(model)}`).catch(() => null);
      if (lg?.requests?.length) setLastLog(lg.requests[0]);
      void logBefore;
    } catch (e: any) { push(String(e.message || e), true); }
    finally { setBusy(false); }
  };

  const selected = models.find((m) => m.model_id === model);
  const eff = selected?.profile || {};
  const levels: string[] = eff.levels?.value || [];

  return (
    <div className="page">
      <div className="grid-2">
        <div className="card">
          <div className="card-head"><h2>调试台</h2><span className="sub">请求走真实网关链路（规范化 → 转换 → 日志）</span></div>
          <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="form-grid">
              <label className="field span-2">模型
                <select className="input" value={model} onChange={(e) => setModel(e.target.value)}>
                  {models.map((m) => <option key={m.model_id} value={m.model_id}>{m.model_id}（原生 {m.native_protocol}）</option>)}
                </select>
              </label>
              <label className="field">模拟客户端协议（入站）
                <select className="input" value={protocol} onChange={(e) => setProtocol(e.target.value as Protocol)}>
                  {PROTOCOLS.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
                </select>
              </label>
              <label className="field">思考等级
                <select className="input" value={effort} onChange={(e) => setEffort(e.target.value)}>
                  <option value="default">不指定（由网关按模型默认注入）</option>
                  {ALL_LEVELS.map((l) => <option key={l} value={l}>{l}{levels.includes(l) ? '' : '（模型不支持，将被 clamp）'}</option>)}
                </select>
              </label>
              <label className="field">System（可选）<input className="input" value={system} onChange={(e) => setSystem(e.target.value)} placeholder="可选 system prompt" /></label>
              <label className="field">Max tokens<input className="input" type="number" value={maxTokens} onChange={(e) => setMaxTokens(Number(e.target.value) || 512)} /></label>
            </div>
            <label className="field">用户消息<textarea className="input" rows={4} value={prompt} onChange={(e) => setPrompt(e.target.value)} /></label>
            <div className="row gap-6">
              <button className="btn primary" disabled={busy || !model} onClick={run}>{busy ? '请求中…' : '发送'}</button>
              {selected && <span className="hint-text">该模型原生支持 {PROTOCOLS.find((p) => p.id === selected.native_protocol)?.short}；入站选不同协议时会自动转换。</span>}
            </div>
          </div>
        </div>

        <div className="card">
          <div className="card-head"><h2>响应</h2>{result && <span className="sub">HTTP {result.status} · {fmtMs(result.ms)}</span>}</div>
          <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="stream-out">{result ? (result.text || '（空响应）') : '点击「发送」查看结果'}</div>
            {result && result.text && <div className="row gap-6"><CopyBtn text={result.text} label="复制响应" onToast={push} /></div>}
            {lastLog && (
              <div>
                <h3 style={{ fontSize: 12, textTransform: 'uppercase', color: 'var(--muted-foreground)', margin: '0 0 8px' }}>本次实际路由</h3>
                <div className="kv">
                  <div className="k">协议路径</div><div className="mono">{lastLog.inbound} → {lastLog.outbound} {lastLog.passthrough ? '（透传）' : '（转换）'}</div>
                  <div className="k">思考等级</div><div>请求 {lastLog.effort_requested || '未指定'} → 生效 {lastLog.effort_applied || '未发送'}</div>
                  <div className="k">Tokens</div><div>输入 {fmtInt(lastLog.input_tokens)} · 输出 {fmtInt(lastLog.output_tokens)}{lastLog.tokens_per_sec ? ` · ${lastLog.tokens_per_sec} tok/s` : ''}</div>
                  <div className="k">TTFT</div><div>{fmtMs(lastLog.ttft_ms)}</div>
                </div>
                {lastLog.warnings?.length > 0 && (
                  <div className="checks" style={{ marginTop: 10 }}>{lastLog.warnings.map((w: string, i: number) => <div key={i} className="check-row"><span className="mark" style={{ color: 'var(--warning-foreground)' }}>!</span><div className="detail">{w}</div></div>)}</div>
                )}
                {lastLog.error && <div className="code-box" style={{ marginTop: 10, borderColor: 'var(--error)' }}>{lastLog.error}</div>}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function extractText(protocol: Protocol, j: any): string {
  if (protocol === 'anthropic_messages') {
    return (j.content || []).map((c: any) => c.type === 'text' ? c.text : c.type === 'thinking' ? `[思考] ${c.thinking}` : c.type === 'tool_use' ? `[工具调用] ${c.name}(${JSON.stringify(c.input)})` : '').filter(Boolean).join('\n') || JSON.stringify(j, null, 2);
  }
  if (protocol === 'openai_chat_completions') {
    const msg = j.choices?.[0]?.message || {};
    const parts = [];
    if (msg.reasoning_content) parts.push(`[思考] ${msg.reasoning_content}`);
    if (msg.content) parts.push(msg.content);
    for (const tc of msg.tool_calls || []) parts.push(`[工具调用] ${tc.function?.name}(${tc.function?.arguments})`);
    return parts.join('\n') || JSON.stringify(j, null, 2);
  }
  const out = j.output || [];
  const parts: string[] = [];
  for (const it of out) {
    if (it.type === 'message') for (const c of it.content || []) if (c.text) parts.push(c.text);
    else if (it.type === 'reasoning') parts.push(`[思考] ${(it.summary || []).map((s: any) => s.text).join('')}`);
    else if (it.type === 'function_call') parts.push(`[工具调用] ${it.name}(${it.arguments})`);
  }
  return parts.join('\n') || JSON.stringify(j, null, 2);
}

function extractSseText(protocol: Protocol, body: string): string {
  let text = '';
  let think = '';
  const tools: string[] = [];
  for (const line of body.split('\n')) {
    const l = line.trim();
    if (!l.startsWith('data:')) continue;
    const payload = l.slice(5).trim();
    if (!payload || payload === '[DONE]') continue;
    let ev: any;
    try { ev = JSON.parse(payload); } catch { continue; }
    if (protocol === 'anthropic_messages') {
      if (ev.type === 'content_block_delta') {
        if (ev.delta?.type === 'text_delta') text += ev.delta.text;
        else if (ev.delta?.type === 'thinking_delta') think += ev.delta.thinking;
        else if (ev.delta?.type === 'input_json_delta') tools.push(ev.delta.partial_json);
      } else if (ev.type === 'error') text += `\n[错误] ${ev.error?.message}`;
    } else if (protocol === 'openai_chat_completions') {
      const d = ev.choices?.[0]?.delta;
      if (d?.content) text += d.content;
      if (d?.reasoning_content) think += d.reasoning_content;
      if (d?.tool_calls) for (const tc of d.tool_calls) if (tc.function?.arguments) tools.push(tc.function.arguments);
      if (ev.error) text += `\n[错误] ${ev.error.message}`;
    } else {
      if (ev.type === 'response.output_text.delta') text += ev.delta || '';
      else if (ev.type === 'response.reasoning_summary_text.delta') think += ev.delta || '';
      else if (ev.type === 'response.function_call_arguments.delta') tools.push(ev.delta || '');
      else if (ev.type === 'error') text += `\n[错误] ${ev.message}`;
    }
  }
  const parts = [];
  if (think) parts.push(`[思考] ${think}`);
  if (text) parts.push(text);
  if (tools.length) parts.push(`[工具调用参数] ${tools.join('')}`);
  return parts.join('\n\n') || body.slice(0, 2000);
}

/* ------------------------------------------------------------------ Connect */

function ConnectPage({ push }: { push: PushToast }) {
  const [info, setInfo] = useState<any>(null);
  const [tool, setTool] = useState('claude');
  const [snippet, setSnippet] = useState('');
  const [applying, setApplying] = useState(false);

  const refresh = useCallback(async () => {
    const d = await get(`/ui/api/connect?tool=${encodeURIComponent(tool)}`);
    setInfo(d);
    setSnippet(d.snippet || '');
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

  return (
    <div className="page">
      <div className="card">
        <div className="card-head"><h2>接入工具</h2><span className="sub">大多数工具只要 base URL + key；Claude Code 支持一键写入</span></div>
        <div className="card-body">
          <div className="form-grid">
            <div className="row gap-12">
              <div className="kpi grow"><div className="label">Anthropic 兼容端点</div><div className="mono" style={{ marginTop: 4, wordBreak: 'break-all' }}>{info?.base_url_anthropic || '…'}</div></div>
              <div className="kpi grow"><div className="label">OpenAI 兼容端点</div><div className="mono" style={{ marginTop: 4, wordBreak: 'break-all' }}>{info?.base_url_openai || '…'}</div></div>
            </div>
          </div>
          <div className="hint-text" style={{ marginTop: 10 }}>API Key 就是网关本地 token（可在 config.toml 或下面 Claude Code 片段里查看）。任何支持 Anthropic / OpenAI 兼容接口的工具（Cursor、Cline、Continue、Aider、OpenCode 等）把地址指到上面的端点即可。</div>
        </div>
      </div>

      <div className="grid-2">
        <div className="card">
          <div className="card-head"><h2>选择工具</h2><span className="sub">配置预设</span></div>
          <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            {tools.map((t: any) => (
              <button key={t.id} className={`nav-item ${tool === t.id ? 'active' : ''}`} onClick={() => setTool(t.id)}>
                <span className="grow" style={{ fontWeight: 600 }}>{t.name}</span>
                {t.writable && <span className="chip green">可一键写入</span>}
                {t.id === 'claude' && t.detected && <span className="chip">已检测到安装</span>}
                {t.id === 'codex' && t.detected && <span className="chip">已检测到安装</span>}
                {tool === t.id && <span>●</span>}
              </button>
            ))}
            <div className="hint-text">
              {tool === 'claude' && 'Claude Code：写入 ~/.claude/settings.anymux.json，并把托管键合并进 ~/.claude/settings.json（保留 hooks/plugins，自动备份）。也可用 claude --settings 单独指定。'}
              {tool === 'codex' && 'Codex CLI：复制片段到 ~/.codex/config.toml，并通过环境变量 ANYMUX_TOKEN 提供密钥。'}
              {tool === 'cursor' && 'Cursor / 其他 OpenAI 兼容工具：填写 base URL 与 API Key。'}
              {tool === 'anthropic' && '通用 Anthropic 客户端：设置 ANTHROPIC_BASE_URL 与 ANTHROPIC_AUTH_TOKEN。'}
            </div>
          </div>
        </div>

        <div className="card">
          <div className="card-head"><h2>配置内容</h2><CopyBtn text={snippet} label="复制" onToast={push} /></div>
          <div className="card-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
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
    </div>
  );
}

/* ------------------------------------------------------------------ Doctor */

function DoctorPage({ push }: { push: PushToast }) {
  const [data, setData] = useState<any>(null);
  const refresh = useCallback(async () => { const d = await get('/ui/api/doctor'); setData(d); }, []);
  useEffect(() => { refresh(); }, [refresh]);
  return (
    <div className="page">
      <div className="card">
        <div className="card-head"><h2>系统诊断</h2><div className="row gap-6"><span className="sub">{data?.generated_at ? fmtTime(data.generated_at) : ''}</span><button className="btn small" onClick={() => { refresh(); push('已重新检查'); }}>重新检查</button></div></div>
        <div className="card-body">
          <div className="checks">
            {(data?.checks || []).map((c: any, i: number) => (
              <div key={i} className={`check-row ${c.ok ? 'ok' : 'bad'}`}>
                <span className="mark">{c.ok ? '✓' : '✕'}</span>
                <div><div className="name">{c.name}</div><div className="detail">{c.detail}{c.hint && !c.ok ? ` — ${c.hint}` : ''}</div></div>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ Command palette */

interface CmdItem {
  id: string;
  group: string;
  label: string;
  hint?: string;
  icon: React.ReactNode;
  run: () => void;
}

function CommandPalette({ items, onClose }: { items: CmdItem[]; onClose: () => void }) {
  const [q, setQ] = useState('');
  const [idx, setIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const filtered = useMemo(() => {
    const s = q.trim().toLowerCase();
    if (!s) return items;
    return items.filter((it) => `${it.group} ${it.label} ${it.hint || ''}`.toLowerCase().includes(s));
  }, [items, q]);

  useEffect(() => { inputRef.current?.focus(); }, []);
  useEffect(() => { setIdx(0); }, [q]);
  useEscape(onClose);

  const run = (it: CmdItem | undefined) => { if (!it) return; onClose(); it.run(); };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); setIdx((i) => Math.min(i + 1, filtered.length - 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setIdx((i) => Math.max(i - 1, 0)); }
    else if (e.key === 'Enter') { e.preventDefault(); run(filtered[idx]); }
  };

  let lastGroup = '';
  return (
    <div className="cmdk-backdrop" onClick={onClose}>
      <div className="cmdk" onClick={(e) => e.stopPropagation()} onKeyDown={onKey}>
        <div className="cmdk-input-row">
          <Search size={16} />
          <input
            ref={inputRef}
            className="cmdk-input"
            placeholder="搜索页面、操作或模型…"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
          <span className="kbd">Esc</span>
        </div>
        <div className="cmdk-list">
          {filtered.length === 0 && <div className="hint-text" style={{ padding: 16, textAlign: 'center' }}>没有匹配项</div>}
          {filtered.map((it, i) => {
            const showGroup = it.group !== lastGroup;
            lastGroup = it.group;
            return (
              <React.Fragment key={it.id}>
                {showGroup && <div className="cmdk-group">{it.group}</div>}
                <button
                  className={`cmdk-item ${i === idx ? 'active' : ''}`}
                  onMouseEnter={() => setIdx(i)}
                  onClick={() => run(it)}
                >
                  {it.icon}
                  <span>{it.label}</span>
                  {it.hint && <span className="cmdk-meta">{it.hint}</span>}
                </button>
              </React.Fragment>
            );
          })}
        </div>
        <div className="cmdk-foot">
          <span><span className="kbd">↑</span> <span className="kbd">↓</span> 选择</span>
          <span><span className="kbd">↵</span> 执行</span>
          <span className="spacer" />
          <span>Ctrl K 随时打开</span>
        </div>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ App shell */

function App() {
  const [page, setPage] = useState<Page>('overview');
  const [ready, setReady] = useState(false);
  const [status, setStatus] = useState<any>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteModels, setPaletteModels] = useState<any[]>([]);
  const [collapsed, setCollapsed] = useState<boolean>(() => localStorage.getItem('anymux:sidebar') === 'collapsed');
  const { toasts, push } = useToasts();
  const theme = useTheme();
  const reloadRef = useRef<() => void>(() => {});

  useEffect(() => {
    initToken().then(() => { setReady(true); });
  }, []);
  useEffect(() => {
    if (!ready) return;
    const load = () => get('/ui/api/status').then(setStatus).catch(() => {});
    load();
    const t = setInterval(load, 4000);
    return () => clearInterval(t);
  }, [ready]);
  useEffect(() => {
    localStorage.setItem('anymux:sidebar', collapsed ? 'collapsed' : 'open');
  }, [collapsed]);

  // Global shortcuts: Ctrl/Cmd+K opens palette, Alt+1..7 jumps between pages.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      } else if (e.altKey && e.key >= '1' && e.key <= '7') {
        const order: Page[] = ['overview', 'models', 'providers', 'requests', 'playground', 'connect', 'doctor'];
        const target = order[Number(e.key) - 1];
        if (target) { e.preventDefault(); setPage(target); }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  useEffect(() => {
    if (!paletteOpen) return;
    get('/ui/api/models').then((d) => setPaletteModels(d.models || [])).catch(() => {});
  }, [paletteOpen]);

  const navItems: { id: Page; label: string; icon: React.ReactNode }[] = [
    { id: 'overview', label: '总览', icon: <Gauge size={16} /> },
    { id: 'models', label: '模型矩阵', icon: <Boxes size={16} /> },
    { id: 'providers', label: '上游', icon: <Server size={16} /> },
    { id: 'requests', label: '请求观测', icon: <Activity size={16} /> },
    { id: 'playground', label: '调试台', icon: <FlaskConical size={16} /> },
    { id: 'connect', label: '接入工具', icon: <Plug size={16} /> },
    { id: 'doctor', label: '诊断', icon: <Stethoscope size={16} /> },
  ];

  const paletteItems: CmdItem[] = useMemo(() => {
    const pages: CmdItem[] = navItems.map((n) => ({
      id: `page-${n.id}`, group: '页面', label: n.label, hint: `Alt+${navItems.indexOf(n) + 1}`,
      icon: n.icon, run: () => setPage(n.id),
    }));
    const actions: CmdItem[] = [
      { id: 'act-probe', group: '操作', label: '探测全部上游', icon: <RefreshCw size={15} />, run: async () => { await post('/ui/api/probe', { force: false }); push('探测已开始'); } },
      { id: 'act-reprobe', group: '操作', label: '全量重探（忽略缓存）', icon: <RefreshCw size={15} />, run: async () => { await post('/ui/api/probe', { force: true }); push('全量重探已开始'); } },
      { id: 'act-add-provider', group: '操作', label: '添加上游', icon: <Plus size={15} />, run: () => setPage('providers') },
      { id: 'act-theme', group: '操作', label: `切换主题（当前：${theme.label}）`, icon: <SunMoon size={15} />, run: theme.cycle },
    ];
    const models: CmdItem[] = paletteModels.map((m) => ({
      id: `model-${m.model_id}`, group: '模型', label: m.upstream_model || m.model_id,
      hint: m.model_id, icon: <Boxes size={15} />, run: () => setPage('models'),
    }));
    return [...pages, ...actions, ...models];
  }, [paletteModels, theme.pref]);

  if (!ready) return <div className="empty"><span className="spin" style={{ marginRight: 8 }} />正在连接 anymux…</div>;

  const title = navItems.find((n) => n.id === page)?.label || '';
  const ThemeIcon = theme.pref === 'light' ? Sun : theme.pref === 'dark' ? Moon : SunMoon;

  return (
    <div className="app">
      <aside className={`sidebar ${collapsed ? 'collapsed' : ''}`} data-app-sidebar="">
        <div className="brand">
          <div className="brand-mark">a</div>
          <div className="brand-text">
            <div className="brand-name">anymux</div>
            <div className="brand-sub">万能协议转接头</div>
          </div>
          <span className="spacer" />
          {!collapsed && (
            <button className="icon-btn" onClick={() => setCollapsed(true)} title="收起侧边栏">
              <PanelLeftClose size={15} />
            </button>
          )}
        </div>

        <div className="nav-label">工作台</div>
        {navItems.slice(0, 6).map((n, i) => (
          <button key={n.id} className={`nav-item ${page === n.id ? 'active' : ''}`} onClick={() => setPage(n.id)} title={`${n.label} (Alt+${i + 1})`}>
            <span className="ico">{n.icon}</span>
            <span>{n.label}</span>
            {!collapsed && <span className="nav-key">⌥{i + 1}</span>}
          </button>
        ))}
        <div className="nav-label">系统</div>
        {navItems.slice(6).map((n, i) => (
          <button key={n.id} className={`nav-item ${page === n.id ? 'active' : ''}`} onClick={() => setPage(n.id)} title={`${n.label} (Alt+${i + 7})`}>
            <span className="ico">{n.icon}</span>
            <span>{n.label}</span>
            {!collapsed && <span className="nav-key">⌥{i + 7}</span>}
          </button>
        ))}

        <div className="nav-spacer" />
        <div className="side-actions">
          {collapsed && (
            <button className="icon-btn" onClick={() => setCollapsed(false)} title="展开侧边栏">
              <PanelLeftOpen size={15} />
            </button>
          )}
          <button className="theme-btn" onClick={theme.cycle} title="切换主题">
            <ThemeIcon size={14} />
            <span>主题：{theme.label}</span>
          </button>
        </div>
        <div className="side-foot">
          <div className="status-line">
            <span className={`pill ${status ? 'ok' : ''}`}><i className={`dot ${status ? 'live' : ''}`} />{status ? '运行中' : '未连接'}</span>
          </div>
          :{status?.port || '…'} · v{status?.version || '…'}<br />{status?.data_dir}
        </div>
      </aside>
      <div className="main">
        <header className="topbar">
          {collapsed && (
            <button className="icon-btn" onClick={() => setCollapsed(false)} title="展开侧边栏">
              <PanelLeftOpen size={16} />
            </button>
          )}
          <h1>{title}</h1>
          <span className="sub">anymux · 本地协议网关</span>
          <span className="spacer" />
          {status?.job?.running && <span className="pill info"><span className="spin" />{status.job.label} {status.job.done}/{status.job.total || '?'}</span>}
          <button className="search-trigger" onClick={() => setPaletteOpen(true)} title="命令面板 (Ctrl+K)">
            <Search size={14} />
            <span className="label">搜索或跳转…</span>
            <span className="spacer" />
            <span className="kbd">Ctrl</span><span className="kbd">K</span>
          </button>
        </header>
        <main className="content">
          {page === 'overview' && <OverviewPage onNav={setPage} push={push} />}
          {page === 'models' && <ModelsPage push={push} />}
          {page === 'providers' && <ProvidersPage push={push} reloadConfig={() => reloadRef.current()} />}
          {page === 'requests' && <RequestsPage push={push} />}
          {page === 'playground' && <PlaygroundPage push={push} />}
          {page === 'connect' && <ConnectPage push={push} />}
          {page === 'doctor' && <DoctorPage push={push} />}
        </main>
      </div>
      {paletteOpen && <CommandPalette items={paletteItems} onClose={() => setPaletteOpen(false)} />}
      <div className="toast-wrap">
        {toasts.map((t) => <div key={t.id} className={`toast ${t.err ? 'err' : ''}`}>{t.text}</div>)}
      </div>
    </div>
  );
}

createRoot(document.getElementById('root')!).render(<App />);
