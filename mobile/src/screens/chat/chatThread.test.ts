/// <reference types="node" />
/**
 * Focused Node render & contract tests for `ChatScreen` + `Thread` windowing.
 * `mobile/package.json` ships `react` without `react-test-renderer`, so this file uses a minimal
 * hook/memo/context runner to verify real `ChatScreen.tsx` & `Thread.tsx` element allocations,
 * boundary Q&A semantics, pagination, follow/KeepPlace callbacks, and the `Thread` children contract.
 * Native scroll anchoring and RN layout are outside Node simulation scope.
 */
import assert from "node:assert/strict";
import module from "node:module";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import realReact from "react";
import * as realJsxRuntime from "react/jsx-runtime";
import { message, newRun, type Message, type Run } from "../../logic/chat.ts";
import { answersOf, latestQuestion } from "../../logic/choice.ts";
import type { ChatState } from "../../logic/chatter.ts";

const stats = { rowElements: 0, toArrayCalls: 0, mvRenders: 0, mvMounts: 0, mvUnmounts: 0 };
const resetStats = () => {
  stats.rowElements = stats.toArrayCalls = stats.mvRenders = stats.mvMounts = stats.mvUnmounts = 0;
};
const hostEl = (tag: string, props: Record<string, unknown>, key?: string) =>
  realJsxRuntime.jsx(tag as any, props, key);

let currentFiber: any = null;
let hookIdx = 0;
const ctxStack = new Map<any, any[]>();
let scrollHandle: any = null;
let keyboardDismissCalls = 0;

const depsEq = (a?: readonly unknown[], b?: readonly unknown[]) =>
  !!a && !!b && a.length === b.length && a.every((x, i) => Object.is(x, b[i]));
const shallowEq = (a: any, b: any) => {
  if (Object.is(a, b)) return true;
  if (!a || !b || typeof a !== "object" || typeof b !== "object") return false;
  const ka = Object.keys(a);
  return ka.length === Object.keys(b).length && ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && Object.is(a[k], b[k]));
};
const isEl = (v: any) => v !== null && typeof v === "object" && "$$typeof" in v;
const readCtx = (ctx: any) => {
  const s = ctxStack.get(ctx);
  return s && s.length > 0 ? s[s.length - 1] : ctx._currentValue;
};

class MiniRenderer {
  root: any = null;
  effects: any[] = [];

