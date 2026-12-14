/**
 * Tables as a block widget. Every cell is a line of the view's text, and
 * the widget stands in for all of them as a grid. The cell with the caret
 * holds a small editor of its own. It hands what the user does to the
 * core, like the main editor does, and the main editor applies the core's
 * answer. The other cells are drawn from the core's view model.
 */
import {
  Annotation,
  Compartment,
  EditorState,
  Prec,
  type StateEffect,
  type Transaction,
  type TransactionSpec
} from '@codemirror/state';
import { EditorView, keymap, ViewPlugin, type ViewUpdate, WidgetType } from '@codemirror/view';
import { editKeys, fixedKeys } from './commands';
import {
  applyAnswer,
  type CoreCallout,
  type CoreDecoration,
  type CoreUpdate,
  fromCore,
  type FolioCore
} from './core';
import type { FolioHost, LinkLook } from './host';
import { icon, tableIcons } from './icons';
import { followable, followLinks, linksOnClick, onRelease } from './links';
import {
  drawnAfter,
  drawPicture,
  indent,
  linkLooks,
  looks,
  paintCallout,
  paintQuoted,
  type Quoted,
  redraw,
  spellcheck,
  spellchecked,
  styleLink,
  theme,
  uncheck,
  unchecked
} from './looks';
import { clip, prepare, release, reshape, resize, reveal, type TableSizing, type TableWidth } from './sizing';
import { type FolioSurfaces, subViews, type TableMenuActions } from './surface';

/** Marks a change of a cell's editor that comes from the main editor. */
const fromMain = Annotation.define<boolean>();

export interface TableCell {
  row: number;
  column: number;
  align: string;
  /** Where the cell's text starts, counted from the start of the table. */
  start: number;
  text: string;
  active: boolean;
  /** How the text looks, in places of the cell's text. */
  decorations: CoreDecoration[];
}

export interface TableContext {
  core: FolioCore;
  host: Required<FolioHost>;
  surfaces: FolioSurfaces;
  sizing: TableSizing;
  width: TableWidth;
  /** Hooks for the main editor's keys that a cell's editor passes on,
   *  such as those of an open completion menu. */
  passKey(main: EditorView, key: string): boolean;
  /** Undo, redo and the marks are the host's. */
  hostKeys: boolean;
}

/** The cells of the table at `from..to` of the view's text. */
export function cellsOf(core: FolioCore, state: EditorState, from: number, to: number): TableCell[] {
  const { blocks, decorations } = core.view(from, to);
  return blocks
    .filter((block) => block.row !== undefined && block.from >= from && block.to <= to)
    .map((block) => ({
      row: block.row!,
      column: block.column ?? 0,
      align: block.align ?? '-',
      start: block.from - from,
      text: state.doc.sliceString(block.from, block.to),
      active: block.active,
      decorations: decorations
        .filter((decoration) => decoration.from >= block.from && decoration.to <= block.to)
        .map((decoration) => ({ ...decoration, from: decoration.from - block.from, to: decoration.to - block.from }))
    }));
}

/** What a table's DOM keeps between updates. */
interface Mounted {
  widget: TableWidget;
  editor?: CellEditor;
  table: HTMLTableElement;
}

const mounted = new WeakMap<HTMLElement, Mounted>();

/** Takes away the listener of the table menu that is open in an editor. */
const closeMenu = new WeakMap<EditorView, () => void>();

/** Whether a press inside a table should give the cell its focus once the
 *  core has made it the active one. */
const wantsFocus = new WeakSet<EditorView>();

/** Where a press in a closed cell puts the caret once it ends, kept in
 *  step with the text until then. */
const held = new WeakMap<EditorView, { at: number }>();

export class TableWidget extends WidgetType {
  readonly key: string;
  readonly rows: number;
  readonly columns: number;

  constructor(
    readonly cells: TableCell[],
    readonly length: number,
    readonly context: TableContext,
    /** The table's place among the note's tables, from 0. */
    readonly index: number,
    readonly readOnly: boolean,
    readonly callout?: CoreCallout,
    /** The browser checks prose, which an open cell's editor follows. */
    readonly spellcheck = false,
    readonly quoted?: Quoted
  ) {
    super();
    this.key = JSON.stringify([cells, callout, index, readOnly, spellcheck, quoted]) + length;
    this.rows = Math.max(0, ...cells.map((cell) => cell.row + 1));
    this.columns = Math.max(0, ...cells.map((cell) => cell.column + 1));
  }

  eq(other: TableWidget) {
    return other.key === this.key;
  }

  get estimatedHeight() {
    return this.rows * 32 + 8;
  }

