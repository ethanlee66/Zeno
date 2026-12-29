import { useState, type ReactNode } from "react";
import { Keyboard, ScrollView, StyleSheet, TextInput, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import {
  choose,
  effortOf,
  isSame,
  modelOf,
  providerOf,
  type Choice,
  type Engines,
  type Model,
  type Offer,
  type Picked,
  type Provider,
} from "../../logic/engine.ts";
import { animateLayout } from "../../motion";
import { Sheet } from "../../Sheet";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";
import { useEngines } from "../../useEngines";
import { Chip } from "../todos/WhenPicker";

/** Longer lists can be searched, and begin with what was chosen. */
const LONG = 12;

const effortName = (id: string): string => t.engine.efforts[id] ?? id;
const modelName = (model: Model): string => model.label || t.engine.own;
/** What answers, e.g. "Gemini Neon · 中". */
function nameOf(engines: Offer, choice: Choice): string {
  const provider = providerOf(engines, choice);
  const model = modelOf(engines, choice);
  // Without a named model the program says more than "default model".
  const name = model?.label || choice.model || provider?.label || choice.runnerId;
  const effort = effortOf(engines, choice);
  return effort ? `${name} · ${effortName(effort)}` : name;
}

function Efforts({ model, value, onPick }: { model: Model; value: string; onPick: (value: string) => void }) {
  if (!model.effort) return null;
  return (
    <View style={local.efforts} accessibilityLabel={t.engine.effort}>
      {model.effort.values.map((v) => (
        <Chip key={v} label={effortName(v)} selected={v === value} onPress={() => onPick(v)} />
      ))}
    </View>
  );
}

function Line({ label, note, selected, onPress }: {
  label: string;
  note?: string;
  selected: boolean;
  onPress: () => void;
}) {
  const c = useTheme();
  return (
    <Press flat selected={selected} onPress={onPress}>
      {(pressed) => (
        <View style={[styles.line, local.row, pressed && { backgroundColor: c.held }]}>
          <View style={styles.fill}>
            <Txt medium={selected}>{label}</Txt>
            {note ? (
              <Txt size="small" tone="inkMuted" lines={1}>
                {note}
              </Txt>
            ) : null}
          </View>
          {selected && <Icon name="check" size={20} color={c.brandInk} />}
        </View>
      )}
    </Press>
  );
}

function Choices({ engines, providers, value, canFollow, onPick, onDone }: {
  engines: Offer;
  providers: Provider[];
  /** `null` follows the default. */
  value: Choice | null;
  canFollow: boolean;
  onPick: (choice: Choice | null) => void;
  onDone: () => void;
}) {
  const c = useTheme();
  const shown = value ?? engines.standard;
  const own = shown && providerOf(engines, shown);
  const [tab, setTab] = useState(own?.key ?? "");
  const [query, setQuery] = useState("");
  // As it was when the list opened, so nothing jumps under the finger.
  const [first] = useState(value?.model);
  const provider = providers.find((p) => p.key === tab) ?? providers[0];
  if (!provider) return null;
  const wanted = query.trim().toLowerCase();
  const isLong = provider.models.length > LONG;
  const chosen = isLong && provider === own ? provider.models.filter((m) => m.id === first) : [];
  const models = [...chosen, ...provider.models.filter((m) => !chosen.includes(m))].filter((m) =>
    `${modelName(m)} ${m.id}`.toLowerCase().includes(wanted),
  );
  const pick = (choice: Choice | null, done: boolean) => {
    native.haptic("step");
    if (!done) animateLayout();
    onPick(choice);
    if (done) onDone();
  };
  return (
    <>
      {canFollow && (
        <View style={[local.rows, { backgroundColor: c.card, boxShadow: c.cardShadow }]}>
          <Line
            label={t.engine.follow}
            note={engines.standard ? nameOf(engines, engines.standard) : undefined}
            selected={value === null}
            onPress={() => pick(null, true)}
          />
        </View>
      )}
      {providers.length > 1 && (
        <ScrollView
          horizontal
          showsHorizontalScrollIndicator={false}
          keyboardShouldPersistTaps="handled"
          style={local.tabs}
          contentContainerStyle={local.tabRow}
        >
          {providers.map((p) => (
            <Chip
              key={p.key}
              label={p.label}
              selected={p === provider}
              onPress={() => {
                animateLayout();
                setTab(p.key);
                setQuery("");
              }}
            />
          ))}
        </ScrollView>
      )}
      {isLong && (
        <TextInput
          value={query}
          onChangeText={setQuery}
          placeholder={t.engine.search}
          placeholderTextColor={c.inkMuted}
          selectionColor={c.brand}
          cursorColor={c.brand}
          autoCapitalize="none"
          autoCorrect={false}
          style={[local.search, { color: c.ink, backgroundColor: c.well }]}
        />
      )}
      {models.length === 0 ? (
        <Txt tone="inkMuted" style={styles.centerText}>
          {t.engine.none}
        </Txt>
      ) : (
        <View style={[local.rows, { backgroundColor: c.card, boxShadow: c.cardShadow }]}>
          {models.map((m, i) => {
            const choice = choose(provider, m, value);
            const selected = value !== null && own === provider && isSame({ ...value, provider: provider.id }, choice);
            return (
              <View key={m.id} style={i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line }}>
                <Line
                  label={modelName(m)}
                  selected={selected}
                  onPress={() => pick(selected ? value : choice, selected || m.effort === null)}
                />
                {selected && (
                  <Efforts
                    model={m}
                    value={effortOf(engines, value)}
                    onPick={(effort) => pick({ ...choice, effort }, true)}
                  />
                )}
              </View>
            );
          })}
        </View>
      )}
    </>
  );
}

