import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { Prec, StateEffect } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { FolioEditor, initSync } from '../wasm/folio_web.js';
import {
  applyAnswer,
  configure,
  createFolio,
  type FindState,
  type FolioHost,
  type FolioOptions,
  folioState,
  type LinkState,
  recheck,
  redraw,
  setReadOnly,
  type Surface,
  type TableLayout,
  type TableMenuActions,
  type TableMenuState
} from './index';
import { checkFinding, fakeChecker } from './test/checker';

initSync({ module: readFileSync(resolve(__dirname, '../wasm/folio_web_bg.wasm')) });

const views: EditorView[] = [];
afterEach(() => {
  views.splice(0).forEach((view) => view.destroy());
  vi.useRealTimers();
});

class Recorder<State, Actions = unknown> implements Surface<State, Actions> {
  state: State | null = null;
  actions!: Actions;
  update(state: State | null, actions: Actions) {
    this.state = state;
    this.actions = actions;
  }
}

function open(markdown: string, host?: FolioHost, options: FolioOptions = {}) {
  const core = new FolioEditor(markdown);
  const tableMenu = new Recorder<TableMenuState, TableMenuActions>();
  const view = new EditorView({
    state: folioState(core, { check: true, host, surfaces: { tableMenu }, ...options }),
    parent: document.body
  });
  views.push(view);
  return { core, view, tableMenu };
}

/** Wait until the main editor's answer reached the cell's editor. */
const settled = () => new Promise<void>((resolve) => queueMicrotask(resolve));

function cellEditor(view: EditorView) {
  const dom = view.dom.querySelector('.cm-folio-cell-active .cm-editor');
  return dom ? EditorView.findFromDOM(dom as HTMLElement) : null;
}

const table = '| a | **b** |\n|-|-:|\n| c | d |';

