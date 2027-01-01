import { memo, useContext, useMemo, useRef, type ReactNode } from "react";
import { Linking, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { GestureDetector, useNativeGesture } from "react-native-gesture-handler";
import { t } from "./i18n";
import { inline, siteOf, type Piece } from "./logic/inline.ts";
import { sameImages, shownLine, withPictures, type ReplyImages, type Shots } from "./logic/replyImages.ts";
import {
  measureColumnWidths,
  parseRichIncremental,
  reuseRowPieces,
  sameNumbers,
  sameStrings,
  type Align,
  type Block,
  type ColumnWidthsState,
  type RichParseState,
  type RowPiecesState,
  type Table,
} from "./logic/rich.ts";
import { ReplyPictures } from "./screens/files/Pictures";
import { useTheme } from "./theme";
import { SwipeBack } from "./Panes";
import { Edge } from "./Screen";
import { Txt, styles } from "./ui";

export const openLink = (url: string): void => {
  void Linking.openURL(url).catch(() => {});
};

/** Bold, code and links of one text, to be put inside a `Txt`. The site a link leads to is always readable. */
export function Pieces({ pieces }: { pieces: Piece[] }): ReactNode {
  const c = useTheme();
  return pieces.map((p, i) => {
    const { url } = p;
    const look = [
      p.bold && styles.bold,
      p.italic && local.italic,
      p.strike && local.strike,
      p.code && [local.code, { backgroundColor: c.line }],
    ];
    if (!url) {
      return (
        <Text key={i} style={look}>
          {p.text}
        </Text>
      );
    }
    return (
      <Text key={i} accessibilityRole="link" onPress={() => openLink(url)} style={[look, { color: c.brandInk }]}>
        {p.text}
        {p.text !== url && <Text style={[local.site, { color: c.inkMuted }]}> {siteOf(url)}</Text>}
      </Text>
    );
  });
}

interface Look {
  quoted?: boolean;
  selectable?: boolean;
  /** For text that is approved: links stay as written and no part of a table is out of sight. */
  exact?: boolean;
  /** The pictures the text refers to; without them they are only named. */
  images?: ReplyImages;
}

/** Scrolls sideways; the swipe that closes the screen waits for it. */
function Sideways({ children }: { children: ReactNode }) {
  const swipe = useContext(SwipeBack);
  const scroll = useNativeGesture({ block: swipe ?? undefined });
  return (
    <GestureDetector gesture={scroll}>
      <ScrollView horizontal contentContainerStyle={local.grow}>
        {children}
      </ScrollView>
    </GestureDetector>
  );
}

const JUSTIFY = { left: "flex-start", center: "center", right: "flex-end" } as const;

interface TableRowProps {
  cells: readonly string[];
  widths: readonly number[];
  align: readonly Align[];
  head: boolean;
  selectable?: boolean;
  exact?: boolean;
}

const sameTableRow = (a: TableRowProps, b: TableRowProps): boolean =>
  a.head === b.head &&
  a.selectable === b.selectable &&
  a.exact === b.exact &&
  sameStrings(a.cells, b.cells) &&
  sameNumbers(a.widths, b.widths) &&
  sameStrings(a.align, b.align);

const TableRow = memo(function TableRow({ cells, widths, align, head, selectable, exact }: TableRowProps): ReactNode {
  const c = useTheme();
  const cacheRef = useRef<RowPiecesState | undefined>(undefined);
  const parsed = useMemo(() => {
    const next = reuseRowPieces(cells, Boolean(exact), cacheRef.current);
    cacheRef.current = next;
    return next.pieces;
  }, [cells, exact]);
  return (
    <View
      style={[
        local.tableRow,
        head ? { backgroundColor: c.pill } : { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line },
      ]}
    >
      {cells.map((_, i) => {
        const width = widths[i] ?? 0;
        const cellAlign = align[i] ?? "left";
        return (
          <View
            key={i}
            style={[
              local.cell,
              { alignItems: JUSTIFY[cellAlign], flexGrow: width },
              exact ? local.fitted : { width },
            ]}
          >
            <Txt
              size="small"
              medium={head}
              tone={head ? "inkSoft" : "ink"}
              selectable={selectable}
              style={[styles.digits, { textAlign: cellAlign }]}
            >
              <Pieces pieces={parsed[i]!} />
            </Txt>
          </View>
        );
      })}
    </View>
  );
}, sameTableRow);

function TableView({ table, selectable, exact }: { table: Table } & Look) {
  const c = useTheme();
  const widthsRef = useRef<ColumnWidthsState | undefined>(undefined);
  const widths = useMemo(() => {
    const next = measureColumnWidths(table, widthsRef.current);
    widthsRef.current = next;
    return next.widths;
  }, [table]);
  const body = (
    <View style={local.grow}>
      <TableRow cells={table.head} widths={widths} align={table.align} head selectable={selectable} exact={exact} />
      {table.rows.map((cells, i) => (
        <TableRow key={i} cells={cells} widths={widths} align={table.align} head={false} selectable={selectable} exact={exact} />
      ))}
    </View>
  );
  return (
    <View style={[local.table, { borderColor: c.line }]}>
      {exact ? body : <Sideways>{body}</Sideways>}
    </View>
  );
}

type Shown = Block | Shots;
interface BlockProps extends Look {
  block: Shown;
  first: boolean;
}
function equalBlock(a: Shown, b: Shown): boolean {
  if (a === b) return true;
  if (a.kind !== b.kind) return false;
  switch (a.kind) {
    case "rule": return true;
    case "text": return a.text === (b as typeof a).text;
    case "heading": return a.level === (b as typeof a).level && a.text === (b as typeof a).text;
    case "item": return a.depth === (b as typeof a).depth && a.mark === (b as typeof a).mark && a.text === (b as typeof a).text;
    case "code": return a.info === (b as typeof a).info && a.text === (b as typeof a).text;
    case "quote":
    case "quoted": {
      const bb = b as Extract<Block, { kind: "quote" | "quoted" }>;
      return a.blocks.length === bb.blocks.length && a.blocks.every((x, i) => equalBlock(x, bb.blocks[i]!));
    }
    case "pictures": {
      const bb = b as Shots;
      return a.images.length === bb.images.length && a.images.every((x, i) => x.src === bb.images[i]?.src && x.alt === bb.images[i]?.alt);
    }
    case "table": {
      const bb = b as Table;
      if (a.head.length !== bb.head.length || a.rows.length !== bb.rows.length || a.align.length !== bb.align.length) return false;
      if (!sameStrings(a.head, bb.head) || !sameStrings(a.align, bb.align)) return false;
      for (let r = a.rows.length - 1; r >= 0; r--) {
        if (!sameStrings(a.rows[r]!, bb.rows[r]!)) return false;
      }
      return true;
    }
  }
}

/** While a text grows only its last block changes; the others are not drawn again. */
const sameBlock = (a: BlockProps, b: BlockProps): boolean =>
  a.first === b.first && a.quoted === b.quoted && a.exact === b.exact && a.selectable === b.selectable && sameImages(a.images, b.images) && equalBlock(a.block, b.block);
const BlockView = memo(function BlockView({ block: b, first, quoted, selectable, exact, images }: BlockProps): ReactNode {
  const c = useTheme();
  const tone = quoted ? "inkSoft" : "ink";
  const words = (text: string) => <Pieces pieces={inline(text, exact)} />;
  const big = b.kind === "heading" && b.level < 3 ? "heading" : "body";
  switch (b.kind) {
    case "heading":
      return (
        <Txt
          bold={!quoted}
          medium={quoted}
          size={quoted ? "small" : big}
          tone={quoted ? "inkMuted" : "ink"}
          style={!first && local.gap}
        >
          {words(b.text)}
        </Txt>
      );
    case "text":
      return (
        <Txt tone={tone} selectable={selectable} prose>
          {words(b.text)}
        </Txt>
      );
    case "pictures":
      return images && <ReplyPictures images={b.images} stored={images} />;
    case "item": {
      const found = images && shownLine(b.text, images);
      return (
        <View style={[local.item, { paddingLeft: b.depth * 16 }]}>
          <Txt tone="inkMuted" style={local.mark} prose>
            {b.mark}
          </Txt>
          {found ? (
            <View style={[styles.shrink, local.withPictures]}>
              {found.text !== "" && (
                <Txt tone={tone} selectable={selectable} prose>
                  {words(found.text)}
                </Txt>
              )}
              <ReplyPictures images={found.images} stored={images} />
            </View>
          ) : (
            <Txt tone={tone} selectable={selectable} style={styles.shrink} prose>
              {words(b.text)}
            </Txt>
          )}
        </View>
      );
    }
    case "code":
      return (
        <View style={[local.block, { backgroundColor: c.card }]}>
          {b.info ? (
            <Txt size="small" tone="inkMuted">
              {b.info}
            </Txt>
          ) : null}
          <Txt mono tone="inkSoft" selectable={selectable}>
            {b.text}
          </Txt>
        </View>
      );
    case "table":
      return <TableView table={b} selectable={selectable} exact={exact} />;
    case "rule":
      return <View style={[local.rule, { backgroundColor: c.line }]} />;
    case "quote":
      return (
        <View style={[local.quoted, { borderLeftColor: c.strong }]}>
          <Blocks blocks={b.blocks} quoted selectable={selectable} exact={exact} images={images} />
        </View>
      );
    case "quoted":
      return (
        <View style={[local.quoted, { borderLeftColor: c.strong }]}>
          <Txt size="small" tone="inkMuted">
            {t.task.quoted}
          </Txt>
          <Blocks blocks={b.blocks} quoted selectable={selectable} exact={exact} images={images} />
        </View>
      );
  }
}, sameBlock);

/** Only these are drawn again when more is known about the pictures. */
const HOLDS_PICTURES = new Set<Shown["kind"]>(["pictures", "item", "quote", "quoted"]);

interface PicturesState {
  stored: ReplyImages;
  blocks: readonly Block[];
  shown: Shown[];
  outEnd: number[];
  /** Length of `shown[outEnd[i] - 1].images` right after `blocks[i]`, or 0 when that tail is not a picture group. */
  outImgs: number[];
}

function applyPicturesIncremental(
  blocks: readonly Block[],
  stored: ReplyImages,
  prev?: PicturesState,
): PicturesState {
  let common = 0;
  if (prev && sameImages(prev.stored, stored)) {
    const limit = Math.min(prev.blocks.length, blocks.length);
    while (common < limit && prev.blocks[common] === blocks[common]) common++;
  }
  const prefixOutLen = common > 0 && prev ? prev.outEnd[common - 1]! : 0;
  const shown: Shown[] = common > 0 && prev ? prev.shown.slice(0, prefixOutLen) : [];
  const outEnd: number[] = common > 0 && prev ? prev.outEnd.slice(0, common) : [];
  const outImgs: number[] = common > 0 && prev ? prev.outImgs.slice(0, common) : [];
  let ownedLastPictures = false;

  if (common > 0 && prev) {
    const last = shown.at(-1);
    const expectedImgs = outImgs[common - 1]!;
    if (last?.kind === "pictures" && last.images.length !== expectedImgs) {
      shown[shown.length - 1] = { kind: "pictures", images: last.images.slice(0, expectedImgs) };
      ownedLastPictures = true;
    }
  }

  for (let i = common; i < blocks.length; i++) {
    const block = blocks[i]!;
    if (block.kind !== "text" || !block.text.includes("](")) {
      shown.push(block);
      ownedLastPictures = false;
      outEnd.push(shown.length);
      outImgs.push(0);
      continue;
    }
    const piece = withPictures([block], stored);
    for (const item of piece) {
      const last = shown.at(-1);
      if (item.kind === "pictures" && last?.kind === "pictures") {
        if (ownedLastPictures) {
          last.images.push(...item.images);
        } else {
          shown[shown.length - 1] = { kind: "pictures", images: [...last.images, ...item.images] };
          ownedLastPictures = true;
        }
      } else {
        shown.push(item);
        ownedLastPictures = item.kind === "pictures";
      }
    }
    const tail = shown.at(-1);
    outEnd.push(shown.length);
    outImgs.push(tail?.kind === "pictures" ? tail.images.length : 0);
  }
  return { stored, blocks, shown, outEnd, outImgs };
}

function Blocks({ blocks, images, ...look }: { blocks: Block[] } & Look) {
  const stored = look.exact ? undefined : images;
  const picRef = useRef<PicturesState | undefined>(undefined);
  const shown = useMemo(() => {
    if (!stored) {
      picRef.current = undefined;
      return blocks;
    }
    const next = applyPicturesIncremental(blocks, stored, picRef.current);
    picRef.current = next;
    return next.shown;
  }, [blocks, stored]);
  return (
    <View style={local.blocks}>
      {shown.map((b, i) => (
        <BlockView key={i} block={b} first={i === 0} images={HOLDS_PICTURES.has(b.kind) ? stored : undefined} {...look} />
      ))}
    </View>
  );
}

type RichProps = { text: string } & Omit<Look, "quoted">;
const sameRich = (a: RichProps, b: RichProps): boolean =>
  a.text === b.text && a.selectable === b.selectable && a.exact === b.exact && sameImages(a.images, b.images);

export const Rich = memo(function Rich({ text, ...look }: RichProps): ReactNode {
  const parseRef = useRef<RichParseState | undefined>(undefined);
  const blocks = useMemo(() => {
    const next = parseRichIncremental(text, parseRef.current);
    parseRef.current = next;
    return next.blocks;
  }, [text]);
  return <Blocks blocks={blocks} {...look} />;
}, sameRich);

/** Shows the first lines until opened. `closed` is decided from the text by the caller, never from its height. */
export function Fold({
  closed,
  onOpen,
  children,
}: {
  closed: boolean;
  onOpen: () => void;
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  if (!closed) return <View>{children}</View>;
  return (
    <Pressable accessibilityRole="button" accessibilityLabel={t.task.expand} onPress={onOpen}>
      <View pointerEvents="none" style={local.closed}>
        {children}
        <View style={local.fade}>
          <Edge height={90} color={c.shell} from="bottom" />
        </View>
      </View>
    </Pressable>
  );
}

const local = StyleSheet.create({
  blocks: { gap: 8 },
  gap: { marginTop: 8 },
  item: { flexDirection: "row", gap: 8 },
  withPictures: { flexBasis: 0, gap: 8 },
  mark: { minWidth: 14, fontVariant: ["tabular-nums"] },
  italic: { fontStyle: "italic" },
  strike: { textDecorationLine: "line-through" },
  site: { fontSize: 13, fontWeight: "400" },
  code: { fontFamily: "monospace", fontSize: 13 },
  block: { borderRadius: 14, borderCurve: "continuous", padding: 12, gap: 3 },
  table: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 14, borderCurve: "continuous", overflow: "hidden", marginVertical: 2 },
  grow: { flexGrow: 1 },
  tableRow: { flexDirection: "row" },
  cell: { paddingHorizontal: 10, paddingVertical: 6 },
  fitted: { flexBasis: 0, flexShrink: 1 },
  rule: { height: StyleSheet.hairlineWidth, marginVertical: 6 },
  quoted: { borderLeftWidth: 3, paddingLeft: 14, paddingVertical: 2, gap: 6, marginTop: 6 },
  closed: { maxHeight: 180, overflow: "hidden" },
  fade: { position: "absolute", left: 0, right: 0, bottom: 0 },
});
