/**
 * How a table sizes its columns, the handles that resize them, and how a
 * table gets more room than the text column.
 *
 * Sizing:
 * - `auto`: the browser's table layout. None of the rest applies to it.
 * - `sheet`: a spreadsheet's. Columns fit their content between 64 and
 *   320 pixels, a cell keeps to one line and cuts its text off, and the
 *   cell being edited spreads over its neighbors.
 * - `document`: a word processor's "fit to window". The table is as wide
 *   as its room, columns share that width by their content, and a border
 *   moves between the two columns next to it.
 * - `content`: a column is as wide as its content up to 360 pixels, and
 *   longer text wraps. A small table stays small.
 *
 * Width, for when the host keeps text to a readable width:
 * - `grow`: a table wider than the text column grows into the margins on
 *   both sides as far as it needs, up to the editor's width.
 * - `fit`: a table is as wide as the text column, and its columns share
 *   that width the way `document` shares it.
 *
 * Each table has a button that switches it between the two, and one that
 * opens it over the page. Escape, the button or a click beside it closes
 * it. Dragging the border at a column's right sets its width, and a
 * double click gives it back to the automatic sizing.
 */
import { StateEffect, StateField } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import type { FolioHost } from './host';
import { icon as draw } from './icons';
import { indent } from './looks';

export type TableSizing = 'auto' | 'sheet' | 'document' | 'content';
export type TableWidth = 'grow' | 'fit';

/** How the user laid out one table, for the host to keep. `widths` holds
 *  pixels and `shares` parts of the table's width, with `null` for a
 *  column that sizes itself. A table uses `shares` while it shares its
 *  room by content, and `widths` otherwise. `fit` is unset while the
 *  table follows the editor's width setting. */
export interface TableLayout {
  widths: (number | null)[];
  shares: (number | null)[];
  fit?: boolean;
}

interface Settings extends TableLayout {
  open: boolean;
}

const unset: Settings = { widths: [], shares: [], open: false };

interface Edges {
  from: number;
  to: number;
  /** The table's place among the note's tables, from 0. */
  index: number;
}

const setTable = StateEffect.define<{ from: number; to: number; settings: Settings }>({
  map: (value, changes) => ({ ...value, from: changes.mapPos(value.from, 1), to: changes.mapPos(value.to, -1) })
});

/** What the user set on tables in this view, by where each starts. */
export const tableSettings = StateField.define<ReadonlyMap<number, Settings>>({
  create: () => new Map(),
  update(value, tr) {
    let next = value;
    if (tr.docChanged && value.size > 0) {
      next = new Map([...value].map(([at, settings]) => [tr.changes.mapPos(at, 1), settings]));
    }
    for (const effect of tr.effects) {
      if (!effect.is(setTable)) continue;
      const { from, to, settings } = effect.value;
      const map = new Map([...next].filter(([at]) => at < from || at >= to));
      map.set(from, settings);
      next = map;
    }
    return next;
  }
});

/** What the user set on a table in this view, or else what the host kept
 *  from an earlier time. */
function stored({ view, host }: Sizer, { from, to, index }: Edges): Settings {
  for (const [at, settings] of view.state.field(tableSettings, false) ?? []) {
    if (at >= from && at < to) return settings;
  }
  const kept = host.loadTable(index);
  if (!kept) return unset;
  return { widths: kept.widths ?? [], shares: kept.shares ?? [], fit: kept.fit, open: false };
}