  mount(el: any) {
    this.root = this.reconcile(null, el);
    this.flush();
  }
  update(el: any) {
    this.root = this.reconcile(this.root, el);
    this.flush();
  }
  unmount() {
    this.destroy(this.root);
    this.root = null;
  }
  schedule(f: any) {
    if (!f.mounted) return;
    f.child = this.reconcile(f.child, this.invoke(f, f.props));
    this.flush();
  }
  flush() {
    for (const e of this.effects.splice(0)) {
      if (!e.fiber.mounted) continue;
      if (typeof e.cleanup === "function") e.cleanup();
      e.cleanup = e.create();
    }
  }
  invoke(f: any, props: any) {
    const [pf, ph] = [currentFiber, hookIdx];
    currentFiber = f;
    hookIdx = 0;
    f.contexts.clear();
    try {
      return f.type(props);
    } finally {
      currentFiber = pf;
      hookIdx = ph;
    }
  }
  ctxChanged(f: any): boolean {
    for (const [ctx, val] of f.contexts) if (!Object.is(readCtx(ctx), val)) return true;
    return false;
  }
  propagate(node: any): void {
    if (!node) return;
    if (Array.isArray(node)) {
      for (const n of node) this.propagate(n);
      return;
    }
    if ((node.kind === "fn" || node.kind === "memo") && this.ctxChanged(node)) {
      node.child = this.reconcile(node.child, this.invoke(node, node.props));
      return;
    }
    if (node.child) this.propagate(node.child);
  }
  destroy(node: any) {
    if (!node) return;
    if (Array.isArray(node)) {
      for (const n of node) this.destroy(n);
      return;
    }
    node.mounted = false;
    if (node.effects) for (const e of node.effects.values()) if (typeof e.cleanup === "function") e.cleanup();
    if (node.child) this.destroy(node.child);
    if (node.props?.ref && typeof node.props.ref === "object") node.props.ref.current = null;
  }
  reconcile(prev: any, next: any): any {
    if (next == null || typeof next === "boolean") {
      if (prev) this.destroy(prev);
      return null;
    }
    if (typeof next === "string" || typeof next === "number") return { kind: "text", value: String(next), mounted: true };
    if (Array.isArray(next)) {
      const prevArr = Array.isArray(prev) ? prev : prev ? [prev] : [];
      const byKey = new Map<string, any>();
      prevArr.forEach((p, i) => p && byKey.set(p.matchKey ?? `__${i}`, p));
      const used = new Set<any>();
      const out = next.map((el, i) => {
        const k = isEl(el) && el.key !== null ? String(el.key) : `__${i}`;
        const m = byKey.get(k) ?? null;
        if (m) used.add(m);
        const child = this.reconcile(m, el);
        if (child && !Array.isArray(child)) child.matchKey = k;
        return child;
      });
      for (const p of prevArr) if (p && !used.has(p)) this.destroy(p);
      return out;
    }
    if (!isEl(next)) return null;
    const { type, props, key } = next;
    if (type === realReact.Fragment) return this.reconcile(prev, props.children);
    if (typeof type === "object" && (type.$$typeof === Symbol.for("react.context") || type.$$typeof === Symbol.for("react.provider"))) {
      const ctx = type._context ?? type;
      const s = ctxStack.get(ctx) ?? [];
      s.push(props.value);
      ctxStack.set(ctx, s);
      try {
        return this.reconcile(prev, props.children);
      } finally {
        s.pop();
      }
    }
    if (typeof type === "object" && type.$$typeof === Symbol.for("react.memo")) {
      if (prev?.kind === "memo" && prev.memoType === type && prev.key === key) {
        if ((type.compare ?? shallowEq)(prev.props, props) && !this.ctxChanged(prev)) {
          this.propagate(prev.child);
          return prev;
        }
        prev.props = props;
        prev.child = this.reconcile(prev.child, this.invoke(prev, props));
        return prev;
      }
      if (prev) this.destroy(prev);
      const f: any = { kind: "memo", memoType: type, type: type.type, key, props, hooks: [], effects: new Map(), contexts: new Map(), mounted: true, renderer: this, child: null };
      f.child = this.reconcile(null, this.invoke(f, props));
      return f;
    }
    if (typeof type === "function" && type.prototype?.isReactComponent) {
      if (prev?.kind === "class" && prev.type === type && prev.key === key) {
        const before = prev.instance.props;
        prev.instance.props = props;
        const rendered = prev.instance.render();
        const snap = prev.instance.getSnapshotBeforeUpdate?.(before, prev.instance.state);
        prev.child = this.reconcile(prev.child, rendered);
        prev.instance.componentDidUpdate?.(before, prev.instance.state, snap);
        return prev;
      }
      if (prev) this.destroy(prev);
      const inst = new type(props);
      inst.props = props;
      return { kind: "class", type, key, instance: inst, mounted: true, child: this.reconcile(null, inst.render()) };
    }
    if (typeof type === "function") {
      if (prev?.kind === "fn" && prev.type === type && prev.key === key) {
        if (prev.el === next && !this.ctxChanged(prev)) {
          this.propagate(prev.child);
          return prev;
        }
        prev.el = next;
        prev.props = props;
        prev.child = this.reconcile(prev.child, this.invoke(prev, props));
        return prev;
      }
      if (prev) this.destroy(prev);
      const f: any = { kind: "fn", el: next, type, key, props, hooks: [], effects: new Map(), contexts: new Map(), mounted: true, renderer: this, child: null };
      f.child = this.reconcile(null, this.invoke(f, props));
      return f;
    }
    if (typeof type === "string") {
      const same = prev?.kind === "host" && prev.type === type && prev.key === key ? prev : null;
      if (prev && !same) this.destroy(prev);
      if (type === "KeyboardChatScrollView" && props.ref && typeof props.ref === "object") props.ref.current = scrollHandle;
      return { kind: "host", type, key, props, child: this.reconcile(same?.child ?? null, props.children), mounted: true };
    }
    return null;
  }
}

const collectHosts = (node: any, pred: (h: any) => boolean, out: any[] = []): any[] => {
  if (!node) return out;
  if (Array.isArray(node)) for (const n of node) collectHosts(n, pred, out);
  else {
    if (node.kind === "host" && pred(node)) out.push(node);
    if (node.child) collectHosts(node.child, pred, out);
  }
  return out;
};
const findHost = (node: any, pred: (h: any) => boolean) => collectHosts(node, pred)[0] ?? null;

