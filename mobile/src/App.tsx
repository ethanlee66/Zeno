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
import { defaultHomeTarget, failureKey, failureStamp, isLoneFailure } from "./logic/home.ts";
import { findCard, listPaneWidth } from "./logic/model.ts";
import { defaultTodoTarget, type TodoSegment } from "./logic/todos.ts";
import { defaultTopicTarget, isAskRoute, type AskRoute } from "./logic/topics.ts";
import type { TodoStore } from "./logic/todoStore.ts";
import { getLocale, setLocale, t } from "./i18n";
import { Mark } from "./Mark";
import { SETTLE } from "./motion";
import { Spread, spreadPage } from "./Spread";
import { routeKey, type Desk, type Nav, type Route } from "./nav";
import { Pane, Under, usePanes } from "./Panes";
import { CardScreen } from "./screens/CardScreen";
import { ChildScreen } from "./screens/session/ChildScreen";
import { ChatScreen } from "./screens/chat/ChatScreen";
import { forgetHtmlPages } from "./screens/chat/HtmlViewCard";
import { Home, type HomeTab } from "./screens/Home";
import { TaskHistoryScreen } from "./screens/home/TaskHistoryScreen";
import { LockScreen } from "./screens/LockScreen";
import { Pairing } from "./screens/Pairing";
import { PermissionScreen } from "./screens/PermissionScreen";
import { SetupScreen } from "./screens/Setup";
import { TodoListScreen } from "./screens/todos/TodoListScreen";
import { TodoScreen } from "./screens/todos/TodoScreen";
import { useOnly } from "./screens/todos/WorkspaceFilter";
import { StatusScreen } from "./screens/Status";
import { SheetHost } from "./Sheet";
import { LocaleContext, LogoContext, useTheme } from "./theme";
import { forgetTopics, syncTopics, useSeenTopics } from "./topics";
import { forgetChats, warmChat } from "./useChat";
import { forgetChildren } from "./useChild";
import { forgetTasks } from "./useTaskSession";
import { forgetEngines } from "./useEngines";
import { useTodoLoads, useTodoState, useTodoStore } from "./useTodos";
import { Button, Txt, styles } from "./ui";

const WIDE = 640;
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
    case "todo":
      return <TodoScreen route={route} desk={desk} active={active} />;
    case "todoList":
      return <TodoListScreen route={route} desk={desk} active={active} />;
    case "taskHistory":
      return <TaskHistoryScreen desk={desk} />;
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
  todoSegment: TodoSegment;
  onTodoSegment: (segment: TodoSegment) => void;
  lastChatRoute: AskRoute;
  onLastChatRoute: (route: AskRoute) => void;
  stack: Route[];
  setStack: (next: (s: Route[]) => Route[]) => void;
  externalNavSeq: number;
  opened: ReadonlySet<string>;
  markOpened: (key: string) => void;
}

