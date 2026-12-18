// Mock upstream gateway for anymux tests. Supports Anthropic Messages, OpenAI Chat,
// OpenAI Responses over /v1/* with per-model protocol restrictions.
// Run: node tests/mock_upstream.mjs [port]
import http from 'node:http';

const port = Number(process.argv[2] || 4010);

const MODELS = [
  { id: 'm-anthropic', only: ['anthropic'] },
  { id: 'm-chat', only: ['chat'] },
  { id: 'm-responses', only: ['responses'] },
  { id: 'm-all', only: ['anthropic', 'chat', 'responses'] },
];

function modelInfo(id) {
  return MODELS.find((m) => m.id === id);
}

function sse(res, events, end = true) {
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
  for (const e of events) res.write(e);
  if (end) res.end();
}

function readJson(req) {
  return new Promise((resolve) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      try { resolve(JSON.parse(Buffer.concat(chunks).toString('utf8'))); }
      catch { resolve({}); }
    });
  });
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, `http://127.0.0.1:${port}`);
  const path = url.pathname;

  if (req.method === 'GET' && path === '/v1/models') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({
      object: 'list',
      data: MODELS.map((m) => ({
        id: m.id, object: 'model', context_window: 131072,
        supported_endpoint_types: m.only.map((x) => ({ anthropic: 'anthropic', chat: 'openai', responses: 'openai-response' }[x])),
      })),
    }));
    return;
  }

  const json = req.method === 'POST' ? await readJson(req) : {};
  const model = json.model || '';
  const info = modelInfo(model);

  const proto = path === '/v1/messages' ? 'anthropic' : path === '/v1/chat/completions' ? 'chat' : path === '/v1/responses' ? 'responses' : '';

  if (!proto || !info) {
    res.writeHead(404, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ error: { message: `no route ${path} or model ${model}` } }));
    return;
  }
  if (!info.only.includes(proto)) {
    res.writeHead(404, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ error: { message: `model ${model} does not support protocol ${proto}` } }));
    return;
  }

  const effort =
    json.output_config?.effort ||
    json.reasoning_effort ||
    json.reasoning?.effort ||
    null;

  const lastUser = (() => {
    if (proto === 'responses') {
      if (typeof json.input === 'string') return json.input;
      const arr = Array.isArray(json.input) ? json.input : [];
      for (let i = arr.length - 1; i >= 0; i--) {
        const it = arr[i];
        if (it.role === 'user') {
          if (typeof it.content === 'string') return it.content;
          if (Array.isArray(it.content)) return it.content.map((c) => c.text || '').join(' ');
        }
      }
      return '';
    }
    const msgs = json.messages || [];
    for (let i = msgs.length - 1; i >= 0; i--) {
      if (msgs[i].role === 'user') {
        if (typeof msgs[i].content === 'string') return msgs[i].content;
        if (Array.isArray(msgs[i].content)) {
          return msgs[i].content.map((c) => c.text || (c.type === 'image_url' || c.type === 'image' ? '[image]' : '')).join(' ');
        }
      }
    }
    return '';
  })();

  const wantTools = /TOOL_CALL/.test(lastUser);
  const hasImage = JSON.stringify(json).includes('"image_url"') || JSON.stringify(json).includes('"type":"image"') || JSON.stringify(json).includes('"type": "image"') || JSON.stringify(json).includes('input_image');
  const replyText = `echo:${model}|effort=${effort}|proto=${proto}|img=${hasImage ? 'yes' : 'no'}|said=${String(lastUser).slice(0, 60)}`;

  const stream = Boolean(json.stream);

  if (proto === 'anthropic') {
    if (!stream) {
      res.writeHead(200, { 'content-type': 'application/json' });
      const content = [{ type: 'text', text: replyText }];
      if (wantTools) content.push({ type: 'tool_use', id: 'toolu_mock', name: 'get_weather', input: { city: 'Paris' } });
      res.end(JSON.stringify({
        id: 'msg_mock', type: 'message', role: 'assistant', model,
        content, stop_reason: wantTools ? 'tool_use' : 'end_turn', stop_sequence: null,
        usage: { input_tokens: 11, output_tokens: 9, cache_read_input_tokens: 2, cache_creation_input_tokens: 0 },
      }));
      return;
    }
    const evs = [];
    const emit = (type, obj) => evs.push(`event: ${type}\ndata: ${JSON.stringify(obj)}\n\n`);
    emit('message_start', { type: 'message_start', message: { id: 'msg_mock', type: 'message', role: 'assistant', model, content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 11, output_tokens: 0 } } });
    emit('content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } });
    for (const part of [replyText.slice(0, 20), replyText.slice(20, 40), replyText.slice(40)]) {
      if (!part) continue;
      emit('content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: part } });
    }
    emit('content_block_stop', { type: 'content_block_stop', index: 0 });
    if (wantTools) {
      emit('content_block_start', { type: 'content_block_start', index: 1, content_block: { type: 'tool_use', id: 'toolu_mock', name: 'get_weather', input: {} } });
      emit('content_block_delta', { type: 'content_block_delta', index: 1, delta: { type: 'input_json_delta', partial_json: '{"city":' } });
      emit('content_block_delta', { type: 'content_block_delta', index: 1, delta: { type: 'input_json_delta', partial_json: '"Paris"}' } });
      emit('content_block_stop', { type: 'content_block_stop', index: 1 });
    }
    emit('message_delta', { type: 'message_delta', delta: { stop_reason: wantTools ? 'tool_use' : 'end_turn', stop_sequence: null }, usage: { output_tokens: 9 } });
    emit('message_stop', { type: 'message_stop' });
    sse(res, evs);
    return;
  }

  if (proto === 'chat') {
    if (!stream) {
      const msg = { role: 'assistant', content: wantTools ? null : replyText };
      if (wantTools) msg.tool_calls = [{ id: 'call_mock', type: 'function', function: { name: 'get_weather', arguments: '{"city":"Paris"}' } }];
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({
        id: 'chatcmpl_mock', object: 'chat.completion', created: 1, model,
        choices: [{ index: 0, message: msg, finish_reason: wantTools ? 'tool_calls' : 'stop' }],
        usage: { prompt_tokens: 11, completion_tokens: 9, total_tokens: 20 },
      }));
      return;
    }
    const c = (delta, finish = null) => `data: ${JSON.stringify({ id: 'chatcmpl_mock', object: 'chat.completion.chunk', created: 1, model, choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`;
    const evs = [c({ role: 'assistant', content: '' })];
    for (const part of [replyText.slice(0, 20), replyText.slice(20, 40), replyText.slice(40)]) {
      if (part) evs.push(c({ content: part }));
    }
    if (wantTools) {
      evs.push(c({ tool_calls: [{ index: 0, id: 'call_mock', type: 'function', function: { name: 'get_weather', arguments: '' } }] }));
      evs.push(c({ tool_calls: [{ index: 0, function: { arguments: '{"city":' } }] }));
      evs.push(c({ tool_calls: [{ index: 0, function: { arguments: '"Paris"}' } }] }));
    }
    evs.push(c({}, wantTools ? 'tool_calls' : 'stop'));
    evs.push(`data: ${JSON.stringify({ id: 'chatcmpl_mock', object: 'chat.completion.chunk', created: 1, model, choices: [], usage: { prompt_tokens: 11, completion_tokens: 9, total_tokens: 20 } })}\n\n`);
    evs.push('data: [DONE]\n\n');
    sse(res, evs);
    return;
  }

  if (proto === 'responses') {
    if (!stream) {
      const output = [{ type: 'message', id: 'msg_r', role: 'assistant', status: 'completed', content: [{ type: 'output_text', text: replyText }] }];
      if (wantTools) output.push({ type: 'function_call', id: 'fc_r', call_id: 'call_mock', name: 'get_weather', arguments: '{"city":"Paris"}', status: 'completed' });
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({
        id: 'resp_mock', object: 'response', created_at: 1, status: 'completed', model, output,
        usage: { input_tokens: 11, output_tokens: 9, total_tokens: 20 },
      }));
      return;
    }
    const ev = (type, obj) => `event: ${type}\ndata: ${JSON.stringify({ ...obj, type })}\n\n`;
    const evs = [
      ev('response.created', { response: { id: 'resp_mock', object: 'response', model, status: 'in_progress', output: [] } }),
      ev('response.output_item.added', { output_index: 0, item: { type: 'message', id: 'msg_r', role: 'assistant', status: 'in_progress', content: [] } }),
      ev('response.output_text.delta', { item_id: 'msg_r', output_index: 0, content_index: 0, delta: replyText.slice(0, 20) }),
      ev('response.output_text.delta', { item_id: 'msg_r', output_index: 0, content_index: 0, delta: replyText.slice(20) }),
    ];
    if (wantTools) {
      evs.push(ev('response.output_item.added', { output_index: 1, item: { type: 'function_call', id: 'fc_r', call_id: 'call_mock', name: 'get_weather', arguments: '', status: 'in_progress' } }));
      evs.push(ev('response.function_call_arguments.delta', { item_id: 'fc_r', output_index: 1, delta: '{"city":"Paris"}' }));
    }
    evs.push(ev('response.completed', { response: { id: 'resp_mock', object: 'response', model, status: 'completed', output: [], usage: { input_tokens: 11, output_tokens: 9, total_tokens: 20 } } }));
    sse(res, evs);
    return;
  }
});

server.listen(port, '127.0.0.1', () => {
  console.log(`mock upstream on http://127.0.0.1:${port}`);
});