describe('tables', () => {
  it('draw a grid with the looks of their cells', () => {
    const { view } = open(`${table}\n\nend`);
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    const cells = Array.from(view.dom.querySelectorAll('.cm-folio-cell')).map((cell) => cell.textContent);
    expect(cells).toEqual(['a', 'b', 'c', 'd']);
    expect(view.dom.querySelector('th .cm-folio-mark-strong')?.textContent).toBe('b');
    expect((view.dom.querySelectorAll('.cm-folio-cell')[3] as HTMLElement).style.textAlign).toBe('right');
  });

  it('edit the cell with the caret in an editor of its own', async () => {
    const { core, view } = open(`${table}\n\nend`);
    applyAnswer(view, core.select(0, 0));
    await settled();
    const cell = cellEditor(view)!;
    expect(cell.state.doc.toString()).toBe('a');
    cell.dispatch({ changes: { from: 1, insert: 'x' }, selection: { anchor: 2 }, userEvent: 'input.type' });
    await settled();
    expect(core.markdown()).toBe('| ax | **b** |\n| --- | ---: |\n| c | d |\n\nend\n');
    expect(core.holds(view.state.doc.toString())).toBe(true);
  });

  it('go to the next cell with Tab and grow behind the last', async () => {
    const { core, view } = open(table);
    applyAnswer(view, core.select(view.state.doc.length, view.state.doc.length));
    await settled();
    const cell = cellEditor(view)!;
    expect(cell.state.doc.toString()).toBe('d');
    cell.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
    await settled();
    expect(view.dom.querySelectorAll('tr').length).toBe(3);
    expect(cellEditor(view)?.state.doc.toString()).toBe('');
  });

  it('go to the cell below when a keyboard types a line break into a cell', async () => {
    const { core, view } = open(`${table}\n\nend`);
    applyAnswer(view, core.select(0, 0));
    await settled();
    const cell = cellEditor(view)!;
    cell.dispatch({ changes: { from: 1, insert: '\n' }, selection: { anchor: 2 }, userEvent: 'input.type' });
    await settled();
    expect(core.markdown()).toBe('| a | **b** |\n| --- | ---: |\n| c | d |\n\nend\n');
    expect(core.holds(view.state.doc.toString())).toBe(true);
    expect(cellEditor(view)?.state.doc.toString()).toBe('c');
  });

  it('offer the actions of a row and run one', async () => {
    const { core, view, tableMenu } = open(table);
    applyAnswer(view, core.select(view.state.doc.length, view.state.doc.length));
    await settled();
    (view.dom.querySelector('.cm-folio-table-row') as HTMLElement).click();
    expect(tableMenu.state?.items.map((item) => item.action)).toContain('DeleteRow');
    expect(tableMenu.state?.items.find((item) => item.action === 'InsertRowAbove')?.icon).toBe('between-horizontal-start');
    tableMenu.actions.run('InsertRowAbove');
    expect(core.markdown()).toBe('| a | **b** |\n| --- | ---: |\n|  |  |\n| c | d |\n');
    expect(tableMenu.state).toBeNull();
  });

  it('keep the open cell and the table read-only from the moment the mode switches', async () => {
    const { core, view } = open(`${table}\n\nend`);
    applyAnswer(view, core.select(0, 0));
    await settled();
    const cell = cellEditor(view)!;
    expect(view.dom.querySelector('.cm-folio-table-row')).not.toBeNull();
    setReadOnly(view, true);
    await settled();
    expect(cellEditor(view)).toBe(cell);
    expect(cell.state.readOnly).toBe(true);
    expect(view.dom.querySelector('.cm-folio-table-control')).toBeNull();
    cell.dispatch({ changes: { from: 1, insert: 'x' }, selection: { anchor: 2 }, userEvent: 'input.type' });
    cell.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true, cancelable: true }));
    await settled();
    expect(core.markdown()).toBe('| a | **b** |\n| --- | ---: |\n| c | d |\n\nend\n');
    expect(cell.state.doc.toString()).toBe('a');
    expect(core.holds(view.state.doc.toString())).toBe(true);

    setReadOnly(view, false);
    await settled();
    expect(cell.state.readOnly).toBe(false);
    expect(view.dom.querySelector('.cm-folio-table-row')).not.toBeNull();
  });

  it('leave their keys to the host and keep them from the browser', async () => {
    const link = new Recorder<LinkState>();
    const find = new Recorder<FindState>();
    const surfaces = { tableMenu: new Recorder<TableMenuState, TableMenuActions>(), link, find };
    const { core, view } = open(`${table}\n\nend`, undefined, { hostKeys: true, surfaces });
    applyAnswer(view, core.select(0, 1));
    await settled();
    const cell = cellEditor(view)!;
    cell.dispatch({ selection: { anchor: 0, head: 1 } });
    for (const [key, shiftKey] of [
      ['b'],
      ['z'],
      ['y'],
      ['z', true],
      ['i'],
      ['e'],
      ['x', true],
      ['Enter'],
      ['Enter', true],
      ['ArrowUp'],
      ['ArrowDown'],
      ['k'],
      ['f']
    ] as const) {
      const event = new KeyboardEvent('keydown', { key, ctrlKey: true, shiftKey, bubbles: true, cancelable: true });
      cell.contentDOM.dispatchEvent(event);
      expect(event.defaultPrevented, `Mod-${shiftKey ? 'Shift-' : ''}${key}`).toBe(true);
    }
    await settled();
    await new Promise<void>((resolve) => view.requestMeasure({ read() {}, write: resolve }));
    expect(core.markdown()).toBe('| a | **b** |\n| --- | ---: |\n| c | d |\n\nend\n');
    expect(link.state).toBeNull();
    expect(find.state).toBeNull();
  });

  it('open the find bar and the link popover by name where the caret is in a cell', async () => {
    const link = new Recorder<LinkState>();
    const find = new Recorder<FindState>();
    const folio = await createFolio({ parent: document.body, markdown: `${table}\n\nend`, surfaces: { link, find } });
    folio.view.dispatch({ selection: { anchor: 0 } });
    await settled();
    const cell = cellEditor(folio.view)!;
    cell.dispatch({ selection: { anchor: 0, head: 1 } });
    expect(folio.run('find')).toBe(true);
    expect(find.state).toMatchObject({ query: 'a', matches: 1 });
    find.state = null;
    expect(folio.run('link')).toBe(true);
    await new Promise<void>((resolve) => folio.view.requestMeasure({ read() {}, write: resolve }));
    expect(link.state).toMatchObject({ existing: false });
    folio.destroy();
  });

  it('hand a cell edit to the main view at once', async () => {
    const { core, view } = open(`${table}\n\nend`);
    applyAnswer(view, core.select(0, 0));
    await settled();
    const cell = cellEditor(view)!;
    cell.dispatch({ changes: { from: 1, insert: 'x' }, selection: { anchor: 2 }, userEvent: 'input.type' });
    expect(cell.state.doc.toString()).toBe('ax');
    expect(core.holds(view.state.doc.toString())).toBe(true);
  });

  it('put the caret into the pressed cell after another cell grew', async () => {
    const { core, view } = open(`${table}\n\nend`);
    applyAnswer(view, core.select(0, 0));
    await settled();
    cellEditor(view)!.dispatch({ changes: { from: 1, insert: 'XX' }, selection: { anchor: 3 }, userEvent: 'input.type' });
    await settled();
    const other = view.dom.querySelectorAll('.cm-folio-cell')[2];
    other.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }));
    await settled();
    expect(cellEditor(view)?.state.doc.toString()).toBe('c');
  });

  it('put the caret at the nearer end of a pressed formula, not at the end of its cell', async () => {
    const { view } = open('| $x$ and $y$ |\n|-|\n| c |\n\nend');
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    const formula = view.dom.querySelector('th .cm-folio-formula')!;
    // It wraps: its first line ends far right, its last one starts at the left.
    const rects = [new DOMRect(100, 0, 50, 20), new DOMRect(0, 20, 40, 20)];
    formula.getClientRects = () => rects as unknown as DOMRectList;
    formula.getBoundingClientRect = () => new DOMRect(0, 0, 150, 40);
    formula.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, clientX: 35, clientY: 30 }));
    await settled();
    expect(cellEditor(view)?.state.selection.main.head).toBe(3);
  });

  it('type where the cell editor shows its caret while the main selection reaches into another cell', async () => {
    const { core, view } = open(table);
    view.dispatch({ selection: { anchor: 1, head: 4 } });
    await settled();
    const cell = cellEditor(view)!;
    expect(cell.state.doc.toString()).toBe('**b**');
    cell.dispatch({ changes: { from: 0, insert: 'a' }, selection: { anchor: 1 }, userEvent: 'input.type' });
    await settled();
    expect(core.markdown()).toBe('| a | a**b** |\n| --- | ---: |\n| c | d |\n');
    expect(cellEditor(view)?.state.doc.toString()).toBe('a**b**');
    expect(core.holds(view.state.doc.toString())).toBe(true);
  });

  it('keep the main view on the core when that selection leaves a cell in a spelling of its own', async () => {
    const { core, view } = open(table);
    applyAnswer(view, core.select(0, 1));
    await settled();
    cellEditor(view)!.dispatch({ changes: { from: 0, to: 1, insert: '<b>x</b>' }, selection: { anchor: 8 } });
    await settled();
    expect(view.state.doc.toString()).toBe('<b>x</b>\n**b**\nc\nd');
    view.dispatch({ selection: { anchor: 8, head: 11 } });
    await settled();
    const cell = cellEditor(view)!;
    cell.dispatch({ changes: { from: 0, insert: 'a' }, selection: { anchor: 1 }, userEvent: 'input.type' });
    await settled();
    expect(view.state.doc.toString()).toBe(core.text());
    expect(core.markdown()).toBe('| **x** | a**b** |\n| --- | ---: |\n| c | d |\n');
    expect(cellEditor(view)?.state.doc.toString()).toBe('a**b**');
  });

  it('place a position inside a cell at its cell, so scrolling to the caret shows the cell', () => {
    const { view } = open(`${table}\n\nend`);
    const cell = view.dom.querySelectorAll<HTMLElement>('.cm-folio-cell')[2];
    cell.getBoundingClientRect = () => new DOMRect(10, 200, 50, 20);
    // The text is `a`, `**b**`, `c` and `d` on lines of their own.
    const at = view.coordsAtPos(9, 1);
    expect([at?.top, at?.bottom]).toEqual([200, 220]);
  });

  it('keep an open table over the page when the editor sets its classes anew', async () => {
    const { view } = open(`${table}\n\nend`);
    await settled();
    view.dom.querySelector<HTMLButtonElement>('.cm-folio-table-open')!.click();
    expect(view.dom.classList).toContain('cm-folio-table-lifted');
    // As when the focus moves into a cell.
    view.dispatch({ effects: StateEffect.appendConfig.of(EditorView.editorAttributes.of({ class: 'other' })) });
    expect(view.dom.classList).toContain('cm-folio-table-lifted');
  });

  it('move the width the user set along with the column the caret is in', async () => {
    const saved: (TableLayout | undefined)[] = [];
    const { core, view, tableMenu } = open(table, {
      loadTable: () => ({ widths: [null, 150], shares: [] }),
      saveTable: (_, layout) => saved.push(layout)
    });
    applyAnswer(view, core.select(0, 0));
    await settled();
    (view.dom.querySelector('.cm-folio-table-column') as HTMLElement).click();
    // While the menu is open, a row is added, which draws the table anew,
    // and the caret goes to the second column.
    applyAnswer(view, core.tableRun('InsertRowBelow'));
    applyAnswer(view, core.select(2, 2));
    await settled();
    tableMenu.actions.run('MoveColumnLeft');
    expect(core.markdown()).toBe('| **b** | a |\n| ---: | --- |\n|  |  |\n| d | c |\n');
    expect(saved.at(-1)?.widths).toEqual([150, null]);
  });

  it('keep whether a table fits the text width with the host, by its place among the tables', async () => {
    const saved: [number, TableLayout | undefined][] = [];
    const { view } = open(`${table}\n\n${table}`, {
      loadTable: (index) => (index === 1 ? { widths: [], shares: [], fit: true } : undefined),
      saveTable: (index, layout) => saved.push([index, layout])
    });
    await settled();
    const buttons = Array.from(view.dom.querySelectorAll<HTMLButtonElement>('.cm-folio-table-fit'));
    expect(buttons.map((button) => button.title)).toEqual(['Fit to the text width', 'Size columns by their content']);
    buttons[0].click();
    expect(saved).toEqual([[0, { widths: [null, null], shares: [null, null], fit: true }]]);
    expect(buttons[0].title).toBe('Size columns by their content');
    buttons[1].click();
    expect(saved.at(-1)).toEqual([1, { widths: [null, null], shares: [null, null], fit: false }]);
  });

  it('underline findings in cells and open their menu', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const checker = fakeChecker();
    const menu = vi.fn();
    const { view } = open('| a | b |\n|-|-|\n| x teh | d |\n\nend', { check: checker.check, diagnosticMenu: menu });
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    await vi.advanceTimersByTimeAsync(0);
    const [call] = checker.calls;
    const cell = call.segments.find((segment) => segment.text === 'x teh')!;
    call.done([checkFinding(cell, 'teh', 'style')]);
    await vi.advanceTimersByTimeAsync(0);
    expect(view.dom.querySelector('td [data-diagnostic-kind="style"]')?.textContent).toBe('teh');
    const span = view.dom.querySelector<HTMLElement>('td .cm-folio-diagnostic')!;
    const place = document as unknown as { caretRangeFromPoint?: () => unknown };
    place.caretRangeFromPoint = () => ({ startContainer: span.firstChild, startOffset: 1 });
    try {
      span.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    } finally {
      delete place.caretRangeFromPoint;
    }
    expect(menu.mock.calls[0][0]).toMatchObject({ kind: 'style', word: 'teh' });
    // The cell with the caret draws them in its own editor.
    view.dispatch({ selection: { anchor: menu.mock.calls[0][0].from } });
    await settled();
    const underline = () => cellEditor(view)?.contentDOM.querySelector('[data-diagnostic-kind="style"]')?.textContent;
    expect(underline()).toBe('teh');
    // Findings that come in while it is open reach it too.
    recheck(view);
    await vi.advanceTimersByTimeAsync(0);
    checker.calls[1].done([]);
    await vi.advanceTimersByTimeAsync(0);
    await settled();
    expect(underline()).toBeUndefined();
  });

  it('style links in open and closed cells and ask again on redraw', async () => {
    const missing = new Set(['mindstream://note/gone']);
    const icon = document.createElement('span');
    icon.className = 'missing-icon';
    const { core, view } = open('| [A](mindstream://note/gone) | [B](mindstream://note/gone) |\n|-|-|\n| c | d |\n\nend', {
      linkLook: (link) => (missing.has(link.address) ? { class: 'missing', title: 'Missing', after: icon } : undefined)
    });
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    const closed = Array.from(view.dom.querySelectorAll<HTMLElement>('th .cm-folio-mark-link.missing'));
    expect(closed.map((link) => [link.textContent, link.title])).toEqual([['A', 'Missing'], ['B', 'Missing']]);
    expect(view.dom.querySelectorAll('th .missing-icon')).toHaveLength(2);
    applyAnswer(view, core.select(0, 0));
    await settled();
    const cell = cellEditor(view)!;
    expect(cell.contentDOM.querySelector('.cm-folio-mark-link.missing')?.textContent).toBe('A');
    expect(cell.contentDOM.querySelector('.missing-icon')?.closest('[contenteditable="false"]')).not.toBeNull();
    expect(view.dom.querySelector('th:not(.cm-folio-cell-active) .missing-icon')).not.toBeNull();
    missing.clear();
    view.dispatch({ effects: redraw.of(null) });
    await settled();
    // happy-dom keeps the open cell's old drawing beside its editor, since
    // it lacks `:scope`, so this looks at the editor and the closed cell.
    expect(cell.contentDOM.querySelector('.missing, .missing-icon')).toBeNull();
    expect(view.dom.querySelector('th:not(.cm-folio-cell-active) .missing')).toBeNull();
    expect(view.dom.querySelector('th:not(.cm-folio-cell-active) .missing-icon')).toBeNull();
  });

  it('follow links in cells like in the note, open or not', async () => {
    const opened: string[][] = [];
    const { core, view } = open('| [A](https://a.b) [[Note]] @me x |\n|-|\n| c |\n\nend', {
      openLink: (address, kind) => void opened.push([address, kind])
    });
    const end = view.state.doc.length;
    view.dispatch({ selection: { anchor: end } });
    const press = (root: Element, text: string, init: MouseEventInit = {}) => {
      const part = Array.from(root.querySelectorAll('.cm-folio-mark-link, .cm-folio-atom')).find(
        (part) => part.textContent === text
      )!;
      part.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0, ...init }));
      part.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, cancelable: true, button: 0, ...init }));
      return opened.splice(0);
    };
    const ctrl = { ctrlKey: true };
    const cell = () => view.dom.querySelector('th')!;
    expect(press(cell(), 'A')).toEqual([]);
    view.dispatch({ selection: { anchor: end } });
    expect(press(cell(), 'A', ctrl)).toEqual([['https://a.b', 'link']]);
    expect(press(cell(), 'Note', ctrl)).toEqual([['Note', 'wikilink']]);
    expect(press(cell(), '@me', ctrl)).toEqual([]);

    configure(view, { openLinksOnClick: true });
    view.dispatch({ selection: { anchor: end } });
    expect(press(cell(), 'A')).toEqual([['https://a.b', 'link']]);
    expect(press(cell(), 'Note')).toEqual([['Note', 'wikilink']]);
    expect(view.state.selection.main.head).toBe(end);
    // A press on a link that ends elsewhere puts the caret where it began,
    // also when a peer's text moved the cell meanwhile.
    const link = Array.from(cell().querySelectorAll('.cm-folio-mark-link')).find((part) => part.textContent === 'A')!;
    link.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0 }));
    applyAnswer(view, core.replaceMarkdown('# Hi\n\n| [A](https://a.b) [[Note]] @me x |\n|-|\n| c |\n\nend'), false);
    document.body.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, clientX: 40 }));
    expect(opened).toEqual([]);
    expect(view.state.selection.main.head).toBe(view.state.doc.toString().indexOf(' x') + 2);
    const last = view.state.doc.length;
    view.dispatch({ selection: { anchor: last } });
    // The host decides per link: a link it keeps closed places the caret.
    configure(view, { openLinksOnClick: (address) => address.startsWith('note:') });
    expect(press(cell(), 'A')).toEqual([]);
    expect(view.state.selection.main.head).not.toBe(last);
    view.dispatch({ selection: { anchor: last } });
    expect(press(cell(), 'A', ctrl)).toEqual([['https://a.b', 'link']]);
    configure(view, { openLinksOnClick: true });
    view.dispatch({ selection: { anchor: last } });

    // The cell with the caret, away from its links.
    const inCell = view.state.doc.toString().indexOf(' x') + 2;
    applyAnswer(view, core.select(inCell, inCell));
    await settled();
    const editor = cellEditor(view)!;
    // CodeMirror's own handling of a press that follows nothing needs a
    // real browser.
    const swallow = Prec.lowest(EditorView.domEventHandlers({ mousedown: () => true }));
    editor.dispatch({ effects: StateEffect.appendConfig.of(swallow) });
    expect(press(editor.contentDOM, 'A')).toEqual([['https://a.b', 'link']]);
    expect(press(editor.contentDOM, 'Note')).toEqual([['Note', 'wikilink']]);
    expect(press(editor.contentDOM, '@me')).toEqual([]);
    configure(view, { openLinksOnClick: false });
    expect(press(editor.contentDOM, 'A')).toEqual([]);
    expect(press(editor.contentDOM, 'A', ctrl)).toEqual([['https://a.b', 'link']]);
  });

  it('switch the spellcheck of an open cell with the note', async () => {
    const { view } = open(`${table}\n\nend`, {}, { spellcheck: true });
    view.dispatch({ selection: { anchor: 0 } });
    await settled();
    const spellcheck = () => cellEditor(view)?.contentDOM.getAttribute('spellcheck');
    expect(spellcheck()).toBe('true');
    configure(view, { spellcheck: false });
    await settled();
    expect(spellcheck()).toBe('false');
    configure(view, { spellcheck: true });
    await settled();
    expect(spellcheck()).toBe('true');
  });
});