  toDOM(view: EditorView) {
    const wrap = document.createElement('div');
    wrap.className = 'cm-folio-table-wrap';
    const table = document.createElement('table');
    table.className = 'cm-folio-table';
    wrap.appendChild(table);
    const state: Mounted = { widget: this, table };
    mounted.set(wrap, state);
    for (let row = 0; row < this.rows; row++) {
      const line = table.insertRow();
      for (let column = 0; column < this.columns; column++) {
        const cell = document.createElement(row === 0 ? 'th' : 'td');
        cell.className = 'cm-folio-cell';
        line.appendChild(cell);
      }
    }
    // The DOM outlives this widget when an update reuses it.
    wrap.addEventListener('mousedown', (event) => mounted.get(wrap)?.widget.press(view, wrap, event));
    prepare(view, wrap, table, this.columns, this.context, () => {
      const widget = mounted.get(wrap)?.widget;
      return wrap.isConnected && widget ? { ...widget.edges(view, wrap), index: widget.index } : undefined;
    });
    this.fill(view, wrap, state);
    paintCallout(wrap, this.callout);
    paintQuoted(wrap, this.quoted);
    return wrap;
  }

  updateDOM(dom: HTMLElement, view: EditorView) {
    const state = mounted.get(dom);
    if (!state || state.widget.rows !== this.rows || state.widget.columns !== this.columns) return false;
    state.widget = this;
    this.fill(view, dom, state);
    paintCallout(dom, this.callout);
    paintQuoted(dom, this.quoted);
    return true;
  }

  destroy(dom: HTMLElement) {
    const state = mounted.get(dom);
    state?.editor?.destroy();
    mounted.delete(dom);
    release(dom);
  }

  ignoreEvent() {
    return true;
  }

  /** Draw every cell: the active one as an editor, the rest from the
   *  view model. */
  fill(view: EditorView, dom: HTMLElement, state: Mounted) {
    const active = this.cells.find((cell) => cell.active);
    for (const cell of this.cells) {
      const element = state.table.rows[cell.row]?.cells[cell.column];
      if (!element) continue;
      element.style.textAlign = { l: 'left', c: 'center', r: 'right' }[cell.align] ?? '';
      element.classList.toggle('cm-folio-cell-active', cell.active);
      if (cell.active) continue;
      element.querySelectorAll('.cm-folio-table-control').forEach((control) => control.remove());
      if (state.editor?.cell.row === cell.row && state.editor.cell.column === cell.column) {
        state.editor.destroy();
        state.editor = undefined;
      }
      const drawn = JSON.stringify([cell.text, cell.decorations]);
      if (element.dataset.drawn !== drawn) {
        element.dataset.drawn = drawn;
        this.draw(element, cell);
      }
    }
    const focus = wantsFocus.has(view) || view.hasFocus;
    wantsFocus.delete(view);
    if (active) {
      // The editor needs the table in the document to know where it is.
      queueMicrotask(() => {
        if (dom.isConnected && mounted.get(dom) === state && state.widget === this) this.activate(view, dom, state, active, focus);
      });
    } else if (state.editor) {
      state.editor.destroy();
      state.editor = undefined;
    }
    this.controls(view, dom, state, active);
    resize(dom);
  }

  draw(element: HTMLElement, cell: TableCell) {
    const nodes = drawCell(cell, this.context.host);
    element.replaceChildren(...(this.context.sizing === 'sheet' ? [clip(nodes)] : nodes));
  }

  /** Draw every cell again, for looks the host gives, such as those of
   *  links. */
  redraw(view: EditorView, dom: HTMLElement, state: Mounted) {
    for (const cell of this.cells) {
      const element = state.table.rows[cell.row]?.cells[cell.column];
      if (element && !cell.active) this.draw(element, cell);
    }
    if (!state.editor) return;
    // The cell's editor may be in the middle of an update of its own, and
    // its text may lag the core's until it is synced, so it draws once
    // synced, with the latest widget.
    queueMicrotask(() => {
      const active = state.widget.cells.find((cell) => cell.active);
      if (active && state.editor && dom.isConnected && mounted.get(dom) === state) {
        state.widget.activate(view, dom, state, active, false, true);
      }
    });
  }

  /** Give the active cell its editor, or bring the one it has up to
   *  date, and draw it `again` when asked. */
  activate(view: EditorView, dom: HTMLElement, state: Mounted, active: TableCell, focus: boolean, again = false) {
    const element = state.table.rows[active.row].cells[active.column];
    const base = () => view.posAtDOM(dom) + active.start;
    if (!state.editor || state.editor.cell.row !== active.row || state.editor.cell.column !== active.column) {
      state.editor?.destroy();
      delete element.dataset.drawn;
      element.querySelectorAll(':scope > :not(.cm-folio-table-control)').forEach((child) => child.remove());
      state.editor = new CellEditor(view, this.context, active, base, element, () => state.widget.edges(view, dom));
    } else {
      state.editor.cell = active;
      state.editor.base = base;
    }
    state.editor.sync(focus, again);
  }

