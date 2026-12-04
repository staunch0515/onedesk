import { createContext, useCallback, useContext } from "react";
import { Button, MarkedArea, SequenceView, Text, selectionIn, type TextMark } from "../../design";
import { useI18n } from "../i18n";
import type { ViewNode } from "../protocol";
import { useQuery } from "../state/context";
import { EmbedBody, useTabEnv } from "./embeds";
import { usePrinting } from "./printing";
import { useOpenHere } from "./view-nodes";

type SequenceNode = Extract<ViewNode, { type: "sequence" }>;

/** Sequences inside sequences (a book embedded in a book) go at most this deep; deeper ones list only their titles. */
export const MAX_SEQUENCE_DEPTH = 3;
/** A page parameter's length limit (D467). */
const MAX_PARAM = 1000;
const Depth = createContext(0);

/**
 * D487 §13 (K-d): a `sequence` view node — each item's resource shown as its embed view (with the item's `args`),
 * under the item's title, loaded only when near the view; the position event tells the page where the reader stopped.
 */
export function SequenceNodeView({
  node,
  onEvent,
  params,
  onParam,
}: {
  node: SequenceNode;
  onEvent?: (event: string, row: string) => void;
  /** The tab's page parameters (D553: `selectParam` holds the words the reader selected). */
  params?: Record<string, string>;
  onParam?: (name: string, value: string) => void;
}) {
  const { t } = useI18n();
  const depth = useContext(Depth);
  const printing = usePrinting();
  const openHere = useOpenHere();
  const byKey = new Map(node.items.map((x) => [x.key, x]));
  const renderContent = useCallback(
    (key: string) => {
      const it = byKey.get(key);
      if (!it?.resource) return null;
      const content = <ItemContent id={it.resource} args={it.args} level={it.level} />;
      // D553 (stage 5 §26): the reader's marks on the words; the outermost sequence only (where the reader reads).
      if (depth > 0) return content;
      return (
        <MarkedArea areaKey={key} marks={(it.marks ?? undefined) as TextMark[] | undefined} onOpenMark={(id) => openHere(`resource:${id}`)}>
          {content}
        </MarkedArea>
      );
    },
    // The items decide; the map is rebuilt with them.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [node.items, depth, openHere],
  );
  const renderActions = useCallback(
    (key: string) => {
      const id = byKey.get(key)?.resource;
      return id ? (
        <Button size="sm" variant="ghost" icon="arrow-up-right" onClick={() => openHere(`resource:${id}`)}>
          {t("sequence.open")}
        </Button>
      ) : null;
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [node.items, openHere, t],
  );
  // D553: the words the reader selected (in one item: the first the selection reaches) go into `selectParam`.
  const selectParam = depth === 0 && onParam ? (node.selectParam ?? null) : null;
  const held = selectParam ? (params?.[selectParam] ?? "") : "";
  const onSelectEnd = useCallback((root: HTMLElement) => {
    if (!selectParam || !onParam) return;
    let value = "";
    for (const el of root.querySelectorAll<HTMLElement>("[data-od-marked]")) {
      const q = selectionIn(el);
      if (!q) continue;
      // A page parameter is at most 1000 characters: very long selections keep their beginning.
      const v = { key: el.dataset["odMarked"] ?? "", ...q };
      while (JSON.stringify(v).length > MAX_PARAM && v.exact.length > 1) {
        v.exact = v.exact.slice(0, Math.floor(v.exact.length * 0.8));
        v.end = v.start + v.exact.length;
        v.suffix = "";
      }
      value = JSON.stringify(v);
      break;
    }
    if (value !== held) onParam(selectParam, value);
  }, [selectParam, onParam, held]);
  const event = node.positionEvent;
  const onPosition = useCallback((key: string) => (event && onEvent ? onEvent(event, key) : undefined), [event, onEvent]);
  if (depth >= MAX_SEQUENCE_DEPTH) {
    return (
      <>
        {node.items.map((x) => (
          <Text key={x.key} tone="muted">
            {x.title}
          </Text>
        ))}
      </>
    );
  }
  return (
    <Depth.Provider value={depth + 1}>
      <SequenceView
        label={node.id}
        items={node.items.map((x) => ({ key: x.key, title: x.title, level: x.level, book: x.book ?? undefined, pageBreak: x.pageBreak ?? undefined }))}
        printing={printing}
        toc={(node.toc ?? false) && depth === 0}
        mode={depth === 0 ? (node.mode ?? "scroll") : "scroll"}
        startKey={node.start ?? null}
        renderContent={renderContent}
        renderActions={renderActions}
        onPosition={event && onEvent && depth === 0 ? onPosition : undefined}
        labels={{
          toc: t("sequence.toc"),
          previous: t("sequence.previous"),
          next: t("sequence.next"),
          page: (n, total) => t("sequence.page", { n: String(n), total: String(total) }),
        }}
        onSelectEnd={selectParam ? onSelectEnd : undefined}
      />
    </Depth.Provider>
  );
}

/** One item's content: the resource's embed view, without the frame an embed has elsewhere. */
function ItemContent({ id, args, level }: { id: string; args?: unknown; level: number }) {
  const { t } = useI18n();
  const envId = useTabEnv();
  const q = useQuery((c) => (c.refs.embed ? c.refs.embed({ id, envId, args }) : Promise.resolve(null)), [id, envId, JSON.stringify(args ?? null)], [`resource:${id}`]);
  const e = q.data;
  if (!e)
    return (
      <span data-od-loading={q.error ? undefined : ""}>
        <Text tone="muted">{q.error ? t("embed.failed") : t("common.loading")}</Text>
      </span>
    );
  return <EmbedBody e={e} args={args} headingShift={level} place={{ refs: e.refs, envId, depth: 1, chain: [e.id] }} />;
}
