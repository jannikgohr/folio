/**
 * How a table sizes its columns, and the handles that resize them. A
 * prototype: each way follows another kind of editor.
 *
 * - `auto`: the browser's table layout, as before.
 * - `sheet`: a spreadsheet's. Columns fit their content between 64 and
 *   320 pixels, a cell keeps to one line and cuts its text off, and the
 *   cell being edited spreads over its neighbors.
 * - `document`: a word processor's "fit to window". The table is as wide
 *   as the editor, columns share that width by their content, and a
 *   border moves between the two columns next to it.
 * - `content`: a column is as wide as its content up to 360 pixels, and
 *   longer text wraps. A small table stays small and a big one scrolls.
 *
 * Dragging the border at a column's right sets its width, and a double
 * click gives it back to the automatic sizing.
 */
import { type EditorState, StateEffect, StateField } from '@codemirror/state';
import { EditorView } from '@codemirror/view';

export type TableSizing = 'auto' | 'sheet' | 'document' | 'content';

/** Widths the user gave, by column: pixels, or in `document` a share of
 *  the table's width. `null` is a column that sizes itself. */
type Widths = (number | null)[];

const setWidths = StateEffect.define<{ from: number; to: number; widths: Widths }>({
  map: (value, changes) => ({ ...value, from: changes.mapPos(value.from, 1), to: changes.mapPos(value.to, -1) })
});

/** The widths the user gave, by where their table starts. They last as
 *  long as the view: Markdown has no place for them. */
export const columnWidths = StateField.define<ReadonlyMap<number, Widths>>({
  create: () => new Map(),
  update(value, tr) {
    let next = value;
    if (tr.docChanged && value.size > 0) {
      next = new Map([...value].map(([at, widths]) => [tr.changes.mapPos(at, 1), widths]));
    }
    for (const effect of tr.effects) {
      if (!effect.is(setWidths)) continue;
      const { from, to, widths } = effect.value;
      const map = new Map([...next].filter(([at]) => at < from || at >= to));
      map.set(from, widths);
      next = map;
    }
    return next;
  }
});

function stored(state: EditorState, from: number, to: number): Widths {
  for (const [at, widths] of state.field(columnWidths, false) ?? []) {
    if (at >= from && at < to) return widths;
  }
  return [];
}

interface Sizer {
  sizing: Exclude<TableSizing, 'auto'>;
  view: EditorView;
  wrap: HTMLElement;
  table: HTMLTableElement;
  cols: HTMLTableColElement[];
  layer: HTMLElement;
  handles: HTMLElement[];
  edges(): { from: number; to: number } | undefined;
  pending: boolean;
  /** A drag sets the widths, and sizing again would undo it. */
  dragging: boolean;
  observer: ResizeObserver;
}

const sizers = new WeakMap<HTMLElement, Sizer>();

const narrowest = 48;

/** Give a new table's DOM its columns and resize handles. */
export function prepare(
  view: EditorView,
  wrap: HTMLElement,
  table: HTMLTableElement,
  columns: number,
  sizing: TableSizing,
  edges: () => { from: number; to: number } | undefined
) {
  if (sizing === 'auto') return;
  wrap.classList.add('cm-folio-table-sized', `cm-folio-table-${sizing}`);
  const group = document.createElement('colgroup');
  const cols = Array.from({ length: columns }, () => group.appendChild(document.createElement('col')));
  table.prepend(group);
  const layer = document.createElement('div');
  layer.className = 'cm-folio-table-handles';
  wrap.appendChild(layer);
  // The room a table gets changes after it is drawn, such as when a font
  // loads or a pane opens next to the editor.
  const observer = new ResizeObserver(() => resize(wrap));
  const sizer: Sizer = { sizing, view, wrap, table, cols, layer, handles: [], edges, pending: false, dragging: false, observer };
  observer.observe(wrap);
  observer.observe(table);
  // A word processor's table has no border to drag at its right edge.
  const count = sizing === 'document' ? columns - 1 : columns;
  for (let column = 0; column < count; column++) {
    const handle = document.createElement('div');
    handle.className = 'cm-folio-table-resize';
    handle.title = 'Drag to resize, double-click to fit';
    handle.addEventListener('mousedown', (event) => event.preventDefault());
    handle.addEventListener('pointerdown', (event) => drag(sizer, column, event));
    handle.addEventListener('dblclick', () => reset(sizer, column));
    layer.appendChild(handle);
    sizer.handles.push(handle);
  }
  sizers.set(wrap, sizer);
}