  /** Where a place in a cell is on the screen: its cell, so that scrolling
   *  to the caret shows the cell and not the whole table. A cell scrolled
   *  out of the table's box sideways counts as at the box's edge. */
  coordsAt(dom: HTMLElement, pos: number) {
    const state = mounted.get(dom);
    const cell = state?.widget.cells.find((cell) => pos >= cell.start && pos <= cell.start + cell.text.length);
    const element = cell && state!.table.rows[cell.row]?.cells[cell.column];
    if (!element) return null;
    const rect = element.getBoundingClientRect();
    const box = (element.closest('.cm-folio-table-scroller') ?? dom) as HTMLElement;
    const edge = box.getBoundingClientRect().left + box.clientLeft + parseFloat(getComputedStyle(box).paddingLeft);
    const left = Math.max(rect.left, edge);
    return { left, right: Math.max(rect.right, left), top: rect.top, bottom: rect.bottom };
  }

  /** Where the table starts and ends in the view's text. */
  edges(view: EditorView, dom: HTMLElement) {
    const from = view.posAtDOM(dom);
    return { from, to: from + this.length };
  }

  /** A press on a cell that is not the active one puts the caret where it
   *  was pressed. */
  press(view: EditorView, dom: HTMLElement, event: MouseEvent) {
    const target = event.target as HTMLElement;
    if (target.closest('.cm-folio-table-control')) return;
    const element = target.closest('.cm-folio-cell') as HTMLTableCellElement | null;
    if (!element || element.classList.contains('cm-folio-cell-active')) return;
    event.preventDefault();
    const row = (element.parentElement as HTMLTableRowElement).rowIndex;
    const cell = this.cells.find((cell) => cell.row === row && cell.column === element.cellIndex);
    if (!cell) return;
    const start = view.posAtDOM(dom) + cell.start;
    const offset = offsetAt(event, element) ?? cell.text.length;
    const place = { at: start + Math.min(offset, cell.text.length) };
    held.set(view, place);
    const select = () => {
      if (held.get(view) !== place) return;
      held.delete(view);
      wantsFocus.add(view);
      applyAnswer(view, this.context.core.select(place.at, place.at));
    };
    // A click on a link opens it, and a press that turns out to be no
    // click puts the caret where it began.
    const { core, host } = this.context;
    const part = target.closest<HTMLElement>('[data-from]');
    const pressed = part && element.contains(part) ? start + Number(part.dataset.from) : undefined;
    const link = pressed === undefined ? undefined : followable(core, view.state.facet(linksOnClick), event, pressed);
    if (link && part) onRelease(event, part, () => host.openLink(link.address, link.kind), select);
    else select();
  }

  /** The buttons that open the menus of the active row and column: at
   *  the left of the row and on top of the column. */
  controls(view: EditorView, dom: HTMLElement, state: Mounted, active: TableCell | undefined) {
    dom.querySelectorAll('.cm-folio-table-control').forEach((control) => control.remove());
    if (!active || this.readOnly) return;
    const places = {
      row: state.table.rows[active.row]?.cells[0],
      column: state.table.rows[0]?.cells[active.column]
    };
    for (const axis of ['row', 'column'] as const) {
      const place = places[axis];
      if (!place) continue;
      const button = document.createElement('button');
      button.type = 'button';
      button.className = `cm-folio-table-control cm-folio-table-${axis}`;
      button.append(icon(axis === 'row' ? 'grip-vertical' : 'grip-horizontal')!);
      button.title = axis === 'row' ? 'Row' : 'Column';
      button.setAttribute('aria-label', button.title);
      button.addEventListener('mousedown', (event) => event.preventDefault());
      button.addEventListener('click', () => this.openMenu(view, axis, button));
      place.appendChild(button);
    }
  }

