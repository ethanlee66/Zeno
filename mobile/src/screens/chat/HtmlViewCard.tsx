import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Alert, ScrollView, StyleSheet, View, useColorScheme, useWindowDimensions } from "react-native";
import { ZenoHtmlView } from "../../../modules/zeno-link/src/ZenoHtmlView";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { loadHtmlView } from "../../api";
import { t } from "../../i18n";
import type { Step } from "../../logic/chat.ts";
import { buildMobileHtmlDocument, htmlQueriesOf, readableSource, type HtmlPage, type HtmlQuery } from "../../logic/htmlView.ts";
import { openLink } from "../../Rich";
import { Sheet } from "../../Sheet";
import { useTheme } from "../../theme";
import { Card, Link, Txt, styles } from "../../ui";

/** The last pages looked at; each may be megabytes. In memory only. */
const pages = new Map<string, HtmlPage>();
const MOST_PAGES = 6;
export const forgetHtmlPages = (): void => pages.clear();
function keep(key: string, page: HtmlPage): void {
  pages.delete(key);
  pages.set(key, page);
  for (const old of pages.keys()) {
    if (pages.size <= MOST_PAGES) break;
    pages.delete(old);
  }
}
const cacheKey = (q: HtmlQuery): string => [q.session, q.title, q.at, q.durationMs].join("|");

/** The page at full width; it is only built while the sheet is open. */
function FullPage({ page, height, onPickReply, onOpenLink }: {
  page: HtmlPage;
  height: number;
  onPickReply: (text: string) => void;
  onOpenLink: (url: string) => void;
}) {
  const c = useTheme();
  const scheme = useColorScheme() === "dark" ? "dark" : "light";
  const doc = useMemo(() => buildMobileHtmlDocument(page.html, scheme, c), [page, scheme, c]);
  return (
    <ZenoHtmlView
      document={doc}
      style={{ width: "100%", height }}
      onPickReply={(e) => onPickReply(e.nativeEvent.text)}
      onOpenLink={(e) => onOpenLink(e.nativeEvent.url)}
    />
  );
}

function HtmlViewCard({
  query,
  opens,
  onPickReply,
}: {
  query: HtmlQuery;
  /** Loads by itself. Every page is a browser of its own, so older ones wait for a tap. */
  opens: boolean;
  onPickReply?: (text: string) => void;
}) {
  const c = useTheme();
  const scheme = useColorScheme() === "dark" ? "dark" : "light";
  const { height: winHeight } = useWindowDimensions();
  const key = cacheKey(query);
  const [page, setPage] = useState<HtmlPage | null | undefined>(() => pages.get(key));
  const [wanted, setWanted] = useState(opens);
  const [height, setHeight] = useState<number | null>(null);
  const [showSource, setShowSource] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!wanted) return;
    const known = pages.get(key);
    if (known) {
      setPage(known);
      return;
    }
    let alive = true;
    setPage(undefined);
    void loadHtmlView(query).then((res) => {
      if (!alive) return;
      if (res) keep(key, res);
      setPage(res);
    });
    return () => {
      alive = false;
    };
  }, [key, wanted, attempt]);

  const inlineDoc = useMemo(
    () => (page ? buildMobileHtmlDocument(page.html, scheme, c, Math.round(winHeight * 0.72)) : ""),
    [page, scheme, c, winHeight],
  );
  const source = useMemo(() => (showSource && page ? readableSource(page.html) : ""), [showSource, page]);

  const confirmLink = (url: string) => {
    Alert.alert(t.chat.htmlOpenTitle, url, [
      { text: t.common.cancel, style: "cancel" },
      { text: t.chat.htmlOpen, onPress: () => openLink(url) },
    ]);
  };
  const pickReply = (text: string) => {
    if (!onPickReply) return;
    native.haptic("tick");
    onPickReply(text);
    setExpanded(false);
  };

  if (!wanted) {
    return (
      <Card>
        <View style={[styles.line, local.status]}>
          <Txt size="small" medium lines={1} style={styles.shrink}>
            {query.title}
          </Txt>
          <Link label={t.chat.htmlShow} onPress={() => setWanted(true)} />
        </View>
      </Card>
    );
  }
  if (page === undefined) {
    return (
      <Card>
        <View style={local.status}>
          <Txt size="small" tone="inkMuted">
            {t.chat.htmlLoading}
          </Txt>
        </View>
      </Card>
    );
  }
  if (page === null) {
    return (
      <Card>
        <View style={[styles.line, local.status]}>
          <Txt size="small" tone="inkMuted" style={styles.shrink}>
            {`${query.title} · ${t.chat.htmlFailed}`}
          </Txt>
          <Link label={t.common.retry} onPress={() => setAttempt((n) => n + 1)} />
        </View>
      </Card>
    );
  }

  const boxHeight = Math.max(100, Math.min(height ?? page.height, 1400));

  return (
    <>
      <Card>
        <View style={[styles.line, local.header, { borderBottomColor: c.line }]}>
          <Txt size="small" medium lines={1} style={styles.shrink}>
            {page.title || query.title}
          </Txt>
          <View style={[styles.line, local.tools]}>
            <Link
              label={showSource ? t.chat.htmlPage : t.chat.htmlSource}
              onPress={() => setShowSource((v) => !v)}
            />
            <Link label={t.chat.htmlExpand} onPress={() => setExpanded(true)} />
          </View>
        </View>
        {showSource ? (
          <ScrollView style={local.sourceBox} nestedScrollEnabled>
            <Txt size="small" mono tone="inkSoft" selectable>
              {source}
            </Txt>
          </ScrollView>
        ) : (
          <ZenoHtmlView
            document={inlineDoc}
            style={{ width: "100%", height: boxHeight }}
            onHeight={(e) => setHeight(e.nativeEvent.height)}
            onPickReply={(e) => pickReply(e.nativeEvent.text)}
            onOpenLink={(e) => confirmLink(e.nativeEvent.url)}
          />
        )}
      </Card>
      <Sheet open={expanded} onClose={() => setExpanded(false)} title={page.title || query.title} tall>
        <FullPage
          page={page}
          height={Math.max(420, Math.round(winHeight * 0.72))}
          onPickReply={pickReply}
          onOpenLink={confirmLink}
        />
      </Sheet>
    </>
  );
}

/** All inline HTML pages shown by the agent during one turn. */
export function HtmlViews({
  steps,
  session,
  isNewest,
  onPickReply,
}: {
  steps: readonly Step[];
  session: string;
  /** The owner has not answered this reply yet. */
  isNewest: boolean;
  onPickReply?: (text: string) => void;
}): ReactNode {
  const queries = useMemo(() => htmlQueriesOf(steps, session), [steps, session]);
  if (!queries.length) return null;
  return (
    <View style={styles.stack}>
      {queries.map((q, i) => (
        <HtmlViewCard key={q.id} query={q} opens={isNewest && i === queries.length - 1} onPickReply={onPickReply} />
      ))}
    </View>
  );
}

const local = StyleSheet.create({
  header: {
    paddingHorizontal: 12,
    paddingVertical: 8,
    borderBottomWidth: StyleSheet.hairlineWidth,
    gap: 8,
  },
  tools: { gap: 12 },
  status: { paddingHorizontal: 14, paddingVertical: 12, gap: 10 },
  sourceBox: { maxHeight: 320, padding: 12 },
});