interface Sizer {
  sizing: Exclude<TableSizing, 'auto'>;
  /** Whether a table the user did not switch fits the text column. */
  fit: boolean;
  host: Required<FolioHost>;
  view: EditorView;
  /** The widget's DOM, in the text column. */
  wrap: HTMLElement;
  /** The box that floats over the page when the table is open. */
  frame: HTMLElement;
  /** The box that scrolls the table and holds its handles. */
  scroller: HTMLElement;
  table: HTMLTableElement;
  cols: HTMLTableColElement[];
  layer: HTMLElement;
  handles: HTMLElement[];
  buttons: HTMLElement;
  fitButton: HTMLButtonElement;
  openButton: HTMLButtonElement;
  /** Where the block handle stands: left of the table at its header row,
   *  or above it while the header row shows its own control there. */
  anchor: HTMLElement;
  edges(): Edges | undefined;
  /** Whether the columns share the table's room, as last laid out. */
  share: boolean;
  pending: boolean;
  /** A drag sets the widths, and sizing again would undo it. */
  dragging: boolean;
  observer: ResizeObserver;
  /** The width of the editor's text the table was last sized for. */
  column: number;
}

const sizers = new WeakMap<HTMLElement, Sizer>();

const narrowest = 48;

/** Give a new table's DOM its columns, resize handles and buttons. */
export function prepare(
  view: EditorView,
  wrap: HTMLElement,
  table: HTMLTableElement,
  columns: number,
  context: { sizing: TableSizing; width: TableWidth; host: Required<FolioHost> },
  edges: () => Edges | undefined
) {
  const { sizing, width, host } = context;
  if (sizing === 'auto') return;
  wrap.classList.add('cm-folio-table-sized', `cm-folio-table-${sizing}`);
  const group = document.createElement('colgroup');
  const cols = Array.from({ length: columns }, () => group.appendChild(document.createElement('col')));
  table.prepend(group);
  const frame = document.createElement('div');
  frame.className = 'cm-folio-table-frame';
  const scroller = document.createElement('div');
  scroller.className = 'cm-folio-table-scroller';
  const layer = document.createElement('div');
  layer.className = 'cm-folio-table-handles';
  scroller.append(table, layer);
  const buttons = document.createElement('div');
  buttons.className = 'cm-folio-table-buttons';
  const anchor = document.createElement('div');
  anchor.className = 'cm-folio-handle-place';
  frame.append(scroller, buttons, anchor);
  wrap.appendChild(frame);
  const button = (name: string, action: () => void) => {
    const element = buttons.appendChild(document.createElement('button'));
    element.type = 'button';
    element.className = `cm-folio-table-room cm-folio-table-${name}`;
    element.addEventListener('mousedown', (event) => event.preventDefault());
    element.addEventListener('click', action);
    return element;
  };
  // The room a table gets changes after it is drawn, such as when a font
  // loads, a pane opens next to the editor or the text gets narrower.
  const observer = new ResizeObserver((entries) => {
    const text = entries.find((entry) => entry.target === view.contentDOM);
    if (entries.length === 1 && text && text.contentRect.width === sizer.column) return;
    resize(wrap);
  });
  const sizer: Sizer = {
    sizing,
    fit: width === 'fit',
    host,
    view,
    wrap,
    frame,
    scroller,
    table,
    cols,
    layer,
    handles: [],
    buttons,
    anchor,
    fitButton: button('fit', () => store(sizer, (settings) => (settings.fit = !(settings.fit ?? sizer.fit)))),
    openButton: button('open', () => store(sizer, (settings) => (settings.open = !settings.open))),
    edges,
    share: false,
    pending: false,
    dragging: false,
    observer,
    column: view.contentDOM.clientWidth
  };
  observer.observe(wrap);
  observer.observe(table);
  observer.observe(view.contentDOM);
  for (let column = 0; column < columns; column++) {
    const handle = document.createElement('div');
    handle.className = 'cm-folio-table-resize';
    handle.title = 'Drag to resize, double-click to fit';
    handle.addEventListener('mousedown', (event) => event.preventDefault());
    handle.addEventListener('pointerdown', (event) => drag(sizer, column, event));
    handle.addEventListener('dblclick', () => reset(sizer, column));
    layer.appendChild(handle);
    sizer.handles.push(handle);
  }
  const backdrop = document.createElement('div');
  backdrop.className = 'cm-folio-table-backdrop';
  backdrop.addEventListener('mousedown', (event) => {
    event.preventDefault();
    store(sizer, (settings) => (settings.open = false));
  });
  wrap.appendChild(backdrop);
  frame.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || event.defaultPrevented || !wrap.classList.contains('cm-folio-table-open')) return;
    event.preventDefault();
    store(sizer, (settings) => (settings.open = false));
  });
  sizers.set(wrap, sizer);
}