  openMenu(view: EditorView, axis: 'row' | 'column', button: HTMLElement) {
    const { core, surfaces } = this.context;
    const actions: TableMenuActions = {
      run: (action) => {
        surfaces.tableMenu.update(null, actions, view);
        wantsFocus.add(view);
        // The core runs the action at the active cell, which may have moved
        // since the menu opened, and its table may have been drawn anew.
        const active = view.contentDOM.querySelector('.cm-folio-cell-active');
        const wrap = active?.closest<HTMLElement>('.cm-folio-table-wrap');
        const column = wrap && mounted.get(wrap)?.widget.cells.find((cell) => cell.active)?.column;
        if (axis === 'column' && wrap && column != null) reshape(wrap, action, column);
        applyAnswer(view, core.tableRun(action));
      },
      close: () => surfaces.tableMenu.update(null, actions, view)
    };
    const rect = button.getBoundingClientRect();
    const anchor = { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
    const items = core.tableActions(axis).map((item) => ({ ...item, icon: tableIcons[item.action] }));
    surfaces.tableMenu.update({ axis, items, anchor }, actions, view);
    // Any later click closes the menu. A click on an item runs it first,
    // since this listener waits for the click to bubble up. A menu that
    // opens takes the place of the one before.
    closeMenu.get(view)?.();
    const close = () => {
      document.removeEventListener('click', outside);
      if (closeMenu.get(view) === close) closeMenu.delete(view);
    };
    const outside = (event: Event) => {
      if (event.target instanceof Node && button.contains(event.target)) return;
      close();
      actions.close();
    };
    closeMenu.set(view, close);
    document.addEventListener('click', outside);
  }
}

/** Tables draw their cells again on `redraw`, which the widgets field
 *  leaves alone. */
export const redrawTables = ViewPlugin.define((view) => ({
  update(update: ViewUpdate) {
    if (!update.transactions.some((tr) => tr.effects.some((effect) => effect.is(redraw)))) return;
    view.contentDOM.querySelectorAll<HTMLElement>('.cm-folio-table-wrap').forEach((wrap) => {
      const state = mounted.get(wrap);
      if (state) state.widget.redraw(view, wrap, state);
    });
  }
}));

/** Moves the place a held press waits to select with the text. */
export const holdPresses = ViewPlugin.define((view) => ({
  update(update: ViewUpdate) {
    const place = held.get(view);
    if (place && update.docChanged) place.at = update.changes.mapPos(place.at);
  }
}));

/** The place in the view's text of a press inside a table, or
 *  `undefined` outside of one. */
export function cellPlaceAt(view: EditorView, event: MouseEvent): number | undefined {
  const element = (event.target as Element | null)?.closest?.<HTMLTableCellElement>('.cm-folio-cell');
  const wrap = element?.closest<HTMLElement>('.cm-folio-table-wrap');
  const state = wrap && mounted.get(wrap);
  if (!element || !wrap || !state) return undefined;
  const row = (element.parentElement as HTMLTableRowElement).rowIndex;
  const cell = state.widget.cells.find((cell) => cell.row === row && cell.column === element.cellIndex);
  if (!cell) return undefined;
  if (cell.active && state.editor) {
    const at = state.editor.view.posAtCoords({ x: event.clientX, y: event.clientY });
    return at === null ? undefined : state.editor.base() + at;
  }
  const offset = offsetAt(event, element);
  return offset === undefined ? undefined : view.posAtDOM(wrap) + cell.start + Math.min(offset, cell.text.length);
}

/** The offset in a cell's text of a press, through the spans that carry
 *  where their text starts. A press on a formula or a picture lands on
 *  the side of it nearer to the press. */
function offsetAt(event: MouseEvent, element: HTMLElement): number | undefined {
  const doc = element.ownerDocument as Document & {
    caretPositionFromPoint?(x: number, y: number): { offsetNode: Node; offset: number } | null;
  };
  let node: Node | undefined;
  let offset = 0;
  const position = doc.caretPositionFromPoint?.(event.clientX, event.clientY);
  if (position) [node, offset] = [position.offsetNode, position.offset];
  else {
    const range = doc.caretRangeFromPoint?.(event.clientX, event.clientY);
    if (range) [node, offset] = [range.startContainer, range.startOffset];
  }
  const span = ((event.target as HTMLElement).closest('[data-to]') ?? node?.parentElement?.closest('[data-from]')) as
    | HTMLElement
    | null
    | undefined;
  if (!span || !element.contains(span)) return undefined;
  if (span.dataset.to === undefined) return Number(span.dataset.from) + offset;
  // A formula can wrap, so its start is on its first line and its end on
  // its last.
  const rects = span.getClientRects();
  const [first, last] = [rects[0], rects[rects.length - 1]];
  if (!first) return Number(span.dataset.to);
  const away = (x: number, rect: DOMRect) => Math.hypot(event.clientX - x, event.clientY - (rect.top + rect.bottom) / 2);
  return Number(away(first.left, first) <= away(last.right, last) ? span.dataset.from : span.dataset.to);
}

/** A cell away from the caret: its text with the looks of the view
 *  model, markers hidden and atoms drawn. */
function drawCell(cell: TableCell, host: Required<FolioHost>): Node[] {
  const text = cell.text;
  const hidden = new Array<boolean>(text.length).fill(false);
  const classes: string[][] = Array.from({ length: text.length }, () => []);
  const replaced = new Map<number, CoreDecoration>();
  const atoms = new Map<string, CoreDecoration>();
  const linkLook = linkLooks(host);
  // The link each character is in, so two links side by side stay two
  // spans, and what the host draws after each.
  const links: (LinkLook | undefined)[] = new Array(text.length);
  const afters = new Map<number, HTMLElement[]>();
  for (const decoration of cell.decorations) {
    if (decoration.look === 'atom') atoms.set(`${decoration.from}:${decoration.to}`, decoration);
  }
  for (const decoration of cell.decorations) {
    const link = linkLook(decoration, (from, to) => text.slice(from, to));
    if (link) {
      links.fill({ ...link }, decoration.from, decoration.to);
      if (link.after) afters.set(decoration.to, [...(afters.get(decoration.to) ?? []), link.after]);
    }
    for (let at = decoration.from; at < decoration.to; at++) {
      if (decoration.look === 'hidden') hidden[at] = true;
      else if (decoration.look === 'marker') classes[at].push('cm-folio-marker');
      else if (decoration.look === 'diagnostic') {
        classes[at].push('cm-folio-diagnostic', `cm-folio-diagnostic-${decoration.value}`);
      }
      else if (decoration.look !== 'replaced') classes[at].push(`cm-folio-${decoration.look}-${decoration.value}`);
    }
    if (decoration.look === 'replaced') replaced.set(decoration.from, decoration);
  }
  const nodes: Node[] = [];
  const after = (at: number) => afters.get(at)?.forEach((element) => nodes.push(drawnAfter(element)));
  for (let at = 0; at < text.length; ) {
    const swap = replaced.get(at);
    if (swap && swap.to > at) {
      const drawn = drawAtom(swap, atoms.get(`${swap.from}:${swap.to}`), host);
      styleLink(drawn, links[at]);
      drawn.dataset.from = String(swap.from);
      drawn.dataset.to = String(swap.to);
      nodes.push(drawn);
      at = swap.to;
      after(at);
      continue;
    }
    if (hidden[at]) {
      at++;
      continue;
    }
    const look = classes[at].join(' ');
    let end = at + 1;
    while (
      end < text.length &&
      !hidden[end] &&
      !replaced.has(end) &&
      classes[end].join(' ') === look &&
      links[end] === links[at]
    ) {
      end++;
    }
    const span = document.createElement('span');
    if (look) span.className = look;
    styleLink(span, links[at]);
    if (classes[at].some((name) => unchecked.has(name))) uncheck(span);
    const finding = classes[at].find((name) => name.startsWith('cm-folio-diagnostic-'));
    if (finding) span.dataset.diagnosticKind = finding.slice('cm-folio-diagnostic-'.length);
    span.dataset.from = String(at);
    span.textContent = text.slice(at, end);
    nodes.push(span);
    at = end;
    after(at);
  }
  return nodes;
}

function drawAtom(replaced: CoreDecoration, atom: CoreDecoration | undefined, host: Required<FolioHost>): HTMLElement {
  const attrs = atom?.attrs ?? {};
  if (atom?.value === 'math' && attrs.source !== undefined) {
    const formula = document.createElement('span');
    formula.className = 'cm-folio-formula';
    uncheck(formula);
    void host.renderMath(attrs.source, false, formula);
    return formula;
  }
  if (atom?.value === 'image' && attrs.src !== undefined) {
    const url = host.imageUrl(attrs.src);
    if (url) return drawPicture(typeof url === 'string' ? url : undefined, attrs.alt ?? '');
  }
  const label = document.createElement('span');
  label.className = atom ? 'cm-folio-atom' : '';
  label.textContent = replaced.value ?? '';
  return label;
}

/** Whether a cell's editor is read-only, which follows the main editor. */
const cellMode = new Compartment();
const cellSpellcheck = new Compartment();

/** The editor of the cell with the caret. */
class CellEditor {
  view: EditorView;
  /** The cell is handing a change to the main editor, which must not
   *  destroy it in the middle of that. */
  forwarding = false;
  /** The looks of the cell when it was last brought up to date. */
  drawn = '';

