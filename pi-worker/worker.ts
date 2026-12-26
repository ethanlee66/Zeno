// One process per owner message. Pi owns provider turns; Rust owns all actions and approvals.
import { createInterface } from 'node:readline';
import { Agent, type AgentTool } from '@earendil-works/pi-agent-core';
import type { Message, Model, ImageContent, Tool } from '@earendil-works/pi-ai';

// stdout carries protocol frames only: library logging goes to stderr, which the host discards.
console.log = console.info = console.debug = (...args: unknown[]) => console.error(...args);
// NODE_USE_ENV_PROXY needs a newer Node than the 22.19 floor: route through the proxy explicitly. Loaded only when
// needed, so a proxy-less run never depends on it.
if (['HTTPS_PROXY', 'HTTP_PROXY'].some(k => process.env[k] || process.env[k.toLowerCase()])) {
  // undici is CommonJS: in the bundle only its default export is there.
  const { default: undici } = await import('undici');
  undici.setGlobalDispatcher(new undici.EnvHttpProxyAgent());
  globalThis.fetch = undici.fetch as unknown as typeof fetch;
}

type Api = 'anthropic-messages'|'google-generative-ai'|'openai-completions';
/** `api` and `base` arrive normalized by the host. */
interface Request {
  api: Api; provider: string; model: string; base: string; key: string; system: string;
  prompt: string; images: ImageContent[]; tools: Tool[]; timeout: number;
  history: {role: string; text: string}[];
}
const lines = createInterface({input: process.stdin, crlfDelay: Infinity});
const input = lines[Symbol.asyncIterator]();
const send = (msg: unknown) => process.stdout.write(JSON.stringify(msg) + '\n');
async function read<T>(): Promise<T> {
  const line = await input.next();
  if (line.done) throw new Error('host disconnected');
  return JSON.parse(line.value);
}
function modelFor(r: Request): Model<Api> {
  return { api: r.api, id: r.model, name: r.model, provider: r.provider, baseUrl: r.base,
    input: ['text','image'], reasoning: false, contextWindow: 128000, maxTokens: 8192,
    cost: {input:0,output:0,cacheRead:0,cacheWrite:0},
    ...(r.api === 'openai-completions' && { compat: {supportsStore:false, supportsDeveloperRole:false, supportsStrictMode:false} }),
  };
}
/** Earlier turns as plain text, like the host's other engines see them. */
function replay(r: Request, model: Model<Api>): Message[] {
  const usage = {input:0,output:0,cacheRead:0,cacheWrite:0,totalTokens:0,cost:{...model.cost,total:0}};
  return r.history.filter(({text}) => text).map(({role,text}): Message => role === 'assistant'
    ? {role:'assistant',api:model.api,provider:model.provider,model:model.id,usage,stopReason:'stop',content:[{type:'text',text}],timestamp:Date.now()}
    : {role:'user',content:text,timestamp:Date.now()});
}
async function loadStreamFn(api: Api) {
  switch (api) {
    case 'anthropic-messages': {
      const { streamSimple } = await import('@earendil-works/pi-ai/api/anthropic-messages');
      return (m: Model<Api>, ctx: Parameters<typeof streamSimple>[1], opts: Parameters<typeof streamSimple>[2]) =>
        streamSimple(m as Model<'anthropic-messages'>, ctx, opts);
    }
    case 'google-generative-ai': {
      const { streamSimple } = await import('@earendil-works/pi-ai/api/google-generative-ai');
      return (m: Model<Api>, ctx: Parameters<typeof streamSimple>[1], opts: Parameters<typeof streamSimple>[2]) =>
        streamSimple(m as Model<'google-generative-ai'>, ctx, opts);
    }
    default: {
      const { streamSimple } = await import('@earendil-works/pi-ai/api/openai-completions');
      return (m: Model<Api>, ctx: Parameters<typeof streamSimple>[1], opts: Parameters<typeof streamSimple>[2]) =>
        streamSimple(m as Model<'openai-completions'>, ctx, opts);
    }
  }
}

async function run(r: Request) {
  const model = modelFor(r);
  const providerStream = await loadStreamFn(model.api);
  const tools: AgentTool[] = r.tools.map(tool => ({...tool,label:tool.name,
    async execute(id,args) {
      send({type:'tool',id,name:tool.name,args});
      const {ok,text} = await read<{ok:boolean;text:string}>();
      if (!ok) throw new Error(text);
      return {content:[{type:'text',text}],details:null};
    },
  }));
  let next: Message[] = [];
  let finished = false;
  let failure: unknown;
  const agent = new Agent({
    initialState:{model,tools,systemPrompt:r.system,messages:replay(r,model)},
    toolExecution:'sequential',
    streamFn: (_,context,options) =>
      providerStream(model, context, {...options, apiKey:r.key, maxRetries:0, timeoutMs:r.timeout}),
    prepareNextTurnWithContext: () => ({messages:next}),
    async finishTurn({message,toolResults}) {
      const text = message.content.map(c => c.type === 'text' ? c.text : '').join('');
      send({type:'turn',text,usage:message.usage,stop:message.stopReason,tools:toolResults.length,
        status:message.errorMessage?.match(/\b[45]\d\d\b/)?.[0],error:message.errorMessage});
      let reply: {end:boolean;messages:Message[]};
      // Pi swallows hook errors: keep the cause for the error frame.
      try { reply = await read(); } catch (e) { failure = e; return {action:'end'}; }
      if (reply.end) { finished = true; return {action:'end'}; }
      next = reply.messages;
      if (!toolResults.length) return {action:'continue'};
    },
  });
  agent.subscribe(event => {
    if (event.type !== 'message_update') return;
    const ev = event.assistantMessageEvent;
    if (ev.type === 'thinking_delta') send({type:'thinking',text:ev.delta});
    else if (ev.type === 'text_delta') send({type:'text',text:ev.delta});
  });
  await agent.prompt(r.prompt,r.images);
  if (failure) throw failure;
  if (!finished) throw new Error('agent stopped');
}
try { await run(await read<Request>()); }
catch (e) { send({type:'error',message:e instanceof Error ? e.message : String(e)}); process.exitCode = 1; }
finally { lines.close(); process.stdin.destroy(); }