/** Stop watching a table that is gone. */
export function release(wrap: HTMLElement) {
  const sizer = sizers.get(wrap);
  if (!sizer) return;
  sizer.observer.disconnect();
  sizers.delete(wrap);
  wrap.classList.remove('cm-folio-table-open');
}

/** Size the table again once the current update is drawn. */
export function resize(wrap: HTMLElement) {
  const sizer = sizers.get(wrap);
  if (!sizer || sizer.pending || sizer.dragging) return;
  sizer.pending = true;
  queueMicrotask(() => {
    sizer.pending = false;
    if (wrap.isConnected) layout(sizer);
  });
}

/** A drawn cell's content in a box that cuts it off with an ellipsis. */
export function clip(nodes: Node[]): HTMLElement {
  const box = document.createElement('div');
  box.className = 'cm-folio-cell-clip';
  box.append(...nodes);
  return box;
}

function layout(sizer: Sizer) {
  const edges = sizer.edges();
  if (!edges) return;
  const settings = stored(sizer, edges);
  sizer.column = sizer.view.contentDOM.clientWidth;
  const { open } = settings;
  const fit = settings.fit ?? sizer.fit;
  show(sizer, open);
  // An open table has all the room it needs, so it does not fit.
  sizer.share = sizer.sizing === 'document' || (fit && !open);
  // A table that shares its room has no border to drag at its right edge.
  sizer.handles.at(-1)?.toggleAttribute('hidden', sizer.share);
  const content = measure(sizer);
  const natural = sizer.sizing === 'document' ? content : pixels(sizer.sizing, content, settings.widths);
  // A table in a callout stays in the callout's box.
  const inside = open || sizer.wrap.classList.contains('cm-folio-callout');
  if (inside || fit) extend(sizer, 0, inside);
  else {
    // The table's own width with its borders and the handle on its right
    // edge, against the width of the text.
    const need = sum(natural) + 8 - (sizer.wrap.getBoundingClientRect().width - margins(sizer));
    extend(sizer, need <= 0 ? 0 : sizer.share ? Infinity : need, false);
  }
  panel(sizer, open ? sum(natural) : undefined);
  apply(sizer, sizer.share ? shares(sizer, natural, settings.shares) : natural);
  // Whether the table scrolls down shows once it has its widths.
  if (open) panel(sizer, sum(natural));
  place(sizer);
  label(sizer, open, fit);
}

function margins({ wrap }: Sizer) {
  return -(parseFloat(wrap.style.marginLeft || '0') + parseFloat(wrap.style.marginRight || '0'));
}

/** Let the table reach `by` pixels into the margins beside the text, half
 *  on each side where there is room, or as far as it can. Unless the
 *  table is `inside` a box of its own, the table lines up with the text
 *  and its frame reaches into the margins by its padding, where the row
 *  controls, the block handle and the buttons stand. */
