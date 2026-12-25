import { StatusBar } from "expo-status-bar";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { BackHandler, StyleSheet, View, useWindowDimensions } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import native, { type Attention, type LinkState } from "../modules/zeno-link/src/ZenoLink";
import { useForeground, useInbox, useLock } from "./hooks";
import type { TodoStore } from "./logic/todoStore.ts";
import { t } from "./i18n";
import { isAccent, type Accent } from "./logic/tokens.ts";
import { routeKey, type Desk, type Nav, type Route } from "./nav";
import { Pane, Under, usePanes } from "./Panes";
import { CardScreen } from "./screens/CardScreen";
import { ChatScreen } from "./screens/chat/ChatScreen";
import { TopicsScreen } from "./screens/chat/TopicsScreen";
import { GroupScreen } from "./screens/GroupScreen";
import { Home, type HomeTab } from "./screens/Home";
import { LockScreen } from "./screens/LockScreen";
import { Pairing } from "./screens/Pairing";
import { PermissionScreen } from "./screens/PermissionScreen";
import { SetupScreen } from "./screens/Setup";
import { TodoListScreen } from "./screens/todos/TodoListScreen";
import { TodoScreen } from "./screens/todos/TodoScreen";
import { StatusScreen } from "./screens/Status";
import { AccentContext, useTheme } from "./theme";
import { useTodoLoads, useTodoStore } from "./useTodos";
import { Txt, styles } from "./ui";

const WIDE = 640;
const LIST_WIDTH = 340;
const isPaired = (s: LinkState) => s.connection !== "off" && s.connection !== "revoked";

function routeOf(a: Attention): Route | null {
  switch (a.type) {
    case "chat_permission":
      return { kind: "permission", id: a.refId };
    case "task_group_done":
      return { kind: "group", id: a.refId };
    case "chat_reply":
      return a.sessionId ? { kind: "chat", id: a.sessionId } : null;
    case "reminder_due":
      return { kind: "todo", id: a.refId, domain: a.domain };
    case "session_proposal":
    case "auto_waiting":
    case "session_finished":
      return { kind: "card", id: a.refId };
    default:
      return null;
  }
}

function Shown({ route, desk, link, active }: { route: Route; desk: Desk; link: LinkState; active: boolean }) {
  switch (route.kind) {
    case "card":
      return <CardScreen route={route} desk={desk} active={active} />;
    case "group":
      return <GroupScreen route={route} desk={desk} />;
    case "permission":
      return <PermissionScreen route={route} desk={desk} />;
    case "chat":
      return <ChatScreen route={route} desk={desk} active={active} online={link.connection === "online"} />;
    case "topics":
      return <TopicsScreen desk={desk} active={active} />;
    case "todo":
      return <TodoScreen route={route} desk={desk} active={active} />;
    case "todoList":
      return <TodoListScreen route={route} desk={desk} active={active} />;
    case "status":
      return <StatusScreen link={link} onBack={desk.nav.back} />;
    case "setup":
      return <SetupScreen onDone={desk.nav.back} />;
  }
}

/** The list and what is open. Both keep their place in the tree in either layout, so folding the phone loses nothing. */
function Main({
  link,
  todos,
  tab,
  onTab,
  stack,
  setStack,
  opened,
  markOpened,
  onAccent,
}: {
  link: LinkState;
  todos: TodoStore;
  tab: HomeTab;
  onTab: (tab: HomeTab) => void;
  stack: Route[];
  setStack: (next: (s: Route[]) => Route[]) => void;
  opened: ReadonlySet<string>;
  markOpened: (version: string) => void;
  onAccent: (accent: Accent) => void;
}) {
  const c = useTheme();
  const { width } = useWindowDimensions();
  const wide = width >= WIDE;
  const top = stack.at(-1);
  const listShown = wide || !top;
  const { panes, gone } = usePanes(stack);
  const inbox = useInbox(link.connection === "online", listShown);
  const showsTodos = (listShown && tab === "todos") || top?.kind === "todo" || top?.kind === "todoList";
  useTodoLoads(todos, link.connection === "online", showsTodos);
  const accent = inbox.data?.accent ?? null;
  useEffect(() => {
    if (accent) onAccent(accent);
  }, [accent, onAccent]);
  const nav = useMemo<Nav>(() => {
    const has = (s: Route[], r: Route) => s.some((x) => routeKey(x) === routeKey(r));
    // An unchanged stack stays the same array.
    const without = (s: Route[], r: Route) => (has(s, r) ? s.filter((x) => routeKey(x) !== routeKey(r)) : s);
    return {
      push: (r) =>
        setStack((s) => {
          const at = s.findIndex((x) => routeKey(x) === routeKey(r));
          return at < 0 ? [...s, r] : s.slice(0, at + 1);
        }),
      back: () => setStack((s) => s.slice(0, -1)),
      close: (r) => setStack((s) => without(s, r)),
      replace: (from, to) => setStack((s) => s.map((x) => (routeKey(x) === routeKey(from) ? to : x))),
    };
  }, [setStack]);
  const hasOpen = stack.length > 0;
  useEffect(() => {
    if (!hasOpen) return;
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      nav.back();
      return true;
    });
    return () => sub.remove();
  }, [hasOpen, nav]);
  const desk: Desk = {
    inbox,
    todos,
    nav,
    canApprove: link.scopes.includes("approve"),
    canSend: link.scopes.includes("operate"),
    opened,
    markOpened,
  };
  const left = wide ? LIST_WIDTH : 0;
  const openFromList = (r: Route) =>
    setStack((s) => (s[0] && routeKey(s[0]) === routeKey(r) ? s.slice(0, 1) : [r]));
  return (
    <View style={[styles.fill, local.clip, { backgroundColor: c.shell }]}>
      <Under covered={!listShown} active={listShown} width={wide ? LIST_WIDTH : width}>
        <Home
          desk={desk}
          link={link}
          tab={tab}
          onTab={onTab}
          covered={!listShown}
          selected={wide && stack[0] ? routeKey(stack[0]) : null}
          onOpen={openFromList}
        />
      </Under>
      {wide && !top && (
        <View style={[local.empty, { left }]}>
          <Txt tone="inkMuted">{t.home.pick}</Txt>
        </View>
      )}
      {panes.map(({ route, open }) => (
        <Pane
          key={routeKey(route)}
          open={open}
          active={route === top}
          wide={wide}
          left={left}
          width={width - left}
          onGone={() => gone(routeKey(route))}
        >
          <Shown route={route} desk={desk} link={link} active={route === top} />
        </Pane>
      ))}
      {wide && (
        <View pointerEvents="none" style={[local.divider, { left: LIST_WIDTH, backgroundColor: c.line }]} />
      )}
    </View>
  );
}

