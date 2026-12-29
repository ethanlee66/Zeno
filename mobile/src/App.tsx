import { StatusBar } from "expo-status-bar";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { BackHandler, StyleSheet, View, useWindowDimensions } from "react-native";
import { GestureHandlerRootView } from "react-native-gesture-handler";
import { KeyboardProvider } from "react-native-keyboard-controller";
import Animated, { FadeIn, FadeOut, useAnimatedStyle, useSharedValue, withSpring } from "react-native-reanimated";
import { SafeAreaProvider } from "react-native-safe-area-context";
import native, { type Attention, type LinkState } from "../modules/zeno-link/src/ZenoLink";
import { useForeground, useInbox, useLock, type Inbox, type Lock } from "./hooks";
import { MAIN } from "./logic/chat.ts";
import { forgetDrafts } from "./logic/drafts.ts";
import type { TodoStore } from "./logic/todoStore.ts";
import { getLocale, setLocale, t } from "./i18n";
import { SETTLE } from "./motion";
import { Spread, spreadPage } from "./Spread";
import { STANDARD_COLOR } from "./logic/themeColors.ts";
import { isAccent, type Accent } from "./logic/tokens.ts";
import { routeKey, type Desk, type Nav, type Route } from "./nav";
import { Pane, Under, usePanes } from "./Panes";
import { CardScreen } from "./screens/CardScreen";
import { ChildScreen } from "./screens/session/ChildScreen";
import { ChatScreen } from "./screens/chat/ChatScreen";
import { forgetHtmlPages } from "./screens/chat/HtmlViewCard";
import { TopicsScreen } from "./screens/chat/TopicsScreen";
import { Home, type HomeTab } from "./screens/Home";
import { LockScreen } from "./screens/LockScreen";
import { Pairing } from "./screens/Pairing";
import { PermissionScreen } from "./screens/PermissionScreen";
import { SetupScreen } from "./screens/Setup";
import { TodoListScreen } from "./screens/todos/TodoListScreen";
import { TodoScreen } from "./screens/todos/TodoScreen";
import { StatusScreen } from "./screens/Status";
import { SheetHost } from "./Sheet";
import { AccentContext, LocaleContext, useTheme } from "./theme";
import { forgetTopics } from "./topics";
import { forgetChats, warmChat } from "./useChat";
import { forgetChildren } from "./useChild";
import { forgetTasks } from "./useTaskSession";
import { forgetEngines } from "./useEngines";
import { useTodoLoads, useTodoStore } from "./useTodos";
import { Txt, styles } from "./ui";

const WIDE = 640;
const LIST_WIDTH = 340;
const isPaired = (s: LinkState) => s.connection !== "off" && s.connection !== "revoked";