function extend(sizer: Sizer, by: number, inside: boolean) {
  const { wrap, frame, table, view } = sizer;
  const text = view.contentDOM.getBoundingClientRect();
  const style = getComputedStyle(view.contentDOM);
  const scroller = view.scrollDOM.getBoundingClientRect();
  const start = scroller.left + view.scrollDOM.clientLeft;
  const end = start + view.scrollDOM.clientWidth;
  // The margins beside the text, less a little air at the editor's edges.
  const room = {
    left: Math.max(0, text.left + parseFloat(style.paddingLeft) - start - 4),
    right: Math.max(0, end - (text.right - parseFloat(style.paddingRight)) - 4)
  };
  const gutter = inside ? 0 : 24;
  let [left, right] = [0, 0];
  if (by > 0) {
    const reach = { left: Math.max(0, room.left - gutter), right: Math.max(0, room.right - gutter) };
    left = Math.min(by / 2, reach.left);
    right = Math.min(by - left, reach.right);
    left = Math.min(by - right, reach.left);
  }
  wrap.style.marginLeft = left ? `${-left}px` : '';
  wrap.style.marginRight = right ? `${-right}px` : '';
  const hang = { left: Math.min(gutter, room.left), right: Math.min(gutter, room.right) };
  frame.style.marginLeft = hang.left ? `${-hang.left}px` : '';
  frame.style.marginRight = hang.right ? `${-hang.right}px` : '';
  wrap.classList.toggle('cm-folio-table-wide', left + right > 0);
  // A table narrower than the room it was given stands in its middle.
  table.style.marginInline = left + right > 0 ? 'auto' : '';
}

/** Make an open table's panel as wide as the table's content needs. The
 *  stylesheet keeps it inside the window. */
function panel({ frame, scroller }: Sizer, table: number | undefined) {
  if (table === undefined) {
    frame.style.width = '';
    return;
  }
  const outer = getComputedStyle(frame);
  const inner = getComputedStyle(scroller);
  const padding = (style: CSSStyleDeclaration) => parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
  // The table's outer borders.
  const width = table + padding(outer) + padding(inner) + 2;
  frame.style.width = `${width}px`;
  // A vertical scrollbar takes its width from the table's room.
  const bar = scroller.offsetWidth - scroller.clientWidth;
  if (bar > 0) frame.style.width = `${width + bar}px`;
}

/** Open the table over the page or put it back, keeping its place in the
 *  text as tall as it was. */
function show({ wrap, frame, openButton }: Sizer, open: boolean) {
  if (open === wrap.classList.contains('cm-folio-table-open')) return;
  wrap.style.height = open ? `${wrap.getBoundingClientRect().height}px` : '';
  wrap.classList.toggle('cm-folio-table-open', open);
  // Escape closes the table from inside it.
  if (open && !frame.contains(document.activeElement)) openButton.focus({ preventScroll: true });
}

/** Scroll an open table's box to show `cell`. */
export function reveal(wrap: HTMLElement, cell: HTMLElement) {
  const scroller = sizers.get(wrap)?.scroller;
  if (!scroller) return;
  const box = scroller.getBoundingClientRect();
  const rect = cell.getBoundingClientRect();
  const style = getComputedStyle(scroller);
  const by = (start: number, end: number, from: number, to: number) =>
    start < from ? start - from : end > to ? Math.min(end - to, start - from) : 0;
  const top = box.top + scroller.clientTop;
  const left = box.left + scroller.clientLeft;
  const pad = (side: string) => parseFloat(style.getPropertyValue(`padding-${side}`));
  scroller.scrollTop += by(rect.top, rect.bottom, top + pad('top'), top + scroller.clientHeight - pad('bottom'));
  scroller.scrollLeft += by(rect.left, rect.right, left + pad('left'), left + scroller.clientWidth - pad('right'));
}

/** Move the widths the user set along with a column the table menu adds,
 *  moves or deletes at `column`. */
export function reshape(wrap: HTMLElement, action: string, column: number) {
  const sizer = sizers.get(wrap);
  if (!sizer) return;
  const remap = (values: (number | null)[]) => {
    const next = [...values];
    const swap = (a: number, b: number) => b >= 0 && b < next.length && ([next[a], next[b]] = [next[b], next[a]]);
    if (action === 'InsertColumnLeft') next.splice(column, 0, null);
    else if (action === 'InsertColumnRight') next.splice(column + 1, 0, null);
    else if (action === 'DeleteColumn') next.splice(column, 1);
    else if (action === 'MoveColumnLeft') swap(column, column - 1);
    else if (action === 'MoveColumnRight') swap(column, column + 1);
    return next;
  };
  store(sizer, (settings) => {
    settings.widths = remap(settings.widths);
    settings.shares = remap(settings.shares);
  });
}