function Root({ onAccent }: { onAccent: (accent: Accent) => void }) {
  const c = useTheme();
  const lock = useLock();
  const [link, setLink] = useState<LinkState>(() => native.getState());
  const paired = isPaired(link);
  // Kept above the lock: what was open and read is there again after unlocking.
  const [stack, setStack] = useState<Route[]>([]);
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const [tab, setTab] = useState<HomeTab>("waiting");
  const todos = useTodoStore();
  const wasPaired = useRef(paired);
  const follow = useCallback((next: LinkState) => {
    const now = isPaired(next);
    if (now !== wasPaired.current) {
      wasPaired.current = now;
      setStack(now ? [{ kind: "setup" }] : []);
      setOpened(new Set());
      setTab("waiting");
      todos.reset();
    }
    setLink(next);
  }, [todos]);
  useEffect(() => {
    const sub = native.addListener("state", follow);
    // It may have changed between the first render and the subscription.
    follow(native.getState());
    return () => sub.remove();
  }, [follow]);
  const markOpened = useCallback(
    (version: string) => setOpened((s) => (s.has(version) ? s : new Set(s).add(version))),
    [],
  );

  const ready = lock.open && paired;
  /** The tapped notification waits in native code until the app is unlocked. */
  const openTapped = useCallback(() => {
    if (!ready) return;
    const tapped = native.takeOpenedAttention();
    if (!tapped) return;
    const route = routeOf(tapped);
    setStack(route ? [route] : []);
  }, [ready]);
  useEffect(() => {
    openTapped();
    const sub = native.addListener("opened", openTapped);
    return () => sub.remove();
  }, [openTapped]);
  useForeground(openTapped);

  let screen: ReactNode;
  if (!lock.open) {
    screen = <LockScreen lock={lock} />;
  } else if (!paired) {
    screen = <Pairing revoked={link.connection === "revoked"} onPaired={follow} />;
  } else {
    screen = (
      <Main
        link={link}
        todos={todos}
        tab={tab}
        onTab={setTab}
        stack={stack}
        setStack={setStack}
        opened={opened}
        markOpened={markOpened}
        onAccent={onAccent}
      />
    );
  }

  return (
    <View style={[styles.fill, { backgroundColor: c.shell }]}>
      <StatusBar style="auto" />
      {screen}
      {lock.covered && <View style={[StyleSheet.absoluteFill, { backgroundColor: c.shell }]} />}
    </View>
  );
}

export function App(): ReactNode {
  const [accent, setAccent] = useState<Accent>(() => {
    const last = native.getAccent();
    return isAccent(last) ? last : "vermilion";
  });
  const follow = useCallback((next: Accent) => {
    native.rememberAccent(next);
    setAccent(next);
  }, []);
  return (
    <SafeAreaProvider>
      <AccentContext value={accent}>
        <Root onAccent={follow} />
      </AccentContext>
    </SafeAreaProvider>
  );
}

const local = StyleSheet.create({
  clip: { overflow: "hidden" },
  empty: {
    position: "absolute",
    top: 0,
    bottom: 0,
    right: 0,
    alignItems: "center",
    justifyContent: "center",
  },
  divider: { position: "absolute", top: 0, bottom: 0, width: StyleSheet.hairlineWidth },
});