  constructor(
    readonly main: EditorView,
    readonly context: TableContext,
    public cell: TableCell,
    public base: () => number,
    parent: HTMLElement,
    readonly edges: () => { from: number; to: number }
  ) {
    const { core, host } = context;
    this.view = new EditorView({
      parent,
      state: EditorState.create({
        doc: cell.text,
        extensions: [
          cellMode.of(EditorState.readOnly.of(main.state.readOnly)),
          EditorState.transactionFilter.of((tr) => this.forward(tr)),
          Prec.high(keymap.of(this.keys())),
          EditorView.domEventHandlers({
            copy: (event) => {
              event.clipboardData?.setData('text/plain', core.copy());
              event.preventDefault();
              return true;
            },
            cut: (event) => {
              event.clipboardData?.setData('text/plain', core.copy());
              event.preventDefault();
              this.answer(core.command('backspace'));
              return true;
            },
            paste: (event) => {
              const text = event.clipboardData?.getData('text/plain');
              if (!text) return false;
              event.preventDefault();
              this.answer(core.paste(text));
              return true;
            }
          }),
          looks(core, host, () => this.base()),
          followLinks(core, host, () => main.state.facet(linksOnClick), () => this.base()),
          cellSpellcheck.of(spellchecked.of(main.state.facet(spellchecked))),
          spellcheck,
          EditorView.lineWrapping,
          theme
        ]
      })
    });
    subViews.set(main, { view: this.view, base: () => this.base() });
  }