/** CodeMirror's scroller is a stacking context, which would keep an open
 *  table under whatever the host draws over the editor. CodeMirror sets
 *  the editor's classes anew when it updates, so the class goes through
 *  it. */
export const liftOpen = EditorView.editorAttributes.compute([tableSettings], (state) => {
  const open = [...(state.field(tableSettings, false)?.values() ?? [])].some((settings) => settings.open);
  return { class: open ? 'cm-folio-table-lifted' : '' };
});

function label({ fitButton, openButton }: Sizer, open: boolean, fit: boolean) {
  if (fit) name(fitButton, 'unfold-horizontal', 'Size columns by their content');
  else name(fitButton, 'fold-horizontal', 'Fit to the text width');
  if (open) name(openButton, 'x', 'Close');
  else name(openButton, 'maximize-2', 'Open big');
}

function name(button: HTMLButtonElement, icon: string, title: string) {
  if (button.dataset.icon === icon) return;
  button.dataset.icon = icon;
  button.title = title;
  button.setAttribute('aria-label', title);
  button.replaceChildren(draw(icon)!);
}

/** How wide each column's content is on one line. */
function measure({ table, cols }: Sizer): number[] {
  table.classList.add('cm-folio-table-measure');
  const header = table.rows[0];
  const widths = cols.map((_, column) => Math.ceil(header?.cells[column]?.getBoundingClientRect().width ?? 0));
  table.classList.remove('cm-folio-table-measure');
  return widths;
}

/** The room the table has inside its scroller. */
function room({ scroller }: Sizer) {
  const style = getComputedStyle(scroller);
  return scroller.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
}

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);

function pixels(sizing: 'sheet' | 'content', content: number[], given: TableLayout['widths']): number[] {
  if (sizing === 'sheet') return content.map((width, i) => given[i] ?? Math.min(Math.max(width, 64), 320));
  return content.map((width, i) => given[i] ?? Math.min(width, 360));
}

/** A word processor: the columns the user sized keep their share, and the
 *  others share the rest. When their content fits, each grows by its
 *  content. When it does not, a column narrower than an even share keeps
 *  its content's width, and the wider ones split what is left evenly, so
 *  short values stay on one line and long text wraps. */
function shares(sizer: Sizer, content: number[], given: TableLayout['shares']): number[] {
  const width = room(sizer);
  const widths = content.map((_, i) => (given[i] == null ? NaN : given[i]! * width));
  const open = content.map((_, i) => i).filter((i) => Number.isNaN(widths[i]));
  let free = Math.max(0, width - sum(widths.filter((value) => !Number.isNaN(value))));
  const want = sum(open.map((i) => content[i]));
  if (want <= free) {
    for (const i of open) widths[i] = want > 0 ? (content[i] * free) / want : free / open.length;
    return widths;
  }
  const left = [...open].sort((a, b) => content[a] - content[b]);
  while (left.length > 0 && content[left[0]] <= free / left.length) {
    const i = left.shift()!;
    widths[i] = content[i];
    free -= content[i];
  }
  for (const i of left) widths[i] = free / left.length;
  return widths;
}

function apply(sizer: Sizer, widths: number[], width = room(sizer)) {
  const { table, cols } = sizer;
  const total = sum(widths);
  const share = sizer.share && total <= width + 1;
  cols.forEach((col, i) => (col.style.width = share ? `${(widths[i] / width) * 100}%` : `${widths[i]}px`));
  table.style.width = share ? '100%' : `${total}px`;
  table.style.minWidth = '0';
}

/** Put the handles on the columns' right borders. A spreadsheet has them
 *  only in its header. */