const HookReact: any = {
  ...realReact,
  Children: {
    ...realReact.Children,
    toArray(children: any) {
      stats.toArrayCalls++;
      return realReact.Children.toArray(children);
    },
  },
  useState(init: any) {
    const f = currentFiber;
    const i = hookIdx++;
    if (!(i in f.hooks)) f.hooks[i] = typeof init === "function" ? init() : init;
    return [
      f.hooks[i],
      (next: any) => {
        if (!f.mounted) return;
        const val = typeof next === "function" ? next(f.hooks[i]) : next;
        if (!Object.is(val, f.hooks[i])) {
          f.hooks[i] = val;
          f.renderer.schedule(f);
        }
      },
    ];
  },
  useRef(init: any) {
    const f = currentFiber;
    const i = hookIdx++;
    if (!(i in f.hooks)) f.hooks[i] = { current: init };
    return f.hooks[i];
  },
  useMemo(factory: () => any, deps: readonly unknown[]) {
    const f = currentFiber;
    const i = hookIdx++;
    if (!f.hooks[i] || !depsEq(f.hooks[i].deps, deps)) f.hooks[i] = { value: factory(), deps };
    return f.hooks[i].value;
  },
  useCallback(cb: any, deps: readonly unknown[]) {
    return HookReact.useMemo(() => cb, deps);
  },
  useEffect(create: () => any, deps?: readonly unknown[]) {
    const f = currentFiber;
    const i = hookIdx++;
    const prev = f.effects.get(i);
    if (!prev || !deps || !depsEq(prev.deps, deps)) {
      const rec = { fiber: f, deps, create, cleanup: prev?.cleanup };
      f.effects.set(i, rec);
      f.renderer.effects.push(rec);
    }
  },
  useContext(ctx: any) {
    const val = readCtx(ctx);
    currentFiber?.contexts.set(ctx, val);
    return val;
  },
};

const LocaleCtx = realReact.createContext("zh-CN");
let currentLocaleLabel = "正在加入...";
const MockMessageView = realReact.memo((props: any) => {
  HookReact.useContext(LocaleCtx);
  stats.mvRenders++;
  HookReact.useEffect(() => {
    stats.mvMounts++;
    return () => {
      stats.mvUnmounts++;
    };
  }, []);
  return hostEl("MockMessageView", {
    msgKey: props.message.key,
    role: props.message.role,
    text: props.message.text,
    answer: props.answer,
    question: props.question,
    asking: props.asking,
    hasOnSend: props.onSend !== null,
    hasOnAgain: props.onAgain !== undefined,
    onAgain: props.onAgain,
    fresh: props.fresh,
  });
});
const MockAdding = (props: any) => {
  HookReact.useContext(LocaleCtx);
  return hostEl("MockAdding", { text: props.text, hint: props.hint ?? currentLocaleLabel });
};

const wrapJsx = (fn: (...a: any[]) => any) => (type: any, props: any, key?: any) => {
  if (type === MockMessageView || type === MockAdding) stats.rowElements++;
  return fn(type, props, key);
};

const testChat = {
  state: null as ChatState | null,
  text: "",
  loadEarlierCalls: 0,
  sent: [] as Array<{ text: string; files: any[] }>,
  onLoadEarlier: null as (() => void) | null,
};
const stableChatApi = {
  setText: (n: string) => (testChat.text = n),
  pickReply() {},
  submit() {},
  send: (text: string, files: any[] = []) => testChat.sent.push({ text, files }),
  pickModel() {},
  stop() {},
  reload() {},
  loadEarlier: () => {
    testChat.loadEarlierCalls++;
    testChat.onLoadEarlier?.();
  },
  removeQueued() {},
  resumeQueue() {},
};

(globalThis as any).__CT__ = {
  HookReact,
  jsx: { jsx: wrapJsx(realJsxRuntime.jsx), jsxs: wrapJsx(realJsxRuntime.jsxs), Fragment: realJsxRuntime.Fragment },
  LocaleCtx,
  MockMessageView,
  MockAdding,
  testChat,
  stableChatApi,
  stableTray: { canSend: true, state: { items: [] } },
  stableFiles: { items: [] },
  stableTopics: { topics: [], failed: false, reload: async () => true },
  onDismiss: () => keyboardDismissCalls++,
};