  /** Hand a change or a move of the user to the core. The main editor
   *  takes the change and the core's answer at once, and this cell takes
   *  the part of the answer that falls into it, so both hold the core's
   *  text when this update ends. */
  forward(tr: Transaction) {
    if (tr.annotation(fromMain) || (!tr.docChanged && !tr.selection)) return tr;
    let base = this.base();
    const selection = tr.newSelection.main;
    const { core } = this.context;
    const main: TransactionSpec[] = [];
    let typed: { from: number; to: number; insert: string } | undefined;
    let update: CoreUpdate;
    try {
      if (tr.docChanged) {
        // A cell editor that opened under a selection reaching out of its
        // cell shows a caret of its own, and the user typed there. Moving
        // the core's selection there may rewrite the block it leaves.
        const shown = tr.startState.selection.main;
        const held = this.main.state.selection.main;
        if (held.anchor !== base + shown.anchor || held.head !== base + shown.head) {
          const moved = core.select(base + shown.anchor, base + shown.head);
          for (const changes of moved.changes) {
            main.push({ changes, sequential: true });
            if (changes.to <= base) base += changes.insert.length - (changes.to - changes.from);
          }
          if (moved.changes.length > 0) {
            const at = base;
            this.base = () => at;
          }
        }
        let [fromA, toA, fromB, toB] = [Infinity, -Infinity, Infinity, -Infinity];
        tr.changes.iterChangedRanges((fa, ta, fb, tb) => {
          [fromA, toA] = [Math.min(fromA, fa), Math.max(toA, ta)];
          [fromB, toB] = [Math.min(fromB, fb), Math.max(toB, tb)];
        });
        typed = { from: base + fromA, to: base + toA, insert: tr.newDoc.sliceString(fromB, toB) };
        update = core.input(typed.from, typed.to, typed.insert, base + selection.anchor, base + selection.head);
      } else {
        update = core.select(base + selection.anchor, base + selection.head);
      }
    } catch (error) {
      console.error('[folio] the core refused a change in a cell', error);
      queueMicrotask(() =>
        this.main.dispatch({
          changes: { from: 0, to: this.main.state.doc.length, insert: core.text() },
          annotations: fromCore.of(true)
        })
      );
      return tr;
    }
    if (typed) main.push({ changes: typed, sequential: main.length > 0 });
    for (const changes of update.changes) main.push({ changes, sequential: main.length > 0 });
    main.push({ selection: { anchor: update.anchor, head: update.head }, sequential: main.length > 0 });
    main[0] = { ...main[0], annotations: fromCore.of(true) };
    this.forwarding = true;
    try {
      this.main.dispatch(...main);
    } finally {
      this.forwarding = false;
    }
    // The answer in this cell's own places. An answer that reaches out of
    // the cell leaves the cell as it was, and the cell takes the main
    // editor's text once the table is drawn again.
    const specs: TransactionSpec[] = [tr];
    let end = base + tr.newDoc.length;
    for (const change of update.changes) {
      if (change.from > end) continue;
      if (change.from < base || change.to > end) return {};
      specs.push({ changes: { from: change.from - base, to: change.to - base, insert: change.insert }, sequential: true });
      end += change.insert.length - (change.to - change.from);
    }
    const inside = (at: number) => at >= base && at <= end;
    if (!inside(update.anchor) || !inside(update.head)) return {};
    specs.push({ selection: { anchor: update.anchor - base, head: update.head - base }, sequential: true });
    return specs;
  }

  /** Show what the core answered to a command run in this cell. */
  answer(update: CoreUpdate) {
    wantsFocus.add(this.main);
    applyAnswer(this.main, update);
  }