function place({ sizing, wrap, frame, scroller, table, layer, handles, buttons, anchor }: Sizer) {
  const header = table.rows[0];
  if (!header) return;
  const outer = frame.getBoundingClientRect();
  const inner = table.getBoundingClientRect();
  const above = inner.top - outer.top - frame.clientTop;
  const row = `${above}px`;
  const edge = scroller.getBoundingClientRect().left + scroller.clientLeft + parseFloat(getComputedStyle(scroller).paddingLeft);
  const corner = header.querySelector('.cm-folio-table-row') !== null;
  anchor.style.top = corner ? '0' : row;
  anchor.style.height = `${corner ? above : header.getBoundingClientRect().height}px`;
  anchor.style.left = `${Math.max(inner.left, edge) - outer.left - frame.clientLeft}px`;
  // The buttons stand right of the table, and at the frame's edge when
  // the table is wider. An open table has them in its corner.
  const open = wrap.classList.contains('cm-folio-table-open');
  const at = Math.min(inner.right - outer.left + 6, frame.clientWidth - buttons.offsetWidth);
  buttons.style.top = open ? '' : row;
  buttons.style.left = open ? '' : `${at}px`;
  buttons.style.right = open ? '' : 'auto';
  const box = scroller.getBoundingClientRect();
  const left = box.left + scroller.clientLeft - scroller.scrollLeft;
  const top = table.getBoundingClientRect().top;
  layer.style.left = '0';
  layer.style.top = `${top - box.top - scroller.clientTop + scroller.scrollTop}px`;
  layer.style.height = `${(sizing === 'sheet' ? header : table).getBoundingClientRect().height}px`;
  handles.forEach((handle, i) => {
    const cell = header.cells[i];
    if (cell) handle.style.left = `${cell.getBoundingClientRect().right - left}px`;
  });
}

function drag(sizer: Sizer, column: number, event: PointerEvent) {
  if (event.button !== 0) return;
  event.preventDefault();
  const handle = sizer.handles[column];
  handle.setPointerCapture(event.pointerId);
  const header = sizer.table.rows[0];
  const start = sizer.cols.map((_, i) => header.cells[i].getBoundingClientRect().width);
  const width = room(sizer);
  const x = event.clientX;
  let widths = start;
  sizer.dragging = true;
  sizer.wrap.classList.add('cm-folio-table-resizing');
  handle.classList.add('cm-folio-table-resize-active');
  const move = (event: PointerEvent) => {
    const by = event.clientX - x;
    widths = [...start];
    // Columns fitted narrower than the usual least width keep room to move.
    if (sizer.share) {
      const pair = start[column] + start[column + 1];
      const least = Math.min(narrowest, pair / 4);
      widths[column] = Math.min(Math.max(start[column] + by, least), pair - least);
      widths[column + 1] = pair - widths[column];
    } else widths[column] = Math.max(Math.min(narrowest, start[column]), start[column] + by);
    apply(sizer, widths, width);
    place(sizer);
  };
  const end = () => {
    handle.removeEventListener('pointermove', move);
    handle.removeEventListener('pointerup', end);
    handle.removeEventListener('pointercancel', end);
    sizer.dragging = false;
    sizer.wrap.classList.remove('cm-folio-table-resizing');
    handle.classList.remove('cm-folio-table-resize-active');
    if (widths === start) return;
    store(sizer, (settings) => {
      if (!sizer.share) settings.widths[column] = widths[column];
      else for (const i of [column, column + 1]) settings.shares[i] = widths[i] / width;
    });
  };
  handle.addEventListener('pointermove', move);
  handle.addEventListener('pointerup', end);
  handle.addEventListener('pointercancel', end);
}

function reset(sizer: Sizer, column: number) {
  store(sizer, (settings) => {
    if (!sizer.share) settings.widths[column] = null;
    else settings.shares[column] = settings.shares[column + 1] = null;
  });
}

function store(sizer: Sizer, change: (settings: Settings) => void) {
  const edges = sizer.edges();
  if (!edges) return;
  const before = stored(sizer, edges);
  const fill = (values: (number | null)[]) => sizer.cols.map((_, i) => values[i] ?? null);
  const settings: Settings = { ...before, widths: fill(before.widths), shares: fill(before.shares) };
  change(settings);
  sizer.view.dispatch({ effects: setTable.of({ from: edges.from, to: edges.to, settings }) });
  const { widths, shares, fit } = settings;
  const sized = [...widths, ...shares].some((value) => value !== null);
  sizer.host.saveTable(edges.index, sized || fit !== undefined ? { widths, shares, fit } : undefined);
  layout(sizer);
}

