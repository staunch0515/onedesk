import type { DataGridSort, TableFilterValue } from "../../design";
import type { ViewNode } from "../protocol";
import type { TableFilter, TableSort } from "../protocol/generated";

type TableNode = Extract<ViewNode, { type: "table" }>;

/** Stage 4.5 §12.1 (D563): what the shell puts in a server-paged table's `queryParam` (always written the same way). */
export interface TableQuery {
  offset: number;
  sorts: TableSort[];
  filters: TableFilter[];
}

export const queryText = (q: TableQuery): string =>
  JSON.stringify({ offset: q.offset, sorts: q.sorts.map((s) => ({ column: s.column, asc: s.asc })), filters: q.filters.map((f) => ({ column: f.column, op: f.op, ...(f.value === undefined || f.value === null ? {} : { value: f.value }) })) });

/** The query the rows on screen answer (as the page said). */
export const shownQuery = (node: TableNode): TableQuery => ({ offset: node.paging?.offset ?? 0, sorts: node.sorts ?? [], filters: node.filters ?? [] });

/** The person asked for other rows and the page has not answered yet: keep showing the old ones, marked busy. */
export function waiting(node: TableNode, params: Record<string, string> | undefined): boolean {
  const asked = node.queryParam ? params?.[node.queryParam] : undefined;
  return asked !== undefined && asked !== "" && asked !== queryText(shownQuery(node));
}

export const gridSort = (sorts: TableSort[]): DataGridSort => (sorts[0] ? { key: sorts[0].column, direction: sorts[0].asc ? "asc" : "desc" } : null);
export const fromGridSort = (s: DataGridSort): TableSort[] => (s ? [{ column: s.key, asc: s.direction === "asc" }] : []);

/** Filters as the filter bar holds them (text values) and back. */
export const barFilters = (filters: TableFilter[]): TableFilterValue[] =>
  filters.map((f) => ({ column: f.column, op: f.op, ...(f.value === undefined || f.value === null ? {} : { value: Array.isArray(f.value) ? f.value.map(String) : String(f.value) }) }));
export const fromBarFilters = (filters: TableFilterValue[]): TableFilter[] =>
  filters.map((f) => ({ column: f.column, op: f.op as TableFilter["op"], ...(f.value === undefined ? {} : { value: f.value }) }));
