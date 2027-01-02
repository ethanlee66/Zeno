import { useState, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { t } from "../../i18n";
import { dayGrid, dayOf, startOf, wall, whenOf, type Choice } from "../../logic/todoTime.ts";
import { animateLayout } from "../../motion";
import { useTheme } from "../../theme";
import { Dot, Link, Press, Txt, styles } from "../../ui";

export function Chip({
  label,
  selected,
  onPress,
  left,
  count,
  dot,
}: {
  label: string;
  selected?: boolean;
  onPress: () => void;
  left?: ReactNode;
  count?: number;
  /** News in what is not shown; `label` says it in words. */
  dot?: { color: string; label: string } | null;
}): ReactNode {
  const c = useTheme();
  const idle = selected ? c.brandBorder : c.well;
  return (
    <Press onPress={onPress} label={dot ? `${label}, ${dot.label}` : undefined} selected={selected} slop={4}>
      {(pressed) => (
        <View
          style={[
            styles.line,
            local.chip,
            { backgroundColor: pressed ? c.line : idle },
          ]}
        >
          {left}
          <Txt size="small" medium tone={selected ? "brandInk" : "inkSoft"} style={styles.digits}>
            {label}
          </Txt>
          {count !== undefined && count > 0 && (
            <Txt size="small" tone={selected ? "brandInk" : "inkMuted"} style={styles.digits}>
              {count}
            </Txt>
          )}
          {dot && <Dot color={dot.color} size={6} />}
        </View>
      )}
    </Press>
  );
}

const WEEKS = 4;
/** `first`: the first day that can be picked. */
function DayGrid({
  now,
  day,
  first,
  onDay,
}: {
  now: number;
  day: string | null;
  first: string;
  onDay: (day: string) => void;
}) {
  const c = useTheme();
  const [weeks, setWeeks] = useState(WEEKS);
  const today = dayOf(new Date(now));
  const cell = (d: string) => {
    const when = whenOf(d, false, now);
    if (!when) return null;
    const off = d < first;
    const picked = d === day;
    const tone = off ? c.inkMuted : c.ink;
    return (
      <Pressable
        key={d}
        accessibilityRole="button"
        accessibilityLabel={t.todos.when(when)}
        accessibilityState={{ disabled: off, selected: picked }}
        disabled={off}
        onPress={() => onDay(d)}
        style={({ pressed }) => [
          local.day,
          { opacity: off ? 0.4 : 1 },
          pressed && { backgroundColor: c.held },
          d === today && { borderColor: c.strong },
          picked && { backgroundColor: c.brand },
        ]}
      >
        <Txt medium={picked} style={[styles.digits, { color: picked ? c.onBrand : tone }]}>
          {when.date === 1 ? t.todos.month(when.month) : when.date}
        </Txt>
      </Pressable>
    );
  };
  return (
    <View style={local.grid}>
      <View style={local.week}>
        {t.todos.week.map((name, i) => (
          <Txt key={i} size="small" tone="inkMuted" style={local.name}>
            {name}
          </Txt>
        ))}
      </View>
      {dayGrid(now, weeks).map((week) => (
        <View key={week[0]} style={local.week}>
          {week.map(cell)}
        </View>
      ))}
      <Link
        label={t.todos.laterDays}
        onPress={() => {
          animateLayout();
          setWeeks(weeks + WEEKS);
        }}
      />
    </View>
  );
}

/** Presets, a day of the next weeks, and taking the date away. */
export function WhenPicker({
  now,
  choices,
  value,
  first,
  clear,
  onPick,
  onDay,
  grid,
}: {
  now: number;
  choices: Choice[];
  value: string | null;
  /** The first day of the grid that can be picked. */
  first: string;
  /** The label for taking it away; `null` when there is nothing to take away. */
  clear: string | null;
  onPick: (value: string | null) => void;
  /** A day from the grid. */
  onDay: (day: string) => void;
  /** The days are always in view. */
  grid?: boolean;
}): ReactNode {
  const chosen = choices.some((x) => x.value === value);
  const [open, setOpen] = useState(false);
  const day = wall(value)?.day ?? null;
  const other = day && !chosen && (startOf(day) ?? 0) >= (startOf(first) ?? 0) ? whenOf(value, true, now) : null;
  const fold = () => {
    animateLayout();
    setOpen(!open);
  };
  return (
    <View style={local.picker}>
      <View style={local.chips}>
        {choices.map(({ id, value: v }) => {
          const time = wall(v)?.time;
          const name = t.todos.preset[id];
          return (
            <Chip
              key={id}
              label={time ? `${name} ${time}` : name}
              selected={v === value}
              onPress={() => onPick(v)}
            />
          );
        })}
        {!grid && (
          <Chip label={other ? t.todos.when(other) : t.todos.pickDay} selected={other !== null} onPress={fold} />
        )}
        {clear && <Chip label={clear} onPress={() => onPick(null)} />}
      </View>
      {(open || grid) && (
        <DayGrid
          now={now}
          day={day}
          first={first}
          onDay={(d) => {
            animateLayout();
            setOpen(false);
            onDay(d);
          }}
        />
      )}
    </View>
  );
}

const local = StyleSheet.create({
  picker: { gap: 14 },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  chip: { minHeight: 32, paddingHorizontal: 13, borderRadius: 16, gap: 6 },
  grid: { gap: 2 },
  week: { flexDirection: "row" },
  name: { flex: 1, textAlign: "center" },
  day: {
    flex: 1,
    height: 42,
    marginHorizontal: 3,
    borderRadius: 21,
    borderWidth: 1,
    borderColor: "transparent",
    alignItems: "center",
    justifyContent: "center",
  },
});