function routeOf(a: Attention): Route | null {
  switch (a.type) {
    case "chat_permission":
      return { kind: "permission", id: a.refId };
    case "chat_reply":
      return a.sessionId ? { kind: "chat", id: a.sessionId } : null;
    case "reminder_due":
      return { kind: "todo", id: a.refId, domain: a.domain };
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
    case "child":
      return <ChildScreen id={route.id} route={route} desk={desk} active={active} />;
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

interface MainProps {
  link: LinkState;
  todos: TodoStore;
  tab: HomeTab;
  onTab: (tab: HomeTab) => void;
  stack: Route[];
  setStack: (next: (s: Route[]) => Route[]) => void;
  opened: ReadonlySet<string>;
  markOpened: (key: string) => void;
}

/** What a paired phone shows. The data is read while the owner is still unlocking and stays through the next lock. */
function Paired({
  lock,
  onAccent,
  onLocale,
  ...main
}: MainProps & { lock: Lock; onAccent: (accent: Accent) => void; onLocale: (locale: string | null) => void }) {
  const { link, todos, tab, stack } = main;
  const { width } = useWindowDimensions();
  const top = stack.at(-1);
  const online = link.connection === "online";
  const listShown = width >= WIDE || !top;
  const inbox = useInbox(online, lock.open && listShown);
  const showsTodos = (listShown && tab === "todos") || top?.kind === "todo" || top?.kind === "todoList";
  useTodoLoads(todos, online, !lock.open || showsTodos);
  const accent = inbox.data?.accent ?? null;
  const locale = inbox.data?.locale ?? null;
  useEffect(() => {
    if (accent) onAccent(accent);
  }, [accent, onAccent]);
  useEffect(() => {
    if (locale) onLocale(locale);
  }, [locale, onLocale]);
  useEffect(() => {
    if (online) void warmChat(MAIN);
  }, [online]);
  if (!lock.open) return <LockScreen lock={lock} />;
  return (
    <Animated.View entering={FadeIn.duration(200)} style={styles.fill}>
      <SheetHost>
        <Main {...main} inbox={inbox} />
      </SheetHost>
    </Animated.View>
  );
}

/** The list and what is open. Both keep their place in the tree in either layout, so folding the phone loses nothing. */
function Main({ link, todos, tab, onTab, stack, setStack, opened, markOpened, inbox }: MainProps & { inbox: Inbox }) {
  const c = useTheme();
  const { width } = useWindowDimensions();
  const wide = width >= WIDE;
  const top = stack.at(-1);
  const [spreads, setSpreads] = useState(() => ({ talk: native.getSpread("talk"), todo: native.getSpread("todo") }));
  const page = spreadPage(stack, inbox.data);
  const full = page !== null && spreads[page];
  const listShown = !top || (wide && !full);
  const room = useMemo(() => {
    if (!wide || !page) return null;
    const set = (on: boolean) => {
      native.rememberSpread(page, on);
      setSpreads((s) => ({ ...s, [page]: on }));
    };
    return { on: full, set };
  }, [wide, page, full]);
  // The pane has its new width at once and slides to its new place, so its text is laid out only once.
  const edge = useSharedValue(full ? 0 : LIST_WIDTH);
  useEffect(() => {
    edge.value = withSpring(full ? 0 : LIST_WIDTH, SETTLE);
  }, [full, edge]);
  const beside = useAnimatedStyle(() => ({ transform: [{ translateX: edge.value }] }));
  const { panes, gone } = usePanes(stack);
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
  const canApprove = link.scopes.includes("approve");
  const canSend = link.scopes.includes("operate");
  const desk = useMemo<Desk>(
    () => ({ inbox, todos, nav, canApprove, canSend, opened, markOpened }),
    [inbox, todos, nav, canApprove, canSend, opened, markOpened],
  );
  const paneWidth = wide && !full ? width - LIST_WIDTH : width;
  const openFromList = (r: Route) =>
    setStack((s) => (s[0] && routeKey(s[0]) === routeKey(r) ? s.slice(0, 1) : [r]));
  return (
    <View style={[styles.fill, local.clip, { backgroundColor: c.shell }]}>
      <Under
        active={listShown}
        width={wide ? LIST_WIDTH : width}
        over={wide ? null : (panes[0]?.at ?? null)}
        dim={c.dim}
      >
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
        <View style={[local.empty, { left: LIST_WIDTH }]}>
          <Txt tone="inkMuted">{t.home.pick}</Txt>
        </View>
      )}
      {panes.map(({ route, open, at, over }) => (
        <Pane
          key={routeKey(route)}
          open={open}
          active={route === top}
          wide={wide}
          edge={edge}
          width={paneWidth}
          at={at}
          over={over}
          dim={c.dim}
          onBack={() => nav.close(route)}
          onGone={() => gone(routeKey(route))}
        >
          <Spread value={room}>
            <Shown route={route} desk={desk} link={link} active={route === top} />
          </Spread>
        </Pane>
      ))}
      {wide && (
        <Animated.View pointerEvents="none" style={[local.divider, { backgroundColor: c.line }, beside]} />
      )}
    </View>
  );
}

function Root({ onAccent, onLocale }: { onAccent: (accent: Accent) => void; onLocale: (locale: string | null) => void }) {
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
      forgetChats();
      forgetTasks();
      forgetTopics();
      forgetChildren();
      forgetHtmlPages();
      forgetEngines();
      forgetDrafts();
      if (!now) onLocale(null);
    }
    setLink(next);
  }, [todos, onLocale]);
  useEffect(() => {
    const sub = native.addListener("state", follow);
    // It may have changed between the first render and the subscription.
    follow(native.getState());
    return () => sub.remove();
  }, [follow]);
  const markOpened = useCallback(
    (key: string) => setOpened((s) => (s.has(key) ? s : new Set(s).add(key))),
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
  if (paired) {
    screen = (
      <Paired
        lock={lock}
        onAccent={onAccent}
        onLocale={onLocale}
        link={link}
        todos={todos}
        tab={tab}
        onTab={setTab}
        stack={stack}
        setStack={setStack}
        opened={opened}
        markOpened={markOpened}
      />
    );
  } else if (lock.open) {
    screen = <Pairing revoked={link.connection === "revoked"} onPaired={follow} />;
  } else {
    screen = <LockScreen lock={lock} />;
  }

  return (
    <View style={[styles.fill, { backgroundColor: c.shell }]}>
      <StatusBar style="auto" />
      {screen}
      {lock.covered && (
        <Animated.View exiting={FadeOut.duration(140)} style={[StyleSheet.absoluteFill, { backgroundColor: c.shell }]} />
      )}
    </View>
  );
}

export function App(): ReactNode {
  const [accent, setAccent] = useState<Accent>(() => {
    const last = native.getAccent();
    return isAccent(last) ? last : STANDARD_COLOR;
  });
  const [locale, setLocaleState] = useState<string>(() => getLocale());
  const follow = useCallback((next: Accent) => {
    native.rememberAccent(next);
    setAccent(next);
  }, []);
  const followLocale = useCallback((next: string | null) => {
    setLocale(next);
    setLocaleState(getLocale());
  }, []);
  return (
    <GestureHandlerRootView style={styles.fill}>
      <SafeAreaProvider>
        <KeyboardProvider>
          <LocaleContext value={locale}>
            <AccentContext value={accent}>
              <Root onAccent={follow} onLocale={followLocale} />
            </AccentContext>
          </LocaleContext>
        </KeyboardProvider>
      </SafeAreaProvider>
    </GestureHandlerRootView>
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
  divider: { position: "absolute", left: 0, top: 0, bottom: 0, width: StyleSheet.hairlineWidth },
});
