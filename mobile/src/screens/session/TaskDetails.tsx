import { useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { isPending, mentionsRelease, type Card as TaskCard, type Snapshot } from "../../logic/model.ts";
import { animateLayout } from "../../motion";
import { useTheme } from "../../theme";
import { Card, Dot, Press, Section, Txt, styles } from "../../ui";
import { WorkspaceTag } from "../Home";

export function StateLine({ text, tone, small }: { text: string; tone: "live" | "danger" | "plain"; small?: boolean }): ReactNode {
  const c = useTheme();
  let ink: "danger" | "inkMuted" | "ink" = small ? "inkMuted" : "ink";
  if (tone === "danger") ink = "danger";
  return (
    <View style={[styles.line, small ? local.small : styles.inset]}>
      {tone === "live" ? <Spinner size={small ? 12 : undefined} /> : <Dot size={small ? 6 : 8} color={tone === "danger" ? c.danger : c.inkMuted} />}
      <Txt
        size={small ? "small" : "body"}
        medium={!small}
        lines={small ? 1 : undefined}
        tone={ink}
        style={!small && styles.shrink}
      >
        {text}
      </Txt>
    </View>
  );
}

export function TaskTitle({ card, data }: { card: TaskCard; data: Snapshot }): ReactNode {
  const now = useNow(30_000);
  return (
    <View style={styles.titleBlock}>
      <Txt size="title" bold>
        {card.title || t.common.untitled}
      </Txt>
      <View style={styles.wrap}>
        <WorkspaceTag data={data} id={card.domain} />
        {card.inferred && (
          <Txt size="small" tone="amber">
            {data.workspaces.length < 2 ? `${card.domain} · ` : ""}
            {t.task.inferred}
          </Txt>
        )}
        <Txt size="small" tone="inkMuted" style={styles.digits}>
          {t.age(now - card.createdAt)}
        </Txt>
      </View>
    </View>
  );
}

/** What approving does: where the task works and what it may touch. */
export function Effect({ card }: { card: TaskCard }): ReactNode {
  const c = useTheme();
  const direct = card.target === "folder";
  const branch = card.target === "copy" && card.branch ? `\n${t.task.branch} ${card.branch}` : "";
  const place = card.target === "own" ? null : `${card.repoPath || card.repoName}${branch}`;
  const line = (
    icon: "copy" | "folder" | "plan" | "warn",
    text: ReactNode,
    sub: string | null,
    amber: boolean,
    top: boolean,
  ) => (
    <View
      style={[
        local.effect,
        {
          backgroundColor: amber ? c.amberTint : "transparent",
          borderTopWidth: top && !amber ? 1 : 0,
          borderTopColor: c.line,
        },
      ]}
    >
      <Icon name={icon} color={amber ? c.amber : c.inkSoft} />
      <View style={styles.fill}>
        <Txt medium={!amber} tone={amber ? "amber" : "ink"}>
          {text}
        </Txt>
        {sub && (
          <Txt size="small" tone={amber ? "amber" : "inkMuted"}>
            {sub}
          </Txt>
        )}
      </View>
    </View>
  );
  return (
    <Card>
      {line(card.target === "copy" ? "copy" : "folder", t.task.target[card.target], place, direct, false)}
      {card.planFirst && line("plan", t.task.planFirst, null, false, true)}
      {isPending(card) && mentionsRelease(card) && line("warn", t.task.release, null, true, true)}
    </Card>
  );
}

export function Acceptance({ card }: { card: TaskCard }): ReactNode {
  if (!card.acceptance.length) return null;
  return (
    <Section label={t.task.acceptance}>
      {card.acceptance.map((a, i) => (
        <View key={i} style={local.criterion}>
          <Txt tone="inkMuted" style={[styles.digits, local.criterionNumber]}>
            {i + 1}
          </Txt>
          <Txt style={styles.shrink}>{a}</Txt>
        </View>
      ))}
    </Section>
  );
}

export function Files({ card, data }: { card: TaskCard; data: Snapshot }): ReactNode {
  const c = useTheme();
  const from = (id: string | null) => {
    const name = data.workspaces.find((w) => w.id === id)?.label;
    return name ? t.task.from(name) : t.task.fromOther;
  };
  if (card.inputs.length + card.missing.length === 0) return null;
  const file = (key: string, name: string, muted: boolean, marks: (string | false)[]) => (
    <View key={key} style={styles.line}>
      <Icon name="clip" size={16} color={c.inkMuted} />
      <View style={[styles.wrap, styles.fill]}>
        <Txt tone={muted ? "inkMuted" : "ink"}>{name}</Txt>
        {marks.map(
          (m) =>
            m && (
              <Txt key={m} size="small" tone="amber">
                {m}
              </Txt>
            ),
        )}
      </View>
    </View>
  );
  return (
    <Section label={t.task.inputs}>
      {card.inputs.map((f, i) =>
        file(String(i), f.name, false, [
          f.thirdParty && t.task.thirdParty,
          f.crossDomain && from(f.sourceDomain),
        ]),
      )}
      {card.missing.map((f, i) => file(`m${i}`, f.name, true, [f.pick ? t.task.pick : t.task.unavailable]))}
    </Section>
  );
}

export function More({ card }: { card: TaskCard }): ReactNode {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const reasons = [card.reason, card.autoNote, card.inferred ? card.domainReason : ""].filter(Boolean);
  return (
    <View style={[local.more, { borderTopColor: c.line }]}>
      <Press
        onPress={() => {
          animateLayout();
          setOpen(!open);
        }}
      >
        <View style={[styles.line, styles.inset, local.moreHeader]}>
          <Txt tone="inkMuted" style={styles.shrink}>
            {t.task.more}
          </Txt>
          <View style={{ transform: [{ rotate: open ? "180deg" : "0deg" }] }}>
            <Icon name="down" size={18} color={c.inkMuted} />
          </View>
        </View>
      </Press>
      {open && (
        <View style={local.moreBody}>
          <Section label={t.task.model}>
            <Txt>{card.model || t.task.defaultModel}</Txt>
          </Section>
          {reasons.length > 0 && (
            <Section label={t.task.reason}>
              {reasons.map((r, i) => (
                <Txt key={i}>{r}</Txt>
              ))}
            </Section>
          )}
          <Section label={t.task.original}>
            <Txt mono tone="inkSoft">
              {card.prompt}
            </Txt>
          </Section>
        </View>
      )}
    </View>
  );
}

const local = StyleSheet.create({
  small: { gap: 6 },
  effect: { flexDirection: "row", gap: 12, paddingHorizontal: 14, paddingVertical: 10 },
  more: { borderTopWidth: 1, marginTop: 6 },
  moreHeader: { minHeight: 44 },
  moreBody: { gap: 6 },
  criterion: { flexDirection: "row", gap: 10 },
  criterionNumber: { minWidth: 14 },
});