  /** Take the cell's text and the selection from the main editor, and
   *  draw `again` when the looks changed outside the core. */
  sync(focus: boolean, again = false) {
    if (this.view.dom.parentElement === null) return;
    const text = this.cell.text;
    const state = this.view.state;
    const base = this.base();
    const { anchor, head } = this.main.state.selection.main;
    const inside = (at: number) => at >= base && at <= base + text.length;
    const selection = inside(anchor) && inside(head) ? { anchor: anchor - base, head: head - base } : undefined;
    const changes = state.doc.toString() === text ? undefined : { from: 0, to: state.doc.length, insert: text };
    const moved =
      selection && (state.selection.main.anchor !== selection.anchor || state.selection.main.head !== selection.head);
    const readOnly = this.main.state.readOnly;
    const effects: StateEffect<unknown>[] = [];
    if (state.readOnly !== readOnly) effects.push(cellMode.reconfigure(EditorState.readOnly.of(readOnly)));
    const checked = this.main.state.facet(spellchecked);
    if (state.facet(spellchecked) !== checked) effects.push(cellSpellcheck.reconfigure(spellchecked.of(checked)));
    // The looks come from the core, which may change them without an edit,
    // as when the host's checkers find something.
    const drawn = JSON.stringify(this.cell.decorations);
    if (again || drawn !== this.drawn) {
      this.drawn = drawn;
      effects.push(redraw.of(null));
    }
    if (changes || moved || effects.length > 0) {
      this.view.dispatch({ changes, selection, effects, annotations: fromMain.of(true) });
    }
    if (focus && !this.view.hasFocus) this.view.focus();
  }

  run(name: string) {
    return () => {
      this.answer(this.context.core.command(name));
      return true;
    };
  }

  /** Leave the table up or down, into the block next to it or a new
   *  paragraph when there is none. */
  leave(down: boolean) {
    const { from, to } = this.edges();
    const { core } = this.context;
    const outside = down ? to + 1 : from - 1;
    const update =
      outside >= 0 && outside <= this.main.state.doc.length
        ? core.select(outside, outside)
        : core.command(down ? 'exit' : 'open_above');
    applyAnswer(this.main, update);
    this.main.focus();
    return true;
  }

  /** Go to a neighbor cell, or out of the table past the edge. */
  go(row: number, column: number, atEnd: boolean, down: boolean) {
    const widget = this.cells();
    const target = widget.find((cell) => cell.row === row && cell.column === column);
    if (!target) return this.leave(down);
    const at = this.base() - this.cell.start + target.start + (atEnd ? target.text.length : 0);
    this.answer(this.context.core.select(at, at));
    return true;
  }

  cells(): TableCell[] {
    const dom = this.view.dom.closest('.cm-folio-table-wrap') as HTMLElement | null;
    return (dom && mounted.get(dom)?.widget.cells) || [];
  }

  /** The cell before or after this one, row by row. */
  step(forward: boolean) {
    const cells = this.cells();
    const index = cells.findIndex((cell) => cell.row === this.cell.row && cell.column === this.cell.column);
    const next = cells[index + (forward ? 1 : -1)];
    if (!next) return this.leave(forward);
    return this.go(next.row, next.column, !forward, forward);
  }

  keys() {
    const pass = (key: string) => (view: EditorView) => this.context.passKey(this.main, key) || false;
    const atEdge = (forward: boolean) => (view: EditorView) => {
      const { empty, head } = view.state.selection.main;
      if (!empty || head !== (forward ? view.state.doc.length : 0)) return false;
      return this.step(forward);
    };
    const vertical = (down: boolean) => (view: EditorView) => {
      const range = view.state.selection.main;
      if (!range.empty || view.moveVertically(range, down).head !== range.head) return false;
      return this.go(this.cell.row + (down ? 1 : -1), this.cell.column, true, down);
    };
    return [
      { key: 'ArrowDown', run: (view: EditorView) => pass('ArrowDown')(view) || vertical(true)(view) },
      { key: 'ArrowUp', run: (view: EditorView) => pass('ArrowUp')(view) || vertical(false)(view) },
      { key: 'ArrowLeft', run: atEdge(false) },
      { key: 'ArrowRight', run: atEdge(true) },
      { key: 'Enter', run: (view: EditorView) => pass('Enter')(view) || this.run('enter')() },
      { key: 'Tab', run: (view: EditorView) => pass('Tab')(view) || this.run('indent')() },
      { key: 'Escape', run: pass('Escape') },
      { key: 'Shift-Tab', run: this.run('outdent') },
      { key: 'Backspace', run: this.run('backspace') },
      { key: 'Delete', run: this.run('delete') },
      // The host's keys reach it through the DOM and do nothing here.
      ...(this.context.hostKeys
        ? [...editKeys, ...fixedKeys].map(([key]) => ({ key, run: () => true }))
        : [
            ...editKeys.map(([key, name]) => ({ key, run: this.run(name) })),
            { key: 'Mod-Enter', run: this.run('exit') },
            { key: 'Mod-Shift-Enter', run: this.run('open_above') },
            { key: 'Mod-k', run: pass('Mod-k') },
            { key: 'Mod-f', run: pass('Mod-f') }
          ])
    ];
  }

