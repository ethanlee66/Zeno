import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { connect } from 'node:net';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const worker = path.join(path.dirname(fileURLToPath(import.meta.url)), 'dist', 'zeno-pi-worker.mjs');
const chunk = (content, finishReason = null) => `data: ${JSON.stringify({model:'mock',choices:[{delta:content === undefined ? {} : {content},finish_reason:finishReason}]})}\n\n`;
const sse = (...parts) => [...parts.map(p => chunk(p)), chunk(undefined, 'stop'), 'data: [DONE]\n\n'].join('');

const close = server => { server.closeAllConnections(); return new Promise(resolve => server.close(resolve)); };
/** Mock provider: `respond(body, res)` answers each request; returns the parsed request bodies. */
async function provider(t, respond) {
  const requests = [];
  const server = createServer((req, res) => {
    let body = '';
    req.setEncoding('utf8'); req.on('data', c => body += c);
    req.on('end', () => { requests.push(JSON.parse(body)); respond(res); });
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => close(server));
  return {requests, port: server.address().port};
}

/** Runs the worker for one request; `reply(frame)` answers tool/turn frames (default: end). Resolves all frames. */
async function runWorker(request, {env, reply = () => ({end:true})} = {}) {
  const proxyless = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/_proxy$/i.test(k)));
  const child = spawn(process.execPath, [worker], {stdio:['pipe','pipe','pipe'], env:{...proxyless, ...env}});
  const frames = [];
  let buffer = '';
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', data => {
    buffer += data;
    let i;
    while ((i = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, i); buffer = buffer.slice(i + 1);
      if (!line) continue;
      const frame = JSON.parse(line);
      frames.push(frame);
      if (frame.type === 'tool' || frame.type === 'turn') {
        const answer = reply(frame);
        if (answer === null) child.stdin.end(); else child.stdin.write(`${JSON.stringify(answer)}\n`);
      }
    }
  });
  child.stdin.write(`${JSON.stringify({
    api:'openai-completions', provider:'openai_compatible', model:'mock', key:'test-key', system:'system',
    prompt:'say hello', images:[], tools:[], timeout:5000, history:[], ...request,
  })}\n`);
  const timer = setTimeout(() => child.kill(), 10000);
  await new Promise(resolve => child.once('exit', resolve));
  clearTimeout(timer);
  return frames;
}

test('Pi worker streams text frames through the configured OpenAI-compatible endpoint', async t => {
  const {requests, port} = await provider(t, res => {
    res.writeHead(200, {'content-type':'text/event-stream'}); res.end(sse('Pi ', 'works'));
  });
  const frames = await runWorker({base:`http://127.0.0.1:${port}/v1`, history:[{role:'user',text:'q0'},{role:'assistant',text:'a0'}]});
  assert.deepEqual(frames.filter(f => f.type === 'text').map(f => f.text), ['Pi ', 'works']);
  assert.equal(frames.find(f => f.type === 'turn').text, 'Pi works');
  assert.equal(requests[0].model, 'mock');
  // History is plain text: no synthetic tool calls or results.
  assert.deepEqual(requests[0].messages.map(m => m.role), ['system', 'user', 'assistant', 'user']);
  assert.ok(requests[0].messages.every(m => !m.tool_calls && m.role !== 'tool'));
});

test('Pi worker passes the provider error message and the error that stopped it', async t => {
  const {port} = await provider(t, res => {
    res.writeHead(400, {'content-type':'application/json'}); res.end(JSON.stringify({error:{message:'Model Not Exist'}}));
  });
  const turn = (await runWorker({base:`http://127.0.0.1:${port}/v1`})).find(f => f.type === 'turn');
  assert.equal(turn.stop, 'error');
  assert.equal(turn.status, '400');
  assert.match(turn.error, /Model Not Exist/);

  // The host goes away mid-run: the error frame names why.
  const {port: okPort} = await provider(t, res => {
    res.writeHead(200, {'content-type':'text/event-stream'}); res.end(sse('hi'));
  });
  const frames = await runWorker({base:`http://127.0.0.1:${okPort}/v1`}, {reply: () => null});
  assert.deepEqual(frames.at(-1), {type:'error', message:'host disconnected'});
});

const [major, minor] = process.versions.node.split('.').map(Number);
const belowFloor = major < 22 || (major === 22 && minor < 19);
test('Pi worker sends provider traffic through HTTPS_PROXY / http_proxy',
  {skip: belowFloor && `Node ${process.version} is below the engines floor (>=22.19.0) the proxy support targets`}, async t => {
  const {requests, port} = await provider(t, res => {
    res.writeHead(200, {'content-type':'text/event-stream'}); res.end(sse('via proxy'));
  });
  // Fake proxy: tunnels CONNECT and forwards absolute-form requests, always to the mock provider.
  const seen = [];
  const proxy = createServer((req, res) => {
    seen.push(`${req.method} ${req.url}`);
    const upstream = connect(port, '127.0.0.1', () => {
      upstream.write(`${req.method} ${new URL(req.url).pathname} HTTP/1.1\r\n${Object.entries(req.headers).filter(([k]) => k !== 'connection').map(([k, v]) => `${k}: ${v}`).join('\r\n')}\r\nconnection: close\r\n\r\n`);
      req.pipe(upstream);
    });
    upstream.pipe(res.socket);
  });
  proxy.on('connect', (req, socket, head) => {
    seen.push(`CONNECT ${req.url}`);
    const upstream = connect(port, '127.0.0.1', () => {
      socket.write('HTTP/1.1 200 Connection Established\r\n\r\n');
      upstream.write(head); upstream.pipe(socket); socket.pipe(upstream);
    });
  });
  await new Promise(resolve => proxy.listen(0, '127.0.0.1', resolve));
  t.after(() => close(proxy));
  const proxyUrl = `http://127.0.0.1:${proxy.address().port}`;
  // `.invalid` never resolves: the request can only arrive through the proxy.
  for (const env of [{HTTPS_PROXY:proxyUrl, HTTP_PROXY:proxyUrl}, {http_proxy:proxyUrl}]) {
    seen.length = 0;
    const frames = await runWorker({base:'http://zeno-pi.invalid/v1'}, {env});
    assert.equal(frames.find(f => f.type === 'turn')?.text, 'via proxy', JSON.stringify(frames));
    assert.ok(seen.some(line => line.includes('zeno-pi.invalid')), seen.join('\n'));
  }
  // The other provider SDKs go through the same fetch (their replies fail to parse here; only the route matters).
  for (const [api, base] of [['anthropic-messages', 'http://zeno-pi.invalid'], ['google-generative-ai', 'http://zeno-pi.invalid/v1beta']]) {
    seen.length = 0;
    await runWorker({api, base}, {env:{HTTPS_PROXY:proxyUrl, HTTP_PROXY:proxyUrl}});
    assert.ok(seen.some(line => line.includes('zeno-pi.invalid')), `${api}: ${seen.join('\n')}`);
  }
  assert.equal(requests.length, 4);
});