const MOBILE_SRC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const TS_URL = pathToFileURL(module.createRequire(import.meta.url).resolve("typescript")).href;

const loaderSource = `
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
const MOBILE_SRC = ${JSON.stringify(MOBILE_SRC)};
const ts = (await import(${JSON.stringify(TS_URL)})).default;
const STUBS = new Set(["Bones","Mark","Screen","Spread","theme","ui","topics","useChat","Icons","motion","Panes","screens/Home","screens/chat/AddFiles","screens/chat/AskPanel","screens/chat/ChatPlan","screens/chat/Composer","screens/chat/ModelPicker","screens/chat/Notices","screens/chat/MessageView","voice/useVoice"]);
const PKG = new Set(["react","react/jsx-runtime","react/jsx-dev-runtime","react-native","react-native-keyboard-controller","react-native-reanimated","react-native-safe-area-context"]);

export async function resolve(spec, ctx, next) {
  if (PKG.has(spec)) return { url: "ct:" + spec, shortCircuit: true };
  if (spec.startsWith(".") && ctx.parentURL?.startsWith("file:")) {
    const abs = path.resolve(path.dirname(fileURLToPath(ctx.parentURL)), spec);
    const rel = path.relative(MOBILE_SRC, abs).replace(/\\.(ts|tsx)$/, "");
    if (STUBS.has(rel)) return { url: "ct:stub:" + rel, shortCircuit: true };
    for (const ext of ["", ".ts", ".tsx"]) {
      if (fs.existsSync(abs + ext) && fs.statSync(abs + ext).isFile()) return { url: pathToFileURL(abs + ext).href, shortCircuit: true };
    }
  }
  return next(spec, ctx);
}
export async function load(url, ctx, next) {
  if (url === "ct:react") return { format: "module", shortCircuit: true, source: "const R=globalThis.__CT__.HookReact;export const {Children,Component,createContext,memo,useState,useRef,useMemo,useCallback,useEffect,useContext}=R;export default R;" };
  if (url === "ct:react/jsx-runtime" || url === "ct:react/jsx-dev-runtime") return { format: "module", shortCircuit: true, source: "const J=globalThis.__CT__.jsx;export const {jsx,jsxs,Fragment}=J;export const jsxDEV=J.jsx;" };
  if (url === "ct:react-native") return { format: "module", shortCircuit: true, source: "export const View='View',StyleSheet={create:x=>x,absoluteFill:{},hairlineWidth:1},Keyboard={dismiss:()=>globalThis.__CT__.onDismiss()};" };
  if (url === "ct:react-native-keyboard-controller") return { format: "module", shortCircuit: true, source: "export const KeyboardChatScrollView='KeyboardChatScrollView',KeyboardStickyView='KeyboardStickyView',useReanimatedKeyboardAnimation=()=>({height:{value:0}});" };
  if (url === "ct:react-native-reanimated") return { format: "module", shortCircuit: true, source: "const c=()=>({delay:c,duration:c,springify:c,stiffness:c,damping:c});export const FadeIn={duration:c},FadeOut={duration:c},FadeInDown={delay:c,duration:c,springify:c},useAnimatedStyle=()=>({});export default {View:'AnimatedView'};" };
  if (url === "ct:react-native-safe-area-context") return { format: "module", shortCircuit: true, source: "export const useSafeAreaInsets=()=>({top:44,bottom:24,left:0,right:0});" };
  if (url.startsWith("ct:stub:")) {
    const rel = url.slice(8);
    const map = {
      Bones: "export const Bones='Bones';",
      Mark: "export const Mark='Mark';",
      Screen: "export const BAR=44,TopBar='TopBar',Edge='Edge';",
      Spread: "export const SpreadButton='SpreadButton';",
      theme: "import {useContext} from 'react';const t={shell:'#fff',card:'#fff',ink:'#000',held:'#eee',cardShadow:'',floatShadow:''};export const useTheme=()=>{useContext(globalThis.__CT__.LocaleCtx);return t;};",
      ui: "export const Link='Link',Note='Note',Press='Press',Txt='Txt',styles={fill:{},column:{},center:{},round:{}}; ",
      topics: "export const useTopics=()=>globalThis.__CT__.stableTopics;",
      useChat: "export const useChat=()=>{const g=globalThis.__CT__;return {state:g.testChat.state,text:g.testChat.text,tray:g.stableTray,files:g.stableFiles,...g.stableChatApi};};",
      Icons: "export const Icon='Icon',Spinner='Spinner';",
      motion: "export const isReduced=()=>false;",
      Panes: "import {createContext} from 'react';export const PaneWidth=createContext(390);",
      "screens/Home": "export const WorkspaceTag='WorkspaceTag';",
      "screens/chat/AddFiles": "export const useAddFiles=()=>({left:null,inside:null,above:null});",
      "screens/chat/AskPanel": "export const QuestionPanel='QuestionPanel',questionInput=()=>null,useQuestions=q=>q?{choice:q.choices[0],index:0,count:q.choices.length,picked:new Set(),folded:false,fold(){},pick(){},submit(){}}:null;",
      "screens/chat/ChatPlan": "export const ChatPlan='ChatPlan',PlansFolded='PlansFolded',useChatPlans=()=>({open:null,waiting:[],show(){},leave(){}});",
      "screens/chat/Composer": "export const Composer='Composer';",
      "screens/chat/ModelPicker": "export const ModelPicker='ModelPicker';",
      "screens/chat/Notices": "export const Notices='Notices',Waiting='Waiting';",
      "screens/chat/MessageView": "export const MessageView=globalThis.__CT__.MockMessageView,Adding=globalThis.__CT__.MockAdding;",
      "voice/useVoice": "export const Dictating=({children})=>children;",
    };
    return { format: "module", shortCircuit: true, source: map[rel] };
  }
  if (url.startsWith("file:") && url.endsWith(".tsx")) {
    const fp = fileURLToPath(url);
    const out = ts.transpileModule(fs.readFileSync(fp, "utf8"), { fileName: fp, compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext, jsx: ts.JsxEmit.ReactJSX } });
    return { format: "module", shortCircuit: true, source: out.outputText };
  }
  return next(url, ctx);
}`;