export const sizingTheme = EditorView.baseTheme({
  // The scroller takes the wrap's padding, where the row and column
  // controls stand, so it does not cut them off.
  '.cm-folio-table-wrap.cm-folio-table-sized': { position: 'relative', overflow: 'visible', paddingLeft: '0' },
  '.cm-folio-table-wrap.cm-folio-table-sized.cm-folio-quoted': { paddingLeft: indent },
  // In a callout the gutter stays inside the box, in front of the table.
  '.cm-folio-table-wrap.cm-folio-table-sized.cm-folio-quoted.cm-folio-callout': {
    paddingLeft: `calc(${indent} - 24px)`
  },
  '.cm-folio-table-wrap.cm-folio-table-sized:not(.cm-folio-callout-first)': { paddingTop: '0' },
  '.cm-folio-table-wrap.cm-folio-table-sized:not(.cm-folio-callout-last)': { paddingBottom: '0' },
  '.cm-folio-table-frame': { position: 'relative' },
  '.cm-folio-table-scroller': {
    position: 'relative',
    padding: '24px 24px 4px',
    // A table in the text scrolls only sideways. With `overflow-x` alone,
    // anything a pixel below it would add an empty vertical scrollbar.
    overflowX: 'auto',
    overflowY: 'hidden',
    contain: 'inline-size'
  },
  '.cm-folio-table-sized .cm-folio-table': { tableLayout: 'fixed' },
  // A cell's editor content is a flex item, which would stay as wide as
  // its longest word, such as an address, and spill out of its column.
  '.cm-folio-table-sized .cm-folio-cell .cm-content': { minWidth: '0' },
  // Measuring lays the table out as wide as its content on one line.
  '.cm-folio-table-measure': {
    tableLayout: 'auto !important',
    width: 'max-content !important',
    minWidth: '0 !important'
  },
  '.cm-folio-table-measure col': { width: 'auto !important' },
  '.cm-folio-table-measure .cm-folio-cell, .cm-folio-table-measure .cm-lineWrapping': {
    whiteSpace: 'nowrap !important'
  },
  '.cm-folio-table-handles': { position: 'absolute', width: '0', pointerEvents: 'none', zIndex: '3' },
  '.cm-folio-table-resize': {
    position: 'absolute',
    top: '0',
    bottom: '0',
    width: '9px',
    marginLeft: '-5px',
    cursor: 'col-resize',
    pointerEvents: 'auto',
    touchAction: 'none'
  },
  '.cm-folio-table-resize:hover, .cm-folio-table-resize-active': {
    background:
      'linear-gradient(to right, transparent 3px, var(--folio-accent, #2563eb) 3px, var(--folio-accent, #2563eb) 6px, transparent 6px)'
  },
  '.cm-folio-table-resizing, .cm-folio-table-resizing *': { cursor: 'col-resize !important', userSelect: 'none' },
  '.cm-folio-cell-clip': { overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' },
  // Beside the header row, in the frame's padding right of the table.
  '.cm-folio-table-buttons': {
    position: 'absolute',
    top: '24px',
    right: '0',
    zIndex: '5',
    display: 'flex',
    flexDirection: 'column',
    gap: '2px'
  },
  '.cm-folio-table-room': {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    width: '18px',
    height: '18px',
    padding: '0',
    border: '1px solid var(--folio-border, rgba(127, 127, 127, 0.35))',
    borderRadius: '4px',
    background: 'var(--folio-surface, #fff)',
    color: 'inherit',
    cursor: 'pointer',
    opacity: '0.5'
  },
  '.cm-folio-table-wrap:hover .cm-folio-table-room, .cm-folio-table-room:focus-visible, .cm-folio-table-open .cm-folio-table-room':
    { opacity: '1' },
  '.cm-folio-table-room:hover': { background: 'var(--folio-highlight, rgba(37, 99, 235, 0.12))' },
  '.cm-folio-table-room .cm-folio-icon': { width: '14px', height: '14px' },
  // An open table floats over the page and scrolls both ways inside.
  '&.cm-folio-table-lifted > .cm-scroller': { zIndex: 'auto !important' },
  '.cm-folio-table-backdrop': { display: 'none' },
  '.cm-folio-table-open .cm-folio-table-backdrop': {
    display: 'block',
    position: 'fixed',
    inset: '0',
    zIndex: '14',
    background: 'rgba(0, 0, 0, 0.4)'
  },
  // The panel stands in the middle of the window, as big as the table up
  // to the window's size less a gap.
  '.cm-folio-table-open .cm-folio-table-frame': {
    '--folio-table-gap': 'max(8px, min(4vw, 32px))',
    position: 'fixed',
    inset: '0',
    margin: 'auto',
    boxSizing: 'border-box',
    height: 'fit-content',
    maxWidth: 'calc(100% - 2 * var(--folio-table-gap))',
    maxHeight: 'calc(100% - 2 * var(--folio-table-gap))',
    zIndex: '15',
    display: 'flex',
    flexDirection: 'column',
    // The close button has a strip of its own above the scroller, so the
    // scrollbars and the scrolled table stay clear of it.
    padding: '28px 0 0',
    overflow: 'hidden',
    background: 'var(--folio-surface, #fff)',
    borderRadius: '8px',
    boxShadow: '0 12px 40px rgba(0, 0, 0, 0.3)'
  },
  // The same gap on every side, wide enough for the row and column
  // controls.
  '.cm-folio-table-open .cm-folio-table-scroller': {
    padding: '24px',
    flex: '0 1 auto',
    minHeight: '0',
    overflow: 'auto',
    overscrollBehavior: 'contain'
  },
  // A dialog's close button in the corner, without the frame of the
  // table's controls.
  '.cm-folio-table-open .cm-folio-table-buttons': { top: '3px', right: '3px' },
  '.cm-folio-table-open .cm-folio-table-fit': { display: 'none' },
  '.cm-folio-handle-place': { position: 'absolute', left: '0', width: '0', pointerEvents: 'none' },
  '.cm-folio-table-open .cm-folio-table-room': {
    width: '22px',
    height: '22px',
    border: 'none',
    background: 'transparent',
    opacity: '0.6'
  },
  '.cm-folio-table-open .cm-folio-table-room:hover': {
    opacity: '1',
    background: 'var(--folio-highlight, rgba(37, 99, 235, 0.12))'
  },
  // The cell being edited lies over its neighbors, as wide as its text up
  // to 32em, and grows down when the text is longer. CodeMirror makes an
  // editor's position relative with `!important`.
  '.cm-folio-table-sheet .cm-folio-cell-active': { outline: 'none' },
  '.cm-folio-table-sheet .cm-folio-cell-active > .cm-editor': {
    position: 'absolute !important',
    left: '0',
    top: '0',
    zIndex: '4',
    boxSizing: 'border-box',
    minWidth: '100%',
    minHeight: '100%',
    width: 'max-content',
    maxWidth: 'max(100%, 32em)',
    padding: '4px 8px',
    background: 'var(--folio-surface, #fff)',
    outline: '2px solid var(--folio-accent, #2563eb) !important',
    outlineOffset: '-2px',
    boxShadow: '0 2px 8px rgba(0, 0, 0, 0.15)'
  },
  // The cell being edited counts too, or its column would narrow when the
  // cell is picked. This comes after the rule above to win over it.
  '.cm-folio-table-measure .cm-folio-cell-active > .cm-editor': {
    position: 'static !important',
    width: 'auto',
    minWidth: '0',
    maxWidth: 'none',
    padding: '0'
  }
});
