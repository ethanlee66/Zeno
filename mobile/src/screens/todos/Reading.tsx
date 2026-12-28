import { useEffect, useMemo, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { loadSource } from "../../api";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { isLong } from "../../logic/model.ts";
import { stamp } from "../../logic/time.ts";
import { siteOf } from "../../logic/inline.ts";
import { byDay, details, plain, type Update } from "../../logic/todoText.ts";
import { sourceId, type ContextMessage, type Source, type Todo } from "../../logic/todos.ts";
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

function ContextBubble({ msg, current }: { msg: ContextMessage; current?: boolean }) {
  const c = useTheme();
  const at = moment(msg.at);
  const who = msg.mine ? t.todos.me : msg.sender;
  const meta = [who, at === null ? "" : stamp(at), current ? t.todos.currentQuote : ""].filter(Boolean).join(" · ");
  const bg = current ? c.amberTint : msg.mine ? c.brandTint : c.well;
  return (
    <View style={[local.bubbleWrap, msg.mine && local.bubbleMine]}>
      <View
        style={[
          local.bubble,
          { backgroundColor: bg, borderColor: current ? c.amberDot : "transparent" },
          current && local.bubbleCurrent,
        ]}
      >
        {meta !== "" && (
          <Txt size="small" tone={current ? "amber" : "inkMuted"}>
            {meta}
          </Txt>
        )}
        {msg.subject ? (
          <Txt size="small" medium>
            {msg.subject}
          </Txt>
        ) : null}
        <Txt size="small" tone={current ? "ink" : "inkSoft"} selectable>
          {msg.text}
        </Txt>
      </View>
    </View>
  );
}

/** Shows more of a section. */
function More({ label, open = false, onPress }: { label: string; open?: boolean; onPress: () => void }) {
  const c = useTheme();
  const press = () => {
    animateLayout(220);
    onPress();
  };
  return (
    <Press onPress={press} expanded={open} slop={12}>
      <View style={[styles.line, local.toggle]}>
        <Txt size="small" medium tone="brandInk">
          {label}
        </Txt>
        <View style={open && local.turned}>
          <Icon name="down" size={14} color={c.brandInk} />
        </View>
      </View>
    </Press>
  );
}

/** The message the to-do was made from, with expandable surrounding chat/email context. */
function Original({ source }: { source: Source }) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const [showContext, setShowContext] = useState(false);
  const at = moment(source.at);
  const isMail = source.channel === "mail" || Boolean(source.subject || source.senderEmail);
  const sender = source.mine ? t.todos.me : [source.sender, source.senderEmail].filter(Boolean).join(" ");
  const from = [sender, source.chat].filter(Boolean);
  const meta = [...new Set(from), at === null ? "" : stamp(at)].filter(Boolean).join(" · ");
  const { before, after } = source;
  const around = before.length + after.length;
  return (
    <Section
      label={isMail ? t.todos.mailMessage : t.todos.message}
      action={
        around > 0 && (
          <More
            label={showContext ? t.todos.contextHide : t.todos.contextShow(around)}
            open={showContext}
            onPress={() => setShowContext(!showContext)}
          />
        )
      }
    >
      {showContext ? (
        <View style={local.bubbles}>
          {before.map((m, i) => (
            <ContextBubble key={`b-${i}`} msg={m} />
          ))}
          <ContextBubble msg={source} current />
          {after.map((m, i) => (
            <ContextBubble key={`a-${i}`} msg={m} />
          ))}
        </View>
      ) : (
        <View style={[local.quote, { borderLeftColor: c.strong }]}>
          {source.subject ? <Txt medium>{source.subject}</Txt> : null}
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
      )}
    </Section>
  );
}

/** How many updates stand open; a single one more is not worth a tap. */
const NEWEST = 4;
/** What happened since, the newest first, with each day named once. */
function Progress({ updates }: { updates: Update[] }) {
  const [all, setAll] = useState(false);
  const hidden = all || updates.length <= NEWEST + 1 ? 0 : updates.length - NEWEST;
  const shown = hidden ? updates.slice(0, NEWEST) : updates;
  return (
    <Section label={t.todos.progress}>
      <View style={local.entries}>
        {byDay(shown).map(({ day, updates: list }) => (
          <View key={day} style={local.day}>
            <Txt size="small" tone="inkMuted" style={[styles.digits, local.date]}>
              {day.replace(/^\d{4}-/, "")}
            </Txt>
            <View style={[styles.fill, local.updates]}>
              {list.map((u, i) => (
                <Rich key={i} text={u.text} time={u.time} soft={u !== updates[0]} />
              ))}
            </View>
          </View>
        ))}
      </View>
      {hidden > 0 && (
        <View style={local.more}>
          <More label={t.todos.earlier(hidden)} onPress={() => setAll(true)} />
        </View>
      )}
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

/** Everything there is to read about a to-do besides its title. `folded`: the card above it sums up the message already. */
export function Reading({ todo, hasTask, folded }: { todo: Todo; hasTask: boolean; folded: boolean }): ReactNode {
  const parts = useMemo(() => details(todo.details, hasTask), [todo.details, hasTask]);
  const source = useSource(todo);
  const [open, setOpen] = useState(false);
  const shown = !folded || open;
  const hidden = folded && (parts.entries.length > 0 || parts.sources.length > 0 || source !== null);
  return (
    <>
      {parts.links.length > 0 && <Links links={parts.links} />}
      {folded && parts.updates.length > 0 && <Progress updates={parts.updates} />}
      {hidden && (
        <View style={[styles.inset, local.original]}>
          <More label={t.todos.original} open={open} onPress={() => setOpen(!open)} />
        </View>
      )}
      {shown && parts.entries.length > 0 && (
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
      {!folded && parts.updates.length > 0 && <Progress updates={parts.updates} />}
      {shown && source && <Original source={source} />}
      {shown && !source && parts.sources.length > 0 && (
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
  toggle: { gap: 4 },
  day: { flexDirection: "row", gap: 10 },
  /** On the first line of the text beside it. */
  date: { width: 40, lineHeight: 25 },
  updates: { gap: 6 },
  original: { alignItems: "flex-start", marginTop: 6 },
  more: { alignItems: "flex-start", paddingLeft: 50, paddingTop: 6 },
  turned: { transform: [{ rotate: "180deg" }] },
  bubbles: { gap: 8 },
  bubbleWrap: { alignItems: "flex-start" },
  bubbleMine: { alignItems: "flex-end" },
  bubble: {
    maxWidth: "92%",
    borderRadius: 14,
    borderCurve: "continuous",
    paddingHorizontal: 12,
    paddingVertical: 8,
    gap: 3,
  },
  bubbleCurrent: { borderWidth: StyleSheet.hairlineWidth },
});