module.register(`data:text/javascript;base64,${Buffer.from(loaderSource).toString("base64")}`);

const { ChatScreen, visibleLinesOf, latestQuestionIn } = (await import(
  pathToFileURL(path.join(MOBILE_SRC, "screens/chat/ChatScreen.tsx")).href
)) as any;
const { Thread } = (await import(pathToFileURL(path.join(MOBILE_SRC, "screens/chat/Thread.tsx")).href)) as any;
const { PaneWidth } = (await import("ct:stub:Panes" as any)) as any;

const CHOICE_BLOCK = '```zeno-choice\n{"question":"选哪个","options":[{"id":"A","label":"快"},{"id":"B","label":"稳"}]}\n```';
const makeMessages = (n: number, p = "m"): Message[] =>
  Array.from({ length: n }, (_, i) =>
    message(i % 2 === 0 ? "user" : "assistant", i % 2 === 0 ? `User ${p}${i}` : `Reply ${p}${i}`, { key: `${p}${i}`, at: 1_700_000_000_000 + i * 1000 }),
  );
const makeState = (messages: Message[], patch: Partial<ChatState> = {}): ChatState => ({
  messages, older: [], earlier: "none", title: "Test", domain: "all", loaded: true, run: null,
  broken: false, stopping: false, adding: [], queue: { items: [], paused: false, reason: "" },
  notice: null, detail: "", engine: null, picked: undefined, ...patch,
});
const refLines = (older: readonly Message[], messages: readonly Message[], run: Run | null, adding: readonly string[]) => {
  const shown = [...older, ...messages, ...(run ? [run.user, run.reply] : [])];
  const ans = answersOf(shown);
  return [
    ...shown.map((m, i) => ({
      key: m.key,
      message: m,
      answer: ans[i] ?? null,
      question: shown[i - 1]?.role === "user" ? shown[i - 1]! : null,
      last: i === shown.length - 1,
    })),
    ...adding.map((text, i) => ({ key: `adding${i}`, adding: text })),
  ];
};
const desk = {
  inbox: { data: null, failed: false, reload: async () => true, apply: () => {} },
  todos: {}, nav: { push() {}, back() {}, close() {}, replace() {} },
  canApprove: true, canSend: true, opened: new Set<string>(), markOpened() {},
};
const makeScrollHandle = () => {
  const calls = { scrollToEnd: [] as any[], scrollTo: [] as any[] };
  const rows = Array.from({ length: 30 }, (_, i) => ({ offsetTop: i * 100, offsetHeight: 100 }));
  return {
    scrollTop: 500, calls,
    scrollToEnd: (o: any) => calls.scrollToEnd.push(o),
    scrollTo: (o: any) => calls.scrollTo.push(o),
    getInnerViewRef: () => ({ children: rows }),
    getNativeScrollRef: () => ({ scrollTop: 500 }),
  };
};

