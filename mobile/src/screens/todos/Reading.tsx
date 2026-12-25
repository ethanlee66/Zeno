import { useEffect, useMemo, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { loadSource } from "../../api";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { isLong } from "../../logic/model.ts";
import { stamp } from "../../logic/time.ts";
import { siteOf } from "../../logic/inline.ts";
import { details, plain } from "../../logic/todoText.ts";
import { sourceId, type Source, type Todo } from "../../logic/todos.ts";
import { moment } from "../../logic/todoTime.ts";
import { animateLayout } from "../../motion";
import { Fold, openLink } from "../../Rich";
import { useTheme } from "../../theme";
import { Press, Section, Txt, styles } from "../../ui";
import { Rich } from "./parts";

function Links({ links }: { links: { label: string; url: string }[] }) {
  const c = useTheme();
  return (
    <Section label={t.todos.links}>
      {links.map(({ label, url }) => (
        <Press key={url} onPress={() => openLink(url)} label={`${label}, ${siteOf(url)}`}>
          <View style={[styles.line, local.link]}>
            <Txt lines={1} tone="brandInk" medium style={local.label}>
              {label}
            </Txt>
            <Txt size="small" tone="inkMuted" lines={1} style={styles.shrink}>
              {siteOf(url)}
            </Txt>
            <Icon name="out" size={16} color={c.inkMuted} />
          </View>
        </Press>
      ))}
    </Section>
  );
}

/** The message the to-do was made from, when the computer still has it. */
function Original({ source }: { source: Source }) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const at = moment(source.at);
  const from = [source.mine ? t.todos.me : source.sender, source.chat].filter(Boolean);
  const meta = [...new Set(from), at === null ? "" : stamp(at)].filter(Boolean).join(" · ");
  return (
    <Section label={t.todos.message}>
      <View style={[local.quote, { borderLeftColor: c.strong }]}>
        {meta !== "" && (
          <Txt size="small" tone="inkMuted">
            {meta}
          </Txt>
        )}
        <Fold
          closed={isLong(source.text) && !open}
          onOpen={() => {
            animateLayout();
            setOpen(true);
          }}
        >
          <Txt tone="inkSoft" selectable>
            {source.text}
          </Txt>
        </Fold>
      </View>
    </Section>
  );
}

function useSource(todo: Todo): Source | null {
  const [source, setSource] = useState<Source | null>(null);
  const id = sourceId(todo);
  const { domain } = todo;
  useEffect(() => {
    if (!id) return;
    let current = true;
    void loadSource(domain, id).then((s) => {
      if (current && s) setSource(s);
    });
    return () => {
      current = false;
    };
  }, [domain, id]);
  return source;
}

/** Everything there is to read about a to-do besides its title. */
export function Reading({ todo, hasTask }: { todo: Todo; hasTask: boolean }): ReactNode {
  const parts = useMemo(() => details(todo.details, hasTask), [todo.details, hasTask]);
  const source = useSource(todo);
  return (
    <>
      {parts.links.length > 0 && <Links links={parts.links} />}
      {parts.entries.length > 0 && (
        <Section label={t.todos.background}>
          <View style={local.entries}>
            {parts.entries.map((e, i) => (
              <View key={i}>
                {e.time !== "" && (
                  <Txt size="small" tone={e.strong ? "brandInk" : "inkMuted"} style={styles.digits}>
                    {e.time}
                  </Txt>
                )}
                <Rich text={e.text} soft={!e.strong} />
              </View>
            ))}
          </View>
        </Section>
      )}
      {source && <Original source={source} />}
      {!source && parts.sources.length > 0 && (
        <Section label={t.todos.source}>
          <Txt tone="inkSoft">{parts.sources.map(plain).join("\n")}</Txt>
        </Section>
      )}
    </>
  );
}

const local = StyleSheet.create({
  link: { minHeight: 44, gap: 10 },
  label: { flexShrink: 1 },
  entries: { gap: 10 },
  quote: { borderLeftWidth: 3, paddingLeft: 14, gap: 4 },
});