/** What a paired phone shows. The data is read while the owner is still unlocking and stays through the next lock. */
function Paired({
  lock,
  onLogo,
  onLocale,
  ...main
}: MainProps & { lock: Lock; onLogo: (logo: string) => void; onLocale: (locale: string | null) => void }) {
  const { link, todos, tab, stack } = main;
  const { width } = useWindowDimensions();
  const top = stack.at(-1);
  const online = link.connection === "online";
  const listShown = width >= WIDE || !top;
  const inbox = useInbox(online, lock.open && listShown);
  // Both tabs count them.
  const needsTodos = listShown || top?.kind === "todo" || top?.kind === "todoList";
  useTodoLoads(todos, online, !lock.open || needsTodos);
  const logo = inbox.data?.logo ?? null;
  const locale = inbox.data?.locale ?? null;
  const inboxTopics = inbox.data?.topics;
  useEffect(() => {
    if (logo) onLogo(logo);
  }, [logo, onLogo]);
  useEffect(() => {
    if (locale) onLocale(locale);
  }, [locale, onLocale]);
  useEffect(() => {
    if (inboxTopics) syncTopics(inboxTopics);
  }, [inboxTopics]);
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
function Main({
  link,
  todos,
  tab,
  onTab,
  todoSegment,
  onTodoSegment,
  lastChatRoute,
  onLastChatRoute,
  stack,
  setStack,
  externalNavSeq,
  opened,
  markOpened,
  inbox,
}: MainProps & { inbox: Inbox }) {
  const c = useTheme();
  const { width } = useWindowDimensions();
  const wide = width >= WIDE;
  const listWidth = wide ? listPaneWidth(width) : width;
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
  const edge = useSharedValue(full ? 0 : listWidth);
  useEffect(() => {
    edge.value = withSpring(full ? 0 : listWidth, SETTLE);
  }, [full, listWidth, edge]);
  const beside = useAnimatedStyle(() => ({ transform: [{ translateX: edge.value }] }));
  const { panes, gone } = usePanes(stack);

  // Tracks whether the single open detail pane was auto-selected in split view so folding back returns to the list
  // without discarding screens the owner explicitly opened (or tapped from a notification).
  const autoKey = useRef<string | null>(null);
  const userDismissed = useRef(false);
  const wasWide = useRef(wide);
  const stackRef = useRef(stack);
  stackRef.current = stack;
  const isAutoOpen = () => {
    const only = stackRef.current.length === 1 ? stackRef.current[0] : undefined;
    return autoKey.current !== null && only !== undefined && routeKey(only) === autoKey.current;
  };

  useEffect(() => {
    autoKey.current = null;
    userDismissed.current = false;
  }, [externalNavSeq]);

  const todoState = useTodoState(todos);
  const todoOnly = useOnly(todos, inbox.data?.workspaces);
  const seenTopics = useSeenTopics();
  const topics = seenTopics ?? inbox.data?.topics ?? null;
  const defaultRoute = useMemo<Route | null>(() => {
    if (!wide) return null;
    if (tab === "chat") return defaultTopicTarget(lastChatRoute, topics);
    if (tab === "waiting") {
      // Without the to-dos, something less urgent would open and stay.
      if (!inbox.data || (!todoState.data && !todoState.failed)) return null;
      return defaultHomeTarget({ inbox: inbox.data, todos: todoState.data, dismissed: todoState.dismissed }, Date.now());
    }
    return todoState.data
      ? defaultTodoTarget(todoState.data, todoSegment, todoOnly, Date.now(), todoState.dismissed)
      : null;
  }, [wide, tab, lastChatRoute, topics, inbox.data, todoState.data, todoState.failed, todoSegment, todoOnly, todoState.dismissed]);

  useEffect(() => {
    if (wasWide.current && !wide && isAutoOpen()) {
      autoKey.current = null;
      setStack(() => []);
    }
    if (!wasWide.current && wide) {
      userDismissed.current = false;
    }
    wasWide.current = wide;
  }, [wide, setStack]);

  // A to-do of another workspace must not stay beside the list: its buttons would change something the list does not show.
  const lastOnly = useRef(todoOnly);
  useEffect(() => {
    if (lastOnly.current === todoOnly) return;
    lastOnly.current = todoOnly;
    if (!wide || tab !== "todos") return;
    userDismissed.current = false;
    const root = stackRef.current[0];
    if (root?.kind === "todo" && todoOnly !== null && root.domain !== todoOnly) {
      autoKey.current = null;
      setStack(() => []);
    }
  }, [todoOnly, wide, tab, setStack]);

  useEffect(() => {
    if (!wide || stack.length > 0 || userDismissed.current || !defaultRoute) return;
    autoKey.current = routeKey(defaultRoute);
    setStack(() => [defaultRoute]);
  }, [wide, stack.length, defaultRoute, setStack]);

  // A failed task without a to-do waits until the owner has opened it. What opened by itself was not chosen.
  useEffect(() => {
    const data = inbox.data;
    if (!data) return;
    for (const r of stack) {
      if (r.kind !== "card" || routeKey(r) === autoKey.current) continue;
      const card = findCard(data, r.id);
      if (card && isLoneFailure(card, Date.now())) todos.putAside(failureKey(card), failureStamp(card));
    }
  }, [stack, inbox.data, todos]);

  const nav = useMemo<Nav>(() => {
    const has = (s: Route[], r: Route) => s.some((x) => routeKey(x) === routeKey(r));
    // An unchanged stack stays the same array.
    const without = (s: Route[], r: Route) => (has(s, r) ? s.filter((x) => routeKey(x) !== routeKey(r)) : s);
    return {
      push: (r) => {
        autoKey.current = null;
        userDismissed.current = false;
        setStack((s) => {
          const at = s.findIndex((x) => routeKey(x) === routeKey(r));
          return at < 0 ? [...s, r] : s.slice(0, at + 1);
        });
      },
      back: () => {
        if (stackRef.current.length <= 1) {
          autoKey.current = null;
          userDismissed.current = true;
        }
        setStack((s) => s.slice(0, -1));
      },
      close: (r) => {
        const next = without(stackRef.current, r);
        if (next.length === 0) {
          autoKey.current = null;
          userDismissed.current = true;
        }
        setStack((s) => without(s, r));
      },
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
  const paneWidth = wide && !full ? width - listWidth : width;
  const openFromList = (r: Route) => {
    autoKey.current = null;
    userDismissed.current = false;
    if (tab === "chat" && isAskRoute(r)) onLastChatRoute(r);
    setStack((s) => (s[0] && routeKey(s[0]) === routeKey(r) ? s.slice(0, 1) : [r]));
  };
  const handleTab = (next: HomeTab) => {
    if (next === tab) return;
    userDismissed.current = false;
    if (wide) {
      const root = stackRef.current[0];
      if (isAutoOpen() || (next === "chat" && !isAskRoute(root))) {
        autoKey.current = null;
        setStack(() => []);
      } else if (next === "chat" && isAskRoute(root)) {
        onLastChatRoute(root);
      }
    }
    onTab(next);
  };
  const handleTodoSegment = (next: TodoSegment) => {
    if (next === todoSegment) return;
    userDismissed.current = false;
    if (wide && isAutoOpen()) {
      autoKey.current = null;
      setStack(() => []);
    }
    onTodoSegment(next);
  };
  return (
    <View style={[styles.fill, local.clip, { backgroundColor: c.shell }]}>
      <Under
        active={listShown}
        width={listWidth}
        over={wide ? null : (panes[0]?.at ?? null)}
        dim={c.dim}
      >
        <Home
          desk={desk}
          link={link}
          tab={tab}
          onTab={handleTab}
          todoSegment={todoSegment}
          onTodoSegment={handleTodoSegment}
          covered={!listShown}
          selected={wide && stack[0] ? routeKey(stack[0]) : null}
          onOpen={openFromList}
        />
      </Under>
      {wide && !top && (
        <View style={[local.empty, { left: listWidth }]}>
          <Mark size={72} happy />
          <Txt tone="inkMuted" style={styles.centerText}>
            {defaultRoute ? t.home.pick : t.home.emptyDetail}
          </Txt>
          <Button
            compact
            kind="soft"
            label={t.chat.title}
            onPress={() => {
              onTab("chat");
              onLastChatRoute({ kind: "chat", id: MAIN });
              openFromList({ kind: "chat", id: MAIN });
            }}
          />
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

function Root({ onLogo, onLocale }: { onLogo: (logo: string) => void; onLocale: (locale: string | null) => void }) {
  const c = useTheme();
  const lock = useLock();
  const [link, setLink] = useState<LinkState>(() => native.getState());
  const paired = isPaired(link);
  // Kept above the lock: what was open and read is there again after unlocking.
  const [stack, setStack] = useState<Route[]>([]);
  const [externalNavSeq, setExternalNavSeq] = useState(0);
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const [tab, setTab] = useState<HomeTab>("waiting");
  const [todoSegment, setTodoSegment] = useState<TodoSegment>("open");
  const [lastChatRoute, setLastChatRoute] = useState<AskRoute>({ kind: "chat", id: MAIN });
  const todos = useTodoStore();
  const wasPaired = useRef(paired);
  const follow = useCallback((next: LinkState) => {
    const now = isPaired(next);
    if (now !== wasPaired.current) {
      wasPaired.current = now;
      setStack(now ? [{ kind: "setup" }] : []);
      setExternalNavSeq((n) => n + 1);
      setOpened(new Set());
      setTab("waiting");
      setTodoSegment("open");
      setLastChatRoute({ kind: "chat", id: MAIN });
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
    setExternalNavSeq((n) => n + 1);
    if (route && isAskRoute(route)) {
      setTab("chat");
      setLastChatRoute(route);
    }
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
        onLogo={onLogo}
        onLocale={onLocale}
        link={link}
        todos={todos}
        tab={tab}
        onTab={setTab}
        todoSegment={todoSegment}
        onTodoSegment={setTodoSegment}
        lastChatRoute={lastChatRoute}
        onLastChatRoute={setLastChatRoute}
        stack={stack}
        setStack={setStack}
        externalNavSeq={externalNavSeq}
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
  const [logo, setLogo] = useState<string | null>(() => native.getLogo());
  const [locale, setLocaleState] = useState<string>(() => getLocale());
  const follow = useCallback((next: string) => {
    native.rememberLogo(next);
    setLogo(next);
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
            <LogoContext value={logo}>
              <Root onLogo={follow} onLocale={followLocale} />
            </LogoContext>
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
    padding: 32,
    gap: 16,
  },
  divider: { position: "absolute", left: 0, top: 0, bottom: 0, width: StyleSheet.hairlineWidth },
});