test("visibleLinesOf and latestQuestionIn match full-history semantics across boundaries, archive, run, and steers", () => {
  const older = [
    message("user", "Archive Q0", { key: "p1.0" }),
    message("assistant", `Old choice\n\n${CHOICE_BLOCK}`, { key: "p1.1" }),
    message("user", "选 A：快", { key: "p1.2" }),
  ];
  const msgs = [
    message("assistant", "Reply after archive user", { key: "m0" }),
    message("assistant", `Mid choice\n\n${CHOICE_BLOCK}`, { key: "m1" }),
    message("report", "Subagent report", { key: "m2" }),
    message("event", "Task finished", { key: "m3" }),
    message("user", "选 B：稳", { key: "m4" }),
    message("assistant", "Final reply", { key: "m5" }),
  ];
  const run = newRun("r1", "Live user", 1_700_009_000_000);
  run.reply = { ...run.reply, text: "Live partial", added: [{ text: "delivered steer", at: 4 }] };
  const adding = ["pending steer 1", "pending steer 2"];

  const full = refLines(older, msgs, run, adding);
  for (let start = 0; start <= full.length; start++) {
    assert.deepEqual(visibleLinesOf(older, msgs, run, adding, start), full.slice(start), `start=${start}`);
  }
  const manyAdding = Array.from({ length: 30 }, (_, i) => `steer-${i}`);
  assert.deepEqual(visibleLinesOf([], msgs.slice(0, 2), null, manyAdding, 8), refLines([], msgs.slice(0, 2), null, manyAdding).slice(8));

  const qOld = [message("assistant", `From archive\n\n${CHOICE_BLOCK}`, { key: "p1.9" })];
  const reportOnly = [message("report", "r", { key: "m10" }), message("assistant", "plain", { key: "m11" })];
  assert.deepEqual(latestQuestionIn(qOld, reportOnly), latestQuestion([...qOld, ...reportOnly]));
  assert.equal(latestQuestionIn(qOld, [...reportOnly, message("user", "ok", { key: "m12" })]), null);
  assert.equal(latestQuestionIn(qOld, [message("assistant", `New\n\n${CHOICE_BLOCK}`, { key: "m13" })])?.key, "m13");
});

test("ChatScreen materializes only 24 rows on open/delta, 0 on typing, and propagates context into cached Adding", () => {
  scrollHandle = makeScrollHandle();
  const msgs = makeMessages(3000);
  msgs[2975] = message("user", "Hidden boundary question", { key: "m2975" });
  msgs[2976] = message("assistant", "First visible reply", { key: "m2976" });
  testChat.text = "";
  testChat.sent = [];
  testChat.state = makeState(msgs);
  const route = { kind: "chat" as const, id: "main" };
  const r = new MiniRenderer();
  const render = (locale = "zh-CN") =>
    realJsxRuntime.jsx(LocaleCtx, { value: locale, children: realJsxRuntime.jsx(ChatScreen, { route, desk, active: true, online: true }) });

  resetStats();
  r.mount(render("zh-CN"));
  let rows = collectHosts(r.root, (h) => h.type === "MockMessageView" || h.type === "MockAdding");
  assert.equal(rows.length, 24);
  assert.equal(stats.rowElements, 24);
  assert.equal(stats.toArrayCalls, 0);
  assert.equal(rows[0].props.question, "Hidden boundary question");
  rows[23].props.onAgain();
  assert.deepEqual(testChat.sent, [{ text: "User m2998", files: [] }]);

  // Typing: 0 row allocations and 0 MessageView re-renders.
  resetStats();
  testChat.text = "draft";
  r.update(render("zh-CN"));
  assert.equal(stats.rowElements, 0);
  assert.equal(stats.mvRenders, 0);

  // Streaming + pending steer: 24 row allocations; locale switch updates cached Adding without rebuilding rows.
  const run = newRun("run1", "Live ask", 1_700_099_000_000);
  testChat.state = makeState(msgs, { run, adding: ["mid-turn steer"] });
  resetStats();
  currentLocaleLabel = "正在加入...";
  r.update(render("zh-CN"));
  rows = collectHosts(r.root, (h) => h.type === "MockMessageView" || h.type === "MockAdding");
  assert.equal(rows.length, 24);
  assert.equal(rows[23].props.hint, "正在加入...");

  resetStats();
  currentLocaleLabel = "Adding...";
  r.update(render("en"));
  assert.equal(stats.rowElements, 0);
  assert.equal(findHost(r.root, (h) => h.type === "MockAdding")?.props.hint, "Adding...");

  // Streaming delta re-renders only the single reply MessageView.
  testChat.state = makeState(msgs, { run: { ...run, seq: 2, reply: { ...run.reply, text: "delta" } }, adding: ["mid-turn steer"] });
  resetStats();
  r.update(render("en"));
  assert.equal(stats.rowElements, 24);
  assert.equal(stats.mvRenders, 1);
  assert.equal(stats.mvUnmounts, 0);
  r.unmount();
});

