import { useState } from "react";
import { Button } from "./button";
import { IconButton } from "./icon-button";
import { Input } from "./input";
import { Popover } from "./popover";
import { Select } from "./select";
import "./table-controls.css";

/** One condition of a table whose rows another system pages, sorts and filters (stage 4.5 §12.1). */
export interface TableFilterValue {
  column: string;
  op: string;
  /** Absent for `empty` / `notEmpty`; two values for `between`; a list for `in`. */
  value?: string | string[];
}

export interface TableFilterColumn {
  column: string;
  label: string;
  /** Comparisons this column allows: `eq`, `ne`, `in`, `empty`, `notEmpty`, `contains`, `between`. */
  operators: string[];
  /** Values to pick from (for `eq`, `ne`, `in`); free text without. */
  values?: Array<{ value: string; label: string }>;
}

export interface TableFilterBarProps {
  columns: TableFilterColumn[];
  filters: TableFilterValue[];
  onChange: (filters: TableFilterValue[]) => void;
  /** Words: the operators, "add filter", "apply", "remove", "and". */
  words: { op: Record<string, string>; add: string; apply: string; remove: string; value: string; to: string };
  disabled?: boolean;
}

const NO_VALUE = ["empty", "notEmpty"];

function text(f: TableFilterValue, cols: TableFilterColumn[], words: TableFilterBarProps["words"]): string {
  const col = cols.find((c) => c.column === f.column);
  const name = col?.label ?? f.column;
  const shown = (v: string) => col?.values?.find((x) => x.value === v)?.label ?? v;
  const op = words.op[f.op] ?? f.op;
  if (NO_VALUE.includes(f.op)) return `${name} ${op}`;
  if (Array.isArray(f.value)) return f.op === "between" ? `${name} ${op} ${shown(f.value[0] ?? "")} ${words.to} ${shown(f.value[1] ?? "")}` : `${name} ${op} ${f.value.map(shown).join(", ")}`;
  return `${name} ${op} ${shown(f.value ?? "")}`;
}

/** The conditions above a server-paged table: one chip each (click × to remove) and “Add filter”. */
export function TableFilterBar({ columns, filters, onChange, words, disabled }: TableFilterBarProps) {
  const [open, setOpen] = useState(false);
  const [column, setColumn] = useState(columns[0]?.column ?? "");
  const col = columns.find((c) => c.column === column) ?? columns[0];
  const [op, setOp] = useState(col?.operators[0] ?? "eq");
  const [a, setA] = useState("");
  const [b, setB] = useState("");
  if (columns.length === 0) return null;
  const ready = NO_VALUE.includes(op) || (a !== "" && (op !== "between" || b !== ""));
  const add = () => {
    const value = NO_VALUE.includes(op) ? undefined : op === "between" ? [a, b] : op === "in" ? a.split(",").map((s) => s.trim()).filter(Boolean) : a;
    onChange([...filters, { column: col!.column, op, ...(value === undefined ? {} : { value }) }]);
    setA("");
    setB("");
    setOpen(false);
  };
  const valueInput = (v: string, set: (s: string) => void, label: string) =>
    col?.values && op !== "contains" ? (
      <Select size="sm" aria-label={label} value={v} options={col.values} onValueChange={set} />
    ) : (
      <Input size="sm" aria-label={label} value={v} onChange={(e) => set(e.target.value)} />
    );
  return (
    <div className="od-table-filters" role="group" aria-label={words.add}>
      {filters.map((f, i) => (
        <span key={i} className="od-table-filters__chip">
          <span className="od-table-filters__text">{text(f, columns, words)}</span>
          <IconButton icon="x" size="sm" label={words.remove} disabled={disabled} onClick={() => onChange(filters.filter((_, j) => j !== i))} />
        </span>
      ))}
      <Popover
        open={open}
        onOpenChange={setOpen}
        label={words.add}
        trigger={
          <Button size="sm" icon="list-filter" variant="ghost" disabled={disabled}>
            {words.add}
          </Button>
        }
      >
        <div className="od-table-filters__form">
          <Select
            size="sm"
            aria-label={words.add}
            value={col?.column}
            options={columns.map((c) => ({ value: c.column, label: c.label }))}
            onValueChange={(c) => {
              setColumn(c);
              setOp(columns.find((x) => x.column === c)?.operators[0] ?? "eq");
            }}
          />
          <Select size="sm" aria-label={words.op.eq ?? "op"} value={op} options={(col?.operators ?? []).map((o) => ({ value: o, label: words.op[o] ?? o }))} onValueChange={setOp} />
          {!NO_VALUE.includes(op) && valueInput(a, setA, words.value)}
          {op === "between" && valueInput(b, setB, words.to)}
          <Button size="sm" variant="primary" disabled={!ready} onClick={add}>
            {words.apply}
          </Button>
        </div>
      </Popover>
    </div>
  );
}

export interface TablePagerProps {
  offset: number;
  limit: number;
  /** Absent when the other system does not say. */
  total?: number;
  /** Rows on this page. */
  shown: number;
  onPage: (offset: number) => void;
  /** “{from}–{to} of {total}”, “{from}–{to}”, previous, next. */
  words: { range: (from: number, to: number, total?: number) => string; previous: string; next: string };
  busy?: boolean;
}

/** Below a server-paged table: which rows these are, previous and next page. */
export function TablePager({ offset, limit, total, shown, onPage, words, busy }: TablePagerProps) {
  const from = shown === 0 ? 0 : offset + 1;
  const to = offset + shown;
  const more = total === undefined ? shown >= limit : to < total;
  return (
    <div className="od-table-pager" aria-busy={busy || undefined}>
      <span className="od-table-pager__range">{words.range(from, to, total)}</span>
      <IconButton icon="chevron-left" size="sm" label={words.previous} disabled={busy || offset === 0} onClick={() => onPage(Math.max(0, offset - limit))} />
      <IconButton icon="chevron-right" size="sm" label={words.next} disabled={busy || !more} onClick={() => onPage(offset + limit)} />
    </div>
  );
}