  /** The focus goes back to the main editor, unless another cell takes
   *  it, which happens a moment later. */
  destroy() {
    if (this.forwarding) {
      queueMicrotask(() => this.destroy());
      return;
    }
    if (subViews.get(this.main)?.view === this.view) subViews.delete(this.main);
    const focused = this.view.hasFocus;
    this.view.destroy();
    if (!focused) return;
    wantsFocus.add(this.main);
    queueMicrotask(() => {
      if (!wantsFocus.has(this.main) || subViews.has(this.main)) return;
      wantsFocus.delete(this.main);
      this.main.focus();
    });
  }
}

/** CodeMirror would scroll the page to the caret in an open table, which
 *  floats over the page. The table's own box scrolls instead. */
export const revealOpen = EditorView.scrollHandler.of((view, range) => {
  for (const wrap of Array.from(view.contentDOM.querySelectorAll<HTMLElement>(':scope > .cm-folio-table-open'))) {
    const state = mounted.get(wrap);
    if (!state) continue;
    const { from, to } = state.widget.edges(view, wrap);
    if (range.head < from || range.head > to) continue;
    const at = range.head - from;
    const cell = state.widget.cells.find((cell) => at >= cell.start && at <= cell.start + cell.text.length);
    const element = cell && state.table.rows[cell.row]?.cells[cell.column];
    if (element) reveal(wrap, element);
    return true;
  }
  return false;
});

export const tableTheme = EditorView.baseTheme({
  // Without the containment a wide table would widen the editor instead
  // of scrolling on its own.
  '.cm-folio-table-wrap': { padding: '24px 0 4px 24px', overflowX: 'auto', contain: 'inline-size' },
  '.cm-folio-table-wrap.cm-folio-quoted': {
    paddingLeft: `calc(24px + ${indent})`
  },
  '.cm-folio-table': { borderCollapse: 'collapse', minWidth: '50%' },
  '.cm-folio-cell': {
    position: 'relative',
    border: '1px solid var(--folio-border, rgba(127, 127, 127, 0.35))',
    padding: '4px 8px',
    minWidth: '3em',
    height: '1.6em',
    verticalAlign: 'top',
    cursor: 'text'
  },
  // The main editor's and a cell editor's `overflow-wrap: anywhere` would
  // let a column shrink to one letter. A word that does not fit still
  // breaks, but it no longer sets how narrow a column may get.
  '.cm-folio-cell, .cm-folio-cell .cm-lineWrapping': { wordBreak: 'normal', overflowWrap: 'break-word' },
  'th.cm-folio-cell': { fontWeight: '700', background: 'var(--folio-code-background, rgba(127, 127, 127, 0.08))' },
  '.cm-folio-cell-active': { outline: '2px solid var(--folio-accent, #2563eb)', outlineOffset: '-2px' },
  // A cell's editor is as tall and as wide as its text, so the cell grows
  // instead of scrolling. In Firefox a height of 100% would take the
  // cell's own height of one line.
  '.cm-folio-cell .cm-editor': { outline: 'none', height: 'auto' },
  '.cm-folio-cell .cm-editor.cm-focused': { outline: 'none' },
  '.cm-folio-cell .cm-content': { padding: '0' },
  '.cm-folio-cell .cm-line': { padding: '0' },
  '.cm-folio-cell .cm-scroller': { fontFamily: 'inherit', lineHeight: 'inherit', height: 'auto', overflow: 'visible' },
  // A control sits outside the table, next to its row or above its
  // column, in the padding of the table's box.
  '.cm-folio-table-control': {
    position: 'absolute',
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    width: '18px',
    height: '18px',
    padding: '0',
    border: '1px solid var(--folio-border, rgba(127, 127, 127, 0.35))',
    background: 'var(--folio-surface, #fff)',
    color: 'inherit',
    borderRadius: '4px',
    cursor: 'pointer',
    zIndex: '5'
  },
  '.cm-folio-table-control:hover': { background: 'var(--folio-highlight, rgba(37, 99, 235, 0.12))' },
  '.cm-folio-table-control .cm-folio-icon': { width: '14px', height: '14px' },
  '.cm-folio-table-row': { left: '-3px', top: '50%', transform: 'translate(-100%, -50%)' },
  '.cm-folio-table-column': { top: '-3px', left: '50%', transform: 'translate(-50%, -100%)' }
});