test("pagination, archive prepend, and keepMoved preserve keys and mounted fibers", () => {
  scrollHandle = makeScrollHandle();
  const msgs = makeMessages(60);
  msgs[35] = message("assistant", `Earlier choice\n\n${CHOICE_BLOCK}`, { key: "m35" });
  msgs[36] = message("report", "Middle report", { key: "m36" });
  msgs[38] = message("user", "选 B：稳", { key: "m38" });
  testChat.text = "";
  testChat.loadEarlierCalls = 0;
  testChat.state = makeState(msgs, { earlier: "more" });
  const route = { kind: "chat" as const, id: "main" };
  const r = new MiniRenderer();
  const el = () => realJsxRuntime.jsx(ChatScreen, { route, desk, active: true, online: true });

  r.mount(el());
  assert.deepEqual(findHost(r.root, (h) => h.type === "KeyboardChatScrollView").props.maintainVisibleContentPosition, { minIndexForVisible: 1 });

  // Tap 1 (24 -> 48) and Tap 2 (48 -> 60): local hidden rows revealed without calling onEarlier; m35 gets answer "选 B：稳".
  resetStats();
  findHost(r.root, (h) => h.type === "Link").props.onPress();
  assert.equal(testChat.loadEarlierCalls, 0);
  assert.equal(stats.mvUnmounts, 0);
  assert.equal(stats.mvMounts, 24);
  let rows = collectHosts(r.root, (h) => h.type === "MockMessageView");
  assert.equal(rows.find((x) => x.props.msgKey === "m35")?.props.answer, "选 B：稳");

  findHost(r.root, (h) => h.type === "Link").props.onPress();
  assert.equal(collectHosts(r.root, (h) => h.type === "MockMessageView").length, 60);

  // Tap 3 (hidden === false): fetches archive page of 30 into state.older.
  const archive = makeMessages(30, "p1.");
  testChat.onLoadEarlier = () => {
    testChat.state = makeState(msgs, { older: archive, earlier: "none" });
    r.update(el());
  };
  resetStats();
  findHost(r.root, (h) => h.type === "Link").props.onPress();
  assert.equal(testChat.loadEarlierCalls, 1);
  assert.equal(stats.mvUnmounts, 0);
  assert.equal(stats.mvMounts, 30);
  assert.equal(findHost(r.root, (h) => h.type === "Link"), null);

  // keepMoved: shifting stored prefix into state.older unmounts nothing.
  resetStats();
  testChat.state = makeState(msgs.slice(10), { older: [...archive, ...msgs.slice(0, 10)], earlier: "none" });
  r.update(el());
  assert.equal(stats.mvUnmounts, 0);
  assert.equal(stats.mvMounts, 0);
  assert.equal(collectHosts(r.root, (h) => h.type === "MockMessageView").length, 90);
  r.unmount();
});