/** Stop watching a table that is gone. */
export function release(wrap: HTMLElement) {
  sizers.get(wrap)?.observer.disconnect();
  sizers.delete(wrap);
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
  const given = stored(sizer.view.state, edges.from, edges.to);
  apply(sizer, widthsFor(sizer, measure(sizer), given));
  place(sizer);
}

/** How wide each column's content is on one line. */
function measure({ table, cols }: Sizer): number[] {
  table.classList.add('cm-folio-table-measure');
  const header = table.rows[0];
  const widths = cols.map((_, column) => Math.ceil(header?.cells[column]?.getBoundingClientRect().width ?? 0));
  table.classList.remove('cm-folio-table-measure');
  return widths;
}

/** The room the editor gives the table. */
function room({ wrap }: Sizer) {
  const style = getComputedStyle(wrap);
  return wrap.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
}

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);

function widthsFor(sizer: Sizer, content: number[], given: Widths): number[] {
  if (sizer.sizing === 'sheet') return content.map((width, i) => given[i] ?? Math.min(Math.max(width, 64), 320));
  if (sizer.sizing === 'content') return content.map((width, i) => given[i] ?? Math.min(width, 360));
  // A word processor: the columns the user sized keep their share, and the
  // others share the rest. When their content fits, each grows by its
  // content. When it does not, a column narrower than an even share keeps
  // its content's width, and the wider ones split what is left evenly, so
  // short values stay on one line and long text wraps.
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
  for (const i of left) widths[i] = Math.max(free / left.length, narrowest * 2);
  return widths;
}

function apply(sizer: Sizer, widths: number[], width = room(sizer)) {
  const { sizing, table, cols } = sizer;
  const total = sum(widths);
  const share = sizing === 'document' && total <= width + 1;
  cols.forEach((col, i) => (col.style.width = share ? `${(widths[i] / width) * 100}%` : `${widths[i]}px`));
  table.style.width = share ? '100%' : `${total}px`;
  table.style.minWidth = '0';
}

/** Put the handles on the columns' right borders. A spreadsheet has them
 *  only in its header. */
function place({ sizing, wrap, table, layer, handles }: Sizer) {
  const header = table.rows[0];
  if (!header) return;
  const box = wrap.getBoundingClientRect();
  const left = box.left + wrap.clientLeft - wrap.scrollLeft;
  const top = table.getBoundingClientRect().top;
  layer.style.left = '0';
  layer.style.top = `${top - box.top - wrap.clientTop + wrap.scrollTop}px`;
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
    if (sizer.sizing === 'document') {
      const pair = start[column] + start[column + 1];
      widths[column] = Math.min(Math.max(start[column] + by, narrowest), pair - narrowest);
      widths[column + 1] = pair - widths[column];
    } else widths[column] = Math.max(narrowest, start[column] + by);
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
    const pair = sizer.sizing === 'document' ? [column, column + 1] : [column];
    store(sizer, (given) => {
      for (const i of pair) given[i] = sizer.sizing === 'document' ? widths[i] / width : widths[i];
    });
  };
  handle.addEventListener('pointermove', move);
  handle.addEventListener('pointerup', end);
  handle.addEventListener('pointercancel', end);
}

function reset(sizer: Sizer, column: number) {
  store(sizer, (given) => {
    given[column] = null;
    if (sizer.sizing === 'document') given[column + 1] = null;
  });
}

function store(sizer: Sizer, change: (given: Widths) => void) {
  const edges = sizer.edges();
  if (!edges) return;
  const given = sizer.cols.map((_, i) => stored(sizer.view.state, edges.from, edges.to)[i] ?? null);
  change(given);
  sizer.view.dispatch({ effects: setWidths.of({ ...edges, widths: given }) });
  layout(sizer);
}

export const sizingTheme = EditorView.baseTheme({
  '.cm-folio-table-sized': { position: 'relative' },
  '.cm-folio-table-sized .cm-folio-table': { tableLayout: 'fixed' },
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