/** The model that answers the next message, for the slot of `Composer`. */
export function ModelPicker({ answers, current, picked, onPick, canFollow = true, only, disabled }: {
  /** A chat with Zeno, or a task. */
  answers: keyof Engines;
  /** What the conversation stays with: `null` follows the default, `undefined` is not known. */
  current: Choice | null | undefined;
  picked: Picked;
  onPick: (picked: Picked) => void;
  canFollow?: boolean;
  /** The only program the conversation can go on with. */
  only?: string;
  disabled?: boolean;
}): ReactNode {
  const c = useTheme();
  const { engines: all, refresh } = useEngines();
  const [open, setOpen] = useState(false);
  if (!all) return null;
  const engines = all[answers];
  const providers = only ? engines.providers.filter((p) => p.runnerId === only) : engines.providers;
  if (!providers.length) return null;
  const value = picked === undefined ? current : picked;
  const shown = value === null ? engines.standard : value;
  const name = shown ? nameOf(engines, shown) : t.engine.title;
  /** Back to what the conversation has anyway: nothing to say. */
  const isCurrent = (next: Choice | null) =>
    current !== undefined &&
    isSame(next, current) &&
    (next === null || current === null || effortOf(engines, next) === effortOf(engines, current));
  return (
    <>
      <Press
        label={t.engine.chosen(name)}
        disabled={disabled}
        slop={4}
        style={local.shrink}
        onPress={() => {
          Keyboard.dismiss();
          refresh();
          setOpen(true);
        }}
      >
        {(pressed) => (
          <View style={[styles.line, local.chip, { backgroundColor: pressed ? c.held : "transparent", opacity: disabled ? 0.5 : 1 }]}>
            <Txt size="small" medium tone="inkSoft" lines={1} style={local.shrink}>
              {name}
            </Txt>
            <Icon name="down" size={14} color={c.inkMuted} />
          </View>
        )}
      </Press>
      <Sheet
        open={open && !disabled}
        onClose={() => setOpen(false)}
        title={t.engine.title}
      >
        <Choices
          engines={engines}
          providers={providers}
          value={value ?? null}
          canFollow={canFollow}
          onPick={(next) => onPick(isCurrent(next) ? undefined : next)}
          onDone={() => setOpen(false)}
        />
      </Sheet>
    </>
  );
}

const local = StyleSheet.create({
  shrink: { flexShrink: 1 },
  chip: { minHeight: 32, paddingHorizontal: 10, borderRadius: 16, gap: 3 },
  rows: { borderRadius: 18, borderCurve: "continuous", overflow: "hidden" },
  row: { minHeight: 48, paddingHorizontal: 14, paddingVertical: 8, gap: 12 },
  efforts: { flexDirection: "row", flexWrap: "wrap", gap: 8, paddingHorizontal: 14, paddingBottom: 12 },
  tabs: { marginHorizontal: -20, flexGrow: 0 },
  tabRow: { gap: 6, paddingHorizontal: 20 },
  search: { minHeight: 40, borderRadius: 20, paddingHorizontal: 16, paddingVertical: 8, fontSize: 16 },
});