test("stay reading, follow new messages, jump, keyboard resize, KeepPlace, and session switch work", () => {
  const realRaf = globalThis.requestAnimationFrame;
  const rafs: Array<() => void> = [];
  (globalThis as any).requestAnimationFrame = (cb: () => void) => (rafs.push(cb), rafs.length);
  try {
    scrollHandle = makeScrollHandle();
    const msgs = makeMessages(40);
    testChat.text = "";
    testChat.state = makeState(msgs);
    let route = { kind: "chat" as const, id: "main" };
    let width = 390;
    const render = (active = true) =>
      realJsxRuntime.jsx(PaneWidth, { value: width, children: realJsxRuntime.jsx(ChatScreen, { route, desk, active, online: true }) });
    const r = new MiniRenderer();
    r.mount(render(true));
    const sv = () => findHost(r.root, (h) => h.type === "KeyboardChatScrollView");

    sv().props.onContentSizeChange();
    assert.equal(scrollHandle.calls.scrollToEnd.length, 1);

    // Drag up past NEAR_END: shows away button without rebuilding rows, suppresses auto scrollToEnd.
    sv().props.onScrollBeginDrag();
    sv().props.onScroll({ nativeEvent: { contentOffset: { y: 800 }, contentSize: { height: 2000 }, layoutMeasurement: { height: 600 } } });
    resetStats();
    sv().props.onScroll({ nativeEvent: { contentOffset: { y: 500 }, contentSize: { height: 2000 }, layoutMeasurement: { height: 600 } } });
    assert.equal(stats.rowElements, 0);
    assert.ok(findHost(r.root, (h) => h.type === "Icon" && h.props.name === "down"));
    sv().props.onScrollEndDrag();
    const before = scrollHandle.calls.scrollToEnd.length;
    sv().props.onContentSizeChange();
    assert.equal(scrollHandle.calls.scrollToEnd.length, before);

    // Width change triggers KeepPlace scrollTo restore.
    width = 720;
    r.update(render(true));
    while (rafs.length) rafs.shift()!();
    assert.equal(scrollHandle.calls.scrollTo.length, 1);

    // Composer / keyboard height resize updates paddingBottom with 0 row allocations.
    const sticky = collectHosts(r.root, (h) => h.type === "KeyboardStickyView" && typeof h.props.onLayout === "function")[0];
    resetStats();
    sticky.props.onLayout({ nativeEvent: { layout: { height: 140 } } });
    assert.equal(stats.rowElements, 0);
    assert.equal(sv().props.contentContainerStyle[2].paddingBottom, 154);

    // New run jumps to end; session switch resets Thread limit back to 24; inactive dismisses keyboard.
    testChat.state = makeState(msgs, { run: newRun("jump1", "Go", 1_700_100_000_000) });
    r.update(render(true));
    assert.ok(scrollHandle.calls.scrollToEnd.length > before);
    findHost(r.root, (h) => h.type === "Link").props.onPress();
    assert.equal(collectHosts(r.root, (h) => h.type === "MockMessageView").length, 42);
    route = { kind: "chat", id: "s_other" };
    testChat.state = makeState(makeMessages(40, "o"));
    r.update(render(true));
    assert.equal(collectHosts(r.root, (h) => h.type === "MockMessageView").length, 24);
    keyboardDismissCalls = 0;
    r.update(render(false));
    assert.equal(keyboardDismissCalls, 1);
    r.unmount();
  } finally {
    (globalThis as any).requestAnimationFrame = realRaf;
  }
});

test("Thread preserves existing children contract for SessionScreen and ChildScreen callers", () => {
  scrollHandle = makeScrollHandle();
  const r = new MiniRenderer();
  const items = Array.from({ length: 30 }, (_, i) => hostEl("TaskRow", { id: `t${i}` }, `t${i}`));
  const render = (jump?: string) =>
    realJsxRuntime.jsxs(Thread, {
      end: 90,
      jump,
      children: [items, false, hostEl("TaskRow", { id: "outgoing" }, "outgoing"), null, hostEl("TaskRow", { id: "files" }, "files")],
    });
  resetStats();
  r.mount(render(undefined));
  assert.equal(stats.toArrayCalls, 1);
  let visible = collectHosts(r.root, (h) => h.type === "TaskRow");
  assert.equal(visible.length, 24);
  assert.equal(visible[0].props.id, "t8");
  assert.equal(visible[23].props.id, "files");
  findHost(r.root, (h) => h.type === "Link").props.onPress();
  assert.equal(collectHosts(r.root, (h) => h.type === "TaskRow").length, 32);
  const before = scrollHandle.calls.scrollToEnd.length;
  r.update(render("1/1"));
  assert.equal(scrollHandle.calls.scrollToEnd.length, before + 1);
  r.unmount();
});
