import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { EditorSelection, Prec, StateEffect } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Awareness, applyAwarenessUpdate, encodeAwarenessUpdate } from 'y-protocols/awareness';
import * as Y from 'yjs';
import { FolioEditor, initSync } from '../wasm/folio_web.js';
import {
  applyAnswer,
  attachFolio,
  configure,
  createFolio,
  type FolioHost,
  type FolioOptions,
  type FindState,
  folioState,
  type LinkState,
  type LookedLink,
  recheck,
  redraw,
  seedUpdate,
  setPeers,
  setReadOnly
} from './index';
import type { CoreDropPlace } from './core';
import { nearestPlace } from './handles';
import { indentAt } from './looks';
import { checkFinding, fakeChecker } from './test/checker';

initSync({ module: readFileSync(resolve(__dirname, '../wasm/folio_web_bg.wasm')) });

const views: EditorView[] = [];
afterEach(() => {
  views.splice(0).forEach((view) => view.destroy());
  // A click that focused an editor leaves the document's selection behind.
  document.getSelection()?.removeAllRanges();
});

function open(markdown: string, host: FolioHost = {}, options: FolioOptions = {}) {
  const core = new FolioEditor(markdown);
  const view = new EditorView({ state: folioState(core, { check: true, host, ...options }), parent: document.body });
  views.push(view);
  return { core, view };
}

/** Type the way a browser does: one transaction with the change and the
 *  caret behind it. */
function type(view: EditorView, text: string) {
  const { from, to } = view.state.selection.main;
  view.dispatch({
    changes: { from, to, insert: text },
    selection: { anchor: from + text.length },
    userEvent: 'input.type'
  });
}

/** happy-dom reports selection changes of a focused editor in the middle
 *  of an update, which CodeMirror refuses, so the focus is only pretended. */
function focus(view: EditorView, on: boolean) {
  Object.defineProperty(view, 'hasFocus', { get: () => on, configurable: true });
}

function caret(view: EditorView, at: number) {
  view.dispatch({ selection: { anchor: at } });
}

/** Press a key with Ctrl, which is Mod off a Mac. */
function pressMod(view: EditorView, key: string, shiftKey = false) {
  const event = new KeyboardEvent('keydown', { key, ctrlKey: true, shiftKey, bubbles: true, cancelable: true });
  view.contentDOM.dispatchEvent(event);
  return event;
}

/** The keys Folio binds that `hostKeys` leaves to the host, as `pressMod`
 *  takes them. */
const leftToHost = [
  ['z'],
  ['y'],
  ['z', true],
  ['b'],
  ['i'],
  ['e'],
  ['x', true],
  ['Enter'],
  ['Enter', true],
  ['ArrowUp'],
  ['ArrowDown'],
  ['k'],
  ['f']
] as const;

/** A surface that keeps what it was last shown. */
function recorder<State>() {
  return {
    state: null as State | null,
    update(state: State | null) {
      this.state = state;
    }
  };
}

/** Wait until the view drew what it measured, such as an opened popover. */
const measured = (view: EditorView) => new Promise<void>((resolve) => view.requestMeasure({ read() {}, write: resolve }));

describe('folio in CodeMirror', () => {
  it('passes plain typing through and adds what the core adds', () => {
    const { core, view } = open('a');
    caret(view, 1);
    type(view, 'b');
    expect(view.state.doc.toString()).toBe('ab');
    type(view, '(');
    expect(view.state.doc.toString()).toBe('ab()');
    expect(view.state.selection.main.head).toBe(3);
    expect(core.holds(view.state.doc.toString())).toBe(true);
  });

  it('takes the whole emoji when a change cuts it in half', () => {
    for (const [from, to, expected] of [
      [0, 1, 'x'],
      [1, 2, 'x'],
      [1, 3, '']
    ] as const) {
      const { core, view } = open('x');
      caret(view, 0);
      type(view, '😀');
      view.dispatch({ changes: { from, to }, selection: { anchor: from }, userEvent: 'delete' });
      expect(view.state.doc.toString()).toBe(expected);
      expect(core.text()).toBe(expected);
    }
  });

  it('turns `# ` into a heading that keeps its prefix in the text', () => {
    const { core, view } = open('a\n\nb');
    caret(view, 2);
    type(view, '#');
    type(view, ' ');
    expect(view.state.doc.toString()).toBe('a\n# b');
    expect(core.markdown()).toBe('a\n\n# b\n');
  });

  it('runs Enter and undo in the core', () => {
    const { core, view } = open('- one');
    caret(view, 3);
    applyAnswer(view, core.command('enter'));
    expect(view.state.doc.toString()).toBe('one\n');
    expect(core.markdown()).toBe('- one\n- <br>\n');
    applyAnswer(view, core.command('undo'));
    expect(view.state.doc.toString()).toBe('one');
  });

  it('writes a soft line break on Shift-Enter', () => {
    const { core, view } = open('> ab');
    caret(view, 1);
    view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true }));
    expect(view.state.doc.toString()).toBe('a\nb');
    expect(core.markdown()).toBe('> a\n> b\n');
  });

  it('hides markers away from the caret and shows them at it', () => {
    const { view } = open('a **b** c\n\nnext');
    caret(view, view.state.doc.length);
    expect(view.contentDOM.textContent).toContain('a b c');
    caret(view, 4);
    expect(view.contentDOM.textContent).toContain('a **b** c');
  });

  it('shows a callout icon in place of its marker until a click on it', () => {
    const { view } = open('> [!tip] Title\n> body\n\nnext');
    caret(view, view.state.doc.length);
    expect(view.contentDOM.textContent).not.toContain('[!tip]');
    const icon = view.contentDOM.querySelector('.cm-folio-callout-icon') as HTMLElement;
    icon.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    expect(view.state.selection.main.head).toBe('[!tip'.length);
    expect(view.contentDOM.textContent).toContain('[!tip] Title');
  });

  it('counts a callout by its own indent in front of the quotes inside it', () => {
    const quote = (depth: number, callout: boolean) => ({ depth, callout, first: true, last: true });
    // `> [!warning]` holding `> > inner`: the inner bar stands at the
    // callout's text, and the inner text one quote further.
    const inner = [quote(0, true), quote(0, false)];
    expect(indentAt(0, inner, 1)).toEqual({ depth: 0, quotes: 0, callouts: 1 });
    expect(indentAt(0, inner)).toEqual({ depth: 0, quotes: 1, callouts: 1 });
    // A quote around a callout, and a quote in a list item in the callout.
    const deep = [quote(0, false), quote(0, true), quote(1, false)];
    expect(indentAt(1, deep, 1)).toEqual({ depth: 0, quotes: 1, callouts: 0 });
    expect(indentAt(1, deep, 2)).toEqual({ depth: 1, quotes: 1, callouts: 1 });
    expect(indentAt(1, deep)).toEqual({ depth: 1, quotes: 2, callouts: 1 });
  });

  it('drops a dragged block at the depth whose text starts nearest the pointer', () => {
    const note =
      'Intro paragraph.\n\n> Quote line one\n> quote line two\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second\n\nEnd paragraph.';
    const core = new FolioEditor(note);
    const at = (text: string) => core.text().indexOf(text);
    const drop = (target: string, after: boolean): CoreDropPlace[] =>
      core.dropPlaces(at('End paragraph.'), at(target), after);
    // At 16px a list item indents by 24px.
    const lefts = drop('second', false).map((place) => 24 * indentAt(place.depth, place.quoted).depth);
    expect(lefts).toEqual([48, 24, 0]);
    // Crepe nests the block into "child b" 40px right of the list's edge.
    expect(nearestPlace(lefts, 40)).toBe(0);
    expect(nearestPlace(lefts, 30)).toBe(1);
    expect(nearestPlace(lefts, -20)).toBe(2);
    // Behind a quote it goes into the quote or behind it.
    expect(drop('Quote line one', true).map((place) => place.quoted?.length ?? 0)).toEqual([1, 0]);
    core.moveBlockInto(at('End paragraph.'), at('second'), false, nearestPlace(lefts, 40));
    expect(core.markdown()).toContain('  - child b\n\n    End paragraph.\n- second\n');

    // At the top of a quote, 40px in is over its text, so it goes in.
    const quoted = new FolioEditor('Intro paragraph.\n\n> Quote line one\n> quote line two\n\nEnd paragraph.');
    const from = (text: string) => quoted.text().indexOf(text);
    const places: CoreDropPlace[] = quoted.dropPlaces(from('End paragraph.'), from('Quote line one'), false);
    // A quote indents its text by 1em, 16px here.
    const quoteLefts = places.map((place) => {
      const { depth, quotes, callouts } = indentAt(place.depth, place.quoted);
      return 24 * depth + 16 * (quotes + callouts);
    });
    expect(quoteLefts).toEqual([16, 0]);
    quoted.moveBlockInto(from('End paragraph.'), from('Quote line one'), false, nearestPlace(quoteLefts, 40));
    expect(quoted.markdown()).toBe('Intro paragraph.\n\n> End paragraph.\n>\n> Quote line one\n> quote line two\n');
  });

  it('writes a callout title from the one its type gives it', () => {
    const { core, view } = open('> [!warning]\n> body\n\nnext');
    caret(view, view.state.doc.length);
    const title = view.contentDOM.querySelector('.cm-folio-callout-default-title') as HTMLElement;
    title.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    expect(view.state.selection.main.head).toBe('[!warning]'.length);
    expect(view.contentDOM.textContent).not.toContain('Warning');
    type(view, 'M');
    expect(core.markdown()).toBe('> [!warning] M\n> body\n\nnext\n');
  });

  it('ticks a task through its box without scrolling to the caret', () => {
    const { core, view } = open('top\n\n- [ ] todo');
    caret(view, 1);
    const scrolled: boolean[] = [];
    const watch = EditorView.updateListener.of((update) => scrolled.push(...update.transactions.map((tr) => tr.scrollIntoView)));
    view.dispatch({ effects: StateEffect.appendConfig.of(watch) });
    const box = view.contentDOM.querySelector('input.cm-folio-task') as HTMLInputElement;
    box.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    expect(core.markdown()).toBe('top\n\n- [x] todo\n');
    expect(view.state.selection.main.head).toBe(1);
    expect(scrolled).not.toContain(true);
  });

  it('draws a task box and the language of code as inert while read-only', () => {
    const { core, view } = open('- [ ] todo\n\n```rust\nfn a() {}\n```');
    const box = () => view.contentDOM.querySelector('input.cm-folio-task') as HTMLInputElement;
    const language = () => view.contentDOM.querySelector('.cm-folio-code-language')!;
    expect([box().disabled, language().tagName]).toEqual([false, 'BUTTON']);
    setReadOnly(view, true);
    expect([box().disabled, language().tagName, language().textContent]).toEqual([true, 'SPAN', 'rust']);
    box().dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    expect(core.markdown()).toBe('- [ ] todo\n\n```rust\nfn a() {}\n```\n');
    setReadOnly(view, false);
    expect([box().disabled, language().tagName]).toEqual([false, 'BUTTON']);
  });

  it('shows what another replica wrote', () => {
    const left = open('shared');
    const right = new FolioEditor('');
    const replica = FolioEditor.replica();
    const view = new EditorView({ state: folioState(replica, { check: true }), parent: document.body });
    views.push(view);
    applyAnswer(view, replica.applyUpdate(left.core.encodeUpdate(undefined)));
    expect(view.state.doc.toString()).toBe('shared');
    caret(left.view, 6);
    type(left.view, '!');
    applyAnswer(view, replica.applyUpdate(left.core.encodeUpdate(replica.stateVector())));
    expect(view.state.doc.toString()).toBe('shared!');
    right.free();
  });

  it('draws a formula block away from the caret and its source at it', () => {
    const drawn: string[] = [];
    const host: FolioHost = {
      renderMath: (source, display, element) => {
        drawn.push(`${display}:${source}`);
        element.textContent = `[${source}]`;
      }
    };
    const { view } = open('a\n\n$$\nx^2\n$$', host);
    caret(view, 0);
    expect(view.dom.querySelector('.cm-folio-math-block')?.textContent).toBe('[x^2]');
    expect(view.contentDOM.textContent).not.toContain('x^2]x^2');
    caret(view, 2);
    expect(view.contentDOM.querySelector('.cm-folio-math-block.cm-folio-preview')).not.toBeNull();
    const source = view.contentDOM.querySelector('.cm-folio-math.cm-folio-first');
    expect(source?.getAttribute('spellcheck')).toBe('false');
    expect(source?.classList.contains('cm-placeholder')).toBe(true);
    // The fences stand around the source, and the picture under them.
    expect(view.contentDOM.textContent).toBe('a$$x^2$$[x^2]');
    expect(drawn).toContain('true:x^2');
    caret(view, 0);
    expect(view.state.doc.toString()).toBe('a\nx^2');
  });

  it('draws the markers of code and of a formula at the caret inside their chip', () => {
    const { view } = open('a `b` c $x$');
    caret(view, 3);
    expect(view.contentDOM.querySelector('.cm-folio-code-span')?.textContent).toBe('`b`');
    expect(view.contentDOM.querySelectorAll('.cm-folio-code-span .cm-folio-marker').length).toBe(2);
    caret(view, 9);
    const markers = view.contentDOM.querySelectorAll('.cm-folio-atom-math .cm-folio-marker');
    expect(Array.from(markers, (marker) => marker.textContent)).toEqual(['$', '$']);
  });

  it('puts the fences of the code block at the caret into its text', () => {
    const { view } = open('a\n\n```rust\nfn a() {}\n```');
    caret(view, 2);
    expect(view.state.doc.toString()).toBe('a\n```rust\nfn a() {}\n```');
    const markers = view.contentDOM.querySelectorAll('.cm-folio-code_block .cm-folio-marker');
    expect(Array.from(markers, (marker) => marker.textContent)).toEqual(['```rust', '```']);
    expect(view.contentDOM.querySelector('.cm-folio-box-top .cm-folio-code-language')?.textContent).toBe('rust');
    // A note that opens with code starts with the caret in the code.
    expect(open('```\nx\n```').view.state.selection.main.head).toBe(4);
    // Without its closing fence the block is text, and with it code again.
    const end = view.state.doc.length;
    view.dispatch({ changes: { from: end - 1, to: end }, selection: { anchor: end - 1 }, userEvent: 'delete' });
    expect(view.contentDOM.querySelector('.cm-folio-code_block')).toBeNull();
    type(view, '`');
    expect(view.contentDOM.querySelector('.cm-folio-code_block')).not.toBeNull();
  });

  it('selects a line with a triple click and leaves the next block closed', () => {
    const { view } = open('a **b**\n\n$$\nx^2\n$$');
    // happy-dom has no layout, so the press lands where the test says.
    view.posAtCoords = () => 2;
    view.posAndSideAtCoords = () => ({ pos: 2, assoc: 1 });
    const line = view.contentDOM.querySelector('.cm-line') as HTMLElement;
    line.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0, detail: 3 }));
    document.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, button: 0 }));
    expect(view.state.selection.main).toMatchObject({ from: 0, to: 7 });
    expect(view.dom.querySelector('.cm-folio-math-block')?.classList.contains('cm-folio-preview')).toBe(false);
  });

  it('extends the selection to a picture or a formula block on a shift click', () => {
    const source = '![a cat](https://example.com/cat.png)';
    const { view } = open(`a\n\n${source}\n\n$$\nx^2\n$$`);
    view.focus();
    caret(view, 0);
    const shift = { bubbles: true, cancelable: true, button: 0, shiftKey: true };
    view.contentDOM.querySelector('img.cm-folio-image')?.dispatchEvent(new MouseEvent('click', shift));
    expect(view.state.selection.main).toMatchObject({ anchor: 0, head: 2 + source.length });
    caret(view, 0);
    view.dom.querySelector('.cm-folio-math-block')?.dispatchEvent(new MouseEvent('mousedown', shift));
    // The head is in the formula, behind the opening fence that shows now.
    expect(view.state.selection.main).toMatchObject({ anchor: 0, head: 6 + source.length });
  });

  it('draws a formula in a line and a Mermaid block through the host', () => {
    const host: FolioHost = {
      renderMath: (source, _display, element) => void (element.textContent = `<${source}>`),
      renderDiagram: (source, element) => void (element.textContent = `diagram ${source.length}`)
    };
    const { view } = open('see $y$\n\n```mermaid\ngraph LR\n```\n\nend', host);
    caret(view, view.state.doc.length);
    expect(view.contentDOM.querySelector('.cm-folio-formula')?.textContent).toBe('<y>');
    expect(view.dom.querySelector('.cm-folio-diagram')?.textContent).toBe('diagram 8');
    const drawn = Array.from(view.dom.querySelectorAll('.cm-folio-formula, .cm-folio-diagram'));
    expect(drawn.map((element) => element.getAttribute('spellcheck'))).toEqual(['false', 'false']);
    expect(drawn.every((element) => element.classList.contains('cm-placeholder'))).toBe(true);
  });

  it('switches formulas, diagrams and callouts while the note is open', () => {
    const host: FolioHost = {
      renderMath: (source, _display, element) => void (element.textContent = `<${source}>`),
      renderDiagram: (source, element) => void (element.textContent = `diagram ${source.length}`)
    };
    const markdown = 'see $y$\n\n> [!tip] Title\n\n```mermaid\ngraph LR\n```\n\nend\n';
    const { core, view } = open(markdown, host, { math: false });
    caret(view, view.state.doc.length);
    const drawn = () => view.dom.querySelectorAll('.cm-folio-formula, .cm-folio-diagram, .cm-folio-callout-icon').length;
    expect(view.contentDOM.textContent).toContain('see $y$');
    expect(drawn()).toBe(2);
    configure(view, { mermaid: false, callouts: false });
    expect(drawn()).toBe(0);
    expect(view.contentDOM.textContent).toContain('[!tip] Title');
    configure(view, { math: true });
    expect(view.contentDOM.querySelector('.cm-folio-formula')?.textContent).toBe('<y>');
    expect(core.markdown()).toBe(markdown);
  });

  it('lets diagrams draw links and images only once the host turns them on', () => {
    const asked: boolean[] = [];
    const host: FolioHost = { renderDiagram: (_source, _element, external) => void asked.push(external) };
    const { view } = open('```mermaid\ngraph LR\n```\n\nend', host);
    expect(asked).toEqual([false]);
    configure(view, { diagramExternal: true });
    expect(asked).toEqual([false, true]);
    open('```mermaid\ngraph LR\n```', host, { diagramExternal: true });
    expect(asked).toEqual([false, true, true]);
  });

  it('colors code with the tokens of the host', () => {
    const host: FolioHost = {
      highlight: (info, code) => (info === 'js' ? [{ from: 0, to: code.indexOf(' '), className: 'tok-keyword' }] : [])
    };
    const { view } = open('```js\nlet a\n```', host);
    expect(view.contentDOM.querySelector('.tok-keyword')?.textContent).toBe('let');
    const line = view.contentDOM.querySelector('.cm-folio-code_block');
    expect(line?.getAttribute('spellcheck')).toBe('false');
    expect(line?.classList.contains('cm-placeholder')).toBe(true);
  });

  it('shows an image by its URL away from the caret', () => {
    const { view } = open('![a cat](https://example.com/cat.png)\n\nend');
    caret(view, view.state.doc.length);
    const image = view.contentDOM.querySelector('img.cm-folio-image') as HTMLImageElement;
    expect(image.getAttribute('src')).toBe('https://example.com/cat.png');
    caret(view, 3);
    expect(view.contentDOM.querySelector('img')).toBeNull();
  });

  it('shows a picture once its URL comes, in a cell too, and asks once per source until redraw', async () => {
    const asked: { src: string; url: Promise<string | undefined>; settle(url: string | undefined): void }[] = [];
    const imageUrl = (src: string) => {
      let settle: (url: string | undefined) => void = () => {};
      const url = new Promise<string | undefined>((resolve) => (settle = resolve));
      asked.push({ src, url, settle });
      return url;
    };
    const folio = await createFolio({
      parent: document.body,
      markdown: '![cat](cat.png)\n\n| ![cat](cat.png) | b |\n|-|-|\n| c | d |\n\nend',
      host: { imageUrl }
    });
    const end = folio.view.state.doc.length;
    caret(folio.view, end);
    const pictures = () => Array.from(folio.view.dom.querySelectorAll('img.cm-folio-image'), (image) => image.getAttribute('src'));
    expect(folio.view.dom.querySelectorAll('.cm-folio-image-loading')).toHaveLength(2);
    expect(asked.map(({ src }) => src)).toEqual(['cat.png']);
    asked[0].settle('blob:one');
    await asked[0].url;
    expect(pictures()).toEqual(['blob:one', 'blob:one']);
    expect(folio.view.dom.querySelector('.cm-folio-image-loading')).toBeNull();
    // Drawing again takes the URL it has.
    caret(folio.view, 3);
    caret(folio.view, end);
    expect(asked).toHaveLength(1);
    // `redraw` asks again and shows the old picture until the new URL comes.
    folio.redraw();
    expect(asked.map(({ src }) => src)).toEqual(['cat.png', 'cat.png']);
    expect(pictures()).toEqual(['blob:one', 'blob:one']);
    asked[1].settle('blob:two');
    await asked[1].url;
    expect(pictures()).toEqual(['blob:two', 'blob:two']);
    folio.redraw();
    asked[2].settle(undefined);
    await asked[2].url;
    expect(pictures()).toEqual([]);
    folio.destroy();
  });

  it('lets the host style links, wikilinks and mentions and asks again on redraw', () => {
    const missing = new Set(['mindstream://note/gone', 'Gone']);
    const icon = document.createElement('span');
    icon.className = 'missing-icon';
    icon.textContent = '!';
    const asked: LookedLink[] = [];
    const { view } = open('[A](mindstream://note/gone) [[Gone]] @me\n\nend', {
      linkLook(link) {
        asked.push(link);
        if (link.kind === 'mention') return { class: 'self' };
        if (!missing.has(link.address)) return undefined;
        return { class: 'missing', attributes: { 'data-note': link.address }, title: 'Missing note', after: icon };
      }
    });
    caret(view, view.state.doc.length);
    expect(asked).toEqual(
      expect.arrayContaining([
        { kind: 'link', address: 'mindstream://note/gone', label: 'A' },
        { kind: 'wikilink', address: 'Gone', label: 'Gone' },
        { kind: 'mention', address: 'me', label: '@me' }
      ])
    );
    const link = view.contentDOM.querySelector<HTMLElement>('.cm-folio-mark-link.missing')!;
    expect([link.textContent, link.dataset.note, link.title]).toEqual(['A', 'mindstream://note/gone', 'Missing note']);
    const atom = view.contentDOM.querySelector<HTMLElement>('.cm-folio-atom.missing')!;
    expect([atom.textContent, atom.dataset.note, atom.title]).toEqual(['Gone', 'Gone', 'Missing note']);
    expect(view.contentDOM.querySelector('.self')?.textContent).toBe('@me');
    const icons = view.contentDOM.querySelectorAll('.missing-icon');
    expect(icons).toHaveLength(2);
    icons.forEach((drawn) => expect(drawn.closest('[contenteditable="false"]')).not.toBeNull());
    // The icon takes no place in the text: one step moves the caret past it.
    caret(view, 2);
    view.dispatch({ selection: EditorSelection.create([view.moveByChar(view.state.selection.main, true)]) });
    expect(view.state.selection.main.head).toBe(3);
    // The source of an atom at the caret keeps the look.
    const at = view.state.doc.toString().indexOf('[[') + 3;
    caret(view, at);
    expect(view.contentDOM.querySelector('.cm-folio-atom-wikilink.missing')?.textContent).toBe('[[Gone]]');
    missing.clear();
    view.dispatch({ effects: redraw.of(null) });
    expect(view.contentDOM.querySelector('.missing, .missing-icon')).toBeNull();
  });

  it('follows links and wikilinks on Ctrl-click, and on a plain click while openLinksOnClick is on', () => {
    const opened: string[][] = [];
    const { view } = open('[A](https://a.b) [[Note]] @me [N](note:n)\n\nend', {
      openLink: (address, kind) => void opened.push([address, kind])
    });
    // CodeMirror's own handling of a press needs a real browser. The next
    // test runs it for a click and a drag.
    const swallow = Prec.lowest(EditorView.domEventHandlers({ mousedown: () => true }));
    view.dispatch({ effects: StateEffect.appendConfig.of(swallow) });
    const end = view.state.doc.length;
    caret(view, end);
    const part = (selector: string, text: string) =>
      Array.from(view.contentDOM.querySelectorAll(selector)).find((part) => part.textContent === text)!;
    const mouse = (type: string, init: MouseEventInit) =>
      new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: 1, ...init });
    const press = (selector: string, text: string, init: MouseEventInit = {}) => {
      part(selector, text).dispatchEvent(mouse('mousedown', init));
      part(selector, text).dispatchEvent(mouse('mouseup', { ...init, buttons: 0 }));
      return opened.splice(0);
    };
    const ctrl = { ctrlKey: true };
    expect(press('.cm-folio-mark-link', 'A')).toEqual([]);
    expect(press('.cm-folio-atom', 'Note')).toEqual([]);
    expect(press('.cm-folio-mark-link', 'A', ctrl)).toEqual([['https://a.b', 'link']]);
    expect(press('.cm-folio-atom', 'Note', { metaKey: true })).toEqual([['Note', 'wikilink']]);
    expect(press('.cm-folio-atom', '@me', ctrl)).toEqual([]);

    configure(view, { openLinksOnClick: true });
    caret(view, end);
    expect(press('.cm-folio-mark-link', 'A')).toEqual([['https://a.b', 'link']]);
    expect(press('.cm-folio-atom', 'Note')).toEqual([['Note', 'wikilink']]);
    expect(view.state.selection.main.head).toBe(end);
    expect(press('.cm-folio-atom', '@me')).toEqual([]);
    expect(press('.cm-folio-mark-link', 'A', { shiftKey: true })).toEqual([]);
    // With the caret in a link its source shows, and a plain click there
    // places the caret to edit it.
    caret(view, 2);
    expect(press('.cm-folio-mark-link', 'A')).toEqual([]);
    expect(press('.cm-folio-marker', '](https://a.b)', ctrl)).toEqual([['https://a.b', 'link']]);
    const wikilink = view.state.doc.toString().indexOf('[[') + 3;
    caret(view, wikilink);
    expect(press('.cm-folio-atom-wikilink', '[[Note]]')).toEqual([]);
    expect(press('.cm-folio-atom-wikilink', '[[Note]]', ctrl)).toEqual([['Note', 'wikilink']]);

    // The host decides per link: only note links open on a plain click.
    configure(view, { openLinksOnClick: (address) => address.startsWith('note:') });
    caret(view, end);
    expect(press('.cm-folio-mark-link', 'N')).toEqual([['note:n', 'link']]);
    expect(press('.cm-folio-mark-link', 'A')).toEqual([]);
    expect(press('.cm-folio-atom', 'Note')).toEqual([]);
    expect(press('.cm-folio-mark-link', 'A', ctrl)).toEqual([['https://a.b', 'link']]);

    configure(view, { openLinksOnClick: false });
    caret(view, end);
    expect(press('.cm-folio-mark-link', 'A')).toEqual([]);
    expect(press('.cm-folio-mark-link', 'N')).toEqual([]);
    expect(press('.cm-folio-mark-link', 'A', ctrl)).toEqual([['https://a.b', 'link']]);
  });

  it('opens a link on a click that ends on it, and selects on a drag that starts there', () => {
    for (const init of [{}, { ctrlKey: true }]) {
      const opened: string[] = [];
      const { core, view } = open('[A](https://a.b) b\n\nend', { openLink: (address) => void opened.push(address) }, {
        openLinksOnClick: true
      });
      Object.defineProperty(view, 'hasFocus', { get: () => true });
      view.dispatch({});
      const end = view.state.doc.length;
      caret(view, end);
      const mouse = (type: string, more: MouseEventInit) =>
        new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: 1, ...init, ...more });
      const link = view.contentDOM.querySelector('.cm-folio-mark-link')!;
      link.dispatchEvent(mouse('mousedown', {}));
      expect(opened).toEqual([]);
      link.dispatchEvent(mouse('mouseup', { clientX: 2, buttons: 0 }));
      expect(opened.splice(0)).toEqual(['https://a.b']);
      expect(view.state.selection.main.head).toBe(end);
      // A drag that starts on the link selects from there and opens
      // nothing, also when a peer's text moved the link meanwhile.
      view.posAtCoords = () => 1;
      link.dispatchEvent(mouse('mousedown', {}));
      applyAnswer(view, core.replaceMarkdown('Hi [A](https://a.b) b\n\nend'), false);
      view.posAtCoords = () => view.state.doc.length;
      document.dispatchEvent(mouse('mousemove', { clientX: 40 }));
      view.contentDOM.dispatchEvent(mouse('mouseup', { clientX: 40, buttons: 0 }));
      expect(opened).toEqual([]);
      expect(view.state.selection.main.anchor).toBe(4);
      expect(view.state.selection.main.head).toBe(view.state.doc.length);
    }
    // A link the host keeps closed takes a plain click like any text.
    const opened: string[] = [];
    const { view } = open('[A](https://a.b) b\n\nend', { openLink: (address) => void opened.push(address) }, {
      openLinksOnClick: (address) => address.startsWith('note:')
    });
    Object.defineProperty(view, 'hasFocus', { get: () => true });
    view.dispatch({});
    caret(view, view.state.doc.length);
    view.posAndSideAtCoords = () => ({ pos: 1, assoc: 1 });
    const mouse = (type: string, init: MouseEventInit = {}) =>
      new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: 1, detail: 1, ...init });
    const link = view.contentDOM.querySelector('.cm-folio-mark-link')!;
    link.dispatchEvent(mouse('mousedown'));
    link.dispatchEvent(mouse('mouseup', { buttons: 0 }));
    expect(opened).toEqual([]);
    expect(view.state.selection.main.head).toBe(1);
  });

  it('keeps a pasted picture with the host and puts in its image', async () => {
    const stored: string[] = [];
    let kept: () => void = () => {};
    const host: FolioHost = {
      storeFile: async (file) => {
        stored.push(file.name);
        // The user goes on while the host keeps the file.
        await new Promise<void>((resolve) => (kept = resolve));
        return `assets/${file.name}`;
      }
    };
    const core = new FolioEditor('a\n\nb');
    let changed: () => void = () => {};
    const done = new Promise<void>((resolve) => (changed = resolve));
    const view = new EditorView({
      state: folioState(core, { check: true, host }, [
        EditorView.updateListener.of((update) => update.docChanged && changed())
      ]),
      parent: document.body
    });
    views.push(view);
    caret(view, 1);
    const paste = new Event('paste', { bubbles: true, cancelable: true });
    const file = new File(['x'], 'cat.png', { type: 'image/png' });
    Object.defineProperty(paste, 'clipboardData', { value: { files: [file], getData: () => '' } });
    view.contentDOM.dispatchEvent(paste);
    caret(view, 3);
    kept();
    await done;
    expect(stored).toEqual(['cat.png']);
    expect(core.markdown()).toBe('a![](assets/cat.png)\n\nb\n');
  });

  it('hands every pasted file to the host and puts in a picture by its type or name, else a link', async () => {
    const stored: string[] = [];
    const host: FolioHost = {
      storeFile: async (file) => {
        stored.push(`${file.name}:${file.type}`);
        return file.name === 'secret.txt' ? undefined : `assets/${file.name}`;
      }
    };
    const core = new FolioEditor('a');
    let changes = 0;
    let changed: () => void = () => {};
    const done = new Promise<void>((resolve) => (changed = resolve));
    const view = new EditorView({
      state: folioState(core, { check: true, host }, [
        EditorView.updateListener.of((update) => update.docChanged && ++changes === 2 && changed())
      ]),
      parent: document.body
    });
    views.push(view);
    caret(view, 1);
    const paste = new Event('paste', { bubbles: true, cancelable: true });
    // A native drag on Linux can leave the type empty.
    const files = [
      new File(['x'], 'shot.png', { type: '' }),
      new File(['x'], 'secret.txt', { type: 'text/plain' }),
      new File(['x'], 'notes [1].pdf', { type: 'application/pdf' })
    ];
    Object.defineProperty(paste, 'clipboardData', { value: { files, getData: () => '' } });
    view.contentDOM.dispatchEvent(paste);
    await done;
    expect(stored).toEqual(['shot.png:', 'secret.txt:text/plain', 'notes [1].pdf:application/pdf']);
    expect(core.markdown()).toBe('a![](assets/shot.png)[notes [1].pdf](<assets/notes [1].pdf>)\n');
  });

  it('pastes the text that came with files the host turned down', async () => {
    for (const text of ['**sum** 42', '']) {
      let answered: Promise<string | undefined> = Promise.resolve(undefined);
      const { core, view } = open('a', { storeFile: () => (answered = Promise.resolve(undefined)) });
      caret(view, 1);
      const paste = new Event('paste', { bubbles: true, cancelable: true });
      // A spreadsheet hands over a picture of the cells along with their text.
      const files = [new File(['x'], 'cells.png', { type: 'image/png' })];
      Object.defineProperty(paste, 'clipboardData', { value: { files, getData: () => text } });
      view.contentDOM.dispatchEvent(paste);
      await answered;
      expect(core.markdown()).toBe(text ? 'a**sum** 42\n' : 'a\n');
      if (text) {
        applyAnswer(view, core.command('undo'));
        expect(core.markdown()).toBe('a\n');
      }
    }
  });

  it('shows the caret and selection of a peer where its text went', () => {
    let sent: Uint8Array | undefined;
    const left = open('hello world', { presence: (selection) => (sent = selection) });
    const replica = FolioEditor.replica();
    const right = new EditorView({ state: folioState(replica, { check: true }), parent: document.body });
    views.push(right);
    applyAnswer(right, replica.applyUpdate(left.core.encodeUpdate(undefined)));
    left.view.dispatch({ selection: { anchor: 6, head: 11 } });
    setPeers(right, [{ id: 1, name: 'Ada', color: 'red', selection: sent }]);
    expect(right.contentDOM.querySelector('.cm-folio-peer-name')?.textContent).toBe('Ada');
    expect(right.contentDOM.querySelector('.cm-folio-peer-selection')?.textContent).toBe('world');
    caret(right, 0);
    type(right, 'oh, ');
    expect(right.contentDOM.querySelector('.cm-folio-peer-selection')?.textContent).toBe('world');
  });

  it('shares carets through a y-protocols awareness, as y-prosemirror does', async () => {
    const [ours, theirs] = [new Awareness(new Y.Doc()), new Awareness(new Y.Doc())];
    for (const [from, to] of [[ours, theirs], [theirs, ours]]) {
      from.on('update', ({ added, updated, removed }: Record<string, number[]>, origin: unknown) => {
        if (origin !== 'wire') applyAwarenessUpdate(to, encodeAwarenessUpdate(from, [...added, ...updated, ...removed]), 'wire');
      });
    }
    ours.setLocalStateField('user', { name: 'Ada', color: 'red' });
    theirs.setLocalStateField('user', { name: 'Bo', color: 'blue' });
    const listening = vi.spyOn(ours, 'on');
    const leaving = vi.spyOn(ours, 'off');
    let sent: Uint8Array | undefined;
    const host = { presence: (selection?: Uint8Array) => (sent = selection) };
    const one = await createFolio({ parent: document.body, markdown: 'hello world', awareness: ours, host });
    const two = await createFolio({ parent: document.body, awareness: theirs });
    two.applyUpdate(one.encodeUpdate());
    one.on('update', (update) => two.applyUpdate(update, 'wire'));
    two.on('update', (update) => one.applyUpdate(update, 'wire'));
    const carets = (folio: typeof one) =>
      Array.from(folio.view.contentDOM.querySelectorAll<HTMLElement>('.cm-folio-peer-name'), (name) => [
        name.textContent,
        name.style.background
      ]);
    const selected = (folio: typeof one) =>
      folio.view.contentDOM.querySelector('.cm-folio-peer-selection')?.textContent;

    focus(one.view, true);
    one.view.dispatch({ selection: { anchor: 6, head: 11 } });
    focus(two.view, true);
    caret(two.view, 0);
    expect(carets(two)).toEqual([['Ada', 'red']]);
    expect(selected(two)).toBe('world');
    expect(carets(one)).toEqual([['Bo', 'blue']]);
    // Peers the host sets show beside those of the awareness.
    two.setPeers([{ id: 'host', name: 'Cy', color: 'green', selection: sent }]);
    expect(carets(two).sort()).toEqual([['Ada', 'red'], ['Cy', 'green']]);
    two.setPeers([]);

    // Bo types in front of Ada's selection.
    type(two.view, 'oh, ');
    expect(two.markdown()).toBe('oh, hello world\n');
    expect(selected(two)).toBe('world');

    // A blur takes Ada's caret away, and the focus brings it back.
    focus(one.view, false);
    one.view.contentDOM.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
    expect(carets(two)).toEqual([]);
    one.view.dispatch({});
    focus(one.view, true);
    one.view.dispatch({});
    expect(selected(two)).toBe('world');

    // Bo leaves.
    theirs.setLocalState(null);
    expect(carets(one)).toEqual([]);
    theirs.setLocalState({ user: { name: 'Bo', color: 'blue' } });
    two.view.dispatch({ selection: { anchor: 1 } });
    expect(carets(one)).toEqual([['Bo', 'blue']]);

    one.destroy();
    expect(ours.getLocalState()).toEqual({ user: { name: 'Ada', color: 'red' }, folio: null });
    expect(carets(two)).toEqual([]);
    const listener = listening.mock.calls.find(([event]) => event === 'change')![1];
    expect(leaving).toHaveBeenCalledWith('change', listener);
    two.destroy();
    ours.destroy();
    theirs.destroy();
  });

  it('makes an editor in one call and tells local changes from remote ones', async () => {
    const changes: boolean[] = [];
    const one = await createFolio({ parent: document.body, markdown: 'one', onChange: (local) => changes.push(local) });
    const two = await createFolio({ parent: document.body });
    two.applyUpdate(one.encodeUpdate());
    expect(two.markdown()).toBe('one\n');
    caret(one.view, 3);
    type(one.view, '!');
    two.applyUpdate(one.encodeUpdate(two.stateVector()));
    one.applyUpdate(two.encodeUpdate(one.stateVector()));
    expect(changes).toEqual([true]);
    expect(two.view.state.doc.toString()).toBe('one!');
    one.destroy();
    two.destroy();
  });

  it('seeds a synced note without state the same on every device and opens one with state from it', async () => {
    const body = '# Note\n\n- one @ada';
    const one = await createFolio({ parent: document.body, state: new Uint8Array(), markdown: body, mentions: false });
    // An empty `Y.Doc` gives these two bytes.
    const two = await createFolio({ parent: document.body, state: new Uint8Array([0, 0]), markdown: body, mentions: false });
    expect(two.encodeUpdate()).toEqual(one.encodeUpdate());
    const seeded = FolioEditor.replica({ mentions: false });
    seeded.applyUpdate(seedUpdate(body, { mentions: false }));
    expect(one.encodeUpdate()).toEqual(seeded.encodeUpdate(undefined));
    seeded.free();

    caret(one.view, one.view.state.doc.line(1).to);
    type(one.view, '!');
    const three = await createFolio({ parent: document.body, state: one.encodeUpdate(), markdown: body, mentions: false });
    expect(three.markdown()).toBe(one.markdown());
    two.applyUpdate(one.encodeUpdate(two.stateVector()));
    expect(two.markdown()).toBe('# Note!\n\n- one @ada\n');
    // Later edits carry the editor's own client id.
    caret(two.view, two.view.state.doc.line(1).to);
    type(two.view, 'x');
    caret(three.view, three.view.state.doc.line(1).to);
    type(three.view, 'y');
    two.applyUpdate(three.encodeUpdate(two.stateVector()));
    three.applyUpdate(two.encodeUpdate(three.stateVector()));
    expect(three.markdown()).toBe(two.markdown());
    expect(two.markdown()).toMatch(/^# Note!(xy|yx)\n/);
    for (const folio of [one, two, three]) folio.destroy();
  });

  it('opens a synced note whose blocks were all deleted as it is, without seeding it again', async () => {
    const old = FolioEditor.replica();
    old.applyUpdate(seedUpdate('# Old'));
    // A Yjs update with no structs that deletes every item of the seed's
    // one client: its state vector is [1 client, id, clock].
    const read = (bytes: Uint8Array, at: number): [number, number] => {
      let [value, scale] = [0, 1];
      for (;;) {
        const byte = bytes[at++];
        value += (byte & 0x7f) * scale;
        scale *= 128;
        if (byte < 0x80) return [value, at];
      }
    };
    const write = (value: number) => {
      const out: number[] = [];
      for (; value >= 0x80; value = Math.floor(value / 128)) out.push((value % 128) | 0x80);
      return [...out, value];
    };
    const vector = old.stateVector();
    const [client, at] = read(vector, 1);
    const [clock] = read(vector, at);
    old.applyUpdate(new Uint8Array([0, 1, ...write(client), 1, 0, ...write(clock)]));
    const state = old.encodeUpdate(undefined);
    expect(old.view(0, 0).blocks).toEqual([]);
    old.free();

    const folio = await createFolio({ parent: document.body, state, markdown: '# New' });
    expect(folio.view.state.doc.toString()).toBe('');
    expect(folio.stateVector()).toEqual(vector);
    folio.destroy();
  });

  it('reports every change as one update, with the origin it came in with, as a Yjs document does', async () => {
    const folio = await createFolio({ parent: document.body, markdown: 'one two\n\nthree' });
    const peer = await createFolio({ parent: document.body });
    peer.applyUpdate(folio.encodeUpdate());
    const sent: [Uint8Array, unknown][] = [];
    folio.on('update', (update, origin) => sent.push([update, origin]));
    const heard: unknown[] = [];
    const listen = (_: Uint8Array, origin: unknown) => heard.push(origin);
    peer.on('update', listen);
    const once = (write: () => void) => {
      const before = sent.length;
      write();
      expect(sent.length - before).toBe(1);
    };

    // A deletion leaves the state vector as it was.
    const vector = folio.stateVector();
    once(() => folio.view.dispatch({ changes: { from: 3, to: 7 }, userEvent: 'delete' }));
    expect(folio.stateVector()).toEqual(vector);
    caret(folio.view, 3);
    once(() => type(folio.view, '!'));
    once(() => folio.run('undo'));
    once(() => folio.run('redo'));
    once(() => folio.insertMarkdown('**two**\n\n- four'));
    folio.view.dispatch({ selection: { anchor: 0, head: 3 } });
    once(() => folio.run('strong'));
    once(() => folio.replaceMarkdown('# one\n\nthree'));
    expect(sent.map(([, origin]) => origin)).toEqual(sent.map(() => null));

    for (const [update] of sent) peer.applyUpdate(update, 'wire');
    expect(peer.markdown()).toBe(folio.markdown());
    expect(heard).toEqual(sent.map(() => 'wire'));
    // What the peer already holds is no change.
    peer.applyUpdate(folio.encodeUpdate(), 'again');
    expect(heard).not.toContain('again');
    peer.off('update', listen);
    caret(peer.view, 0);
    type(peer.view, 'x');
    expect(heard).toHaveLength(sent.length);
    folio.destroy();
    peer.destroy();
  });

  it('reports no update for an edit refused while read-only', async () => {
    const folio = await createFolio({ parent: document.body, markdown: 'one\n\n- [ ] two' });
    const sent: Uint8Array[] = [];
    folio.on('update', (update) => sent.push(update));
    folio.setReadOnly(true);
    caret(folio.view, 3);
    folio.view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    type(folio.view, '!');
    folio.insertMarkdown('four');
    for (const command of ['backspace', 'strong', 'undo', 'heading_1']) folio.run(command);
    expect(folio.markdown()).toBe('one\n\n- [ ] two\n');
    expect(sent).toEqual([]);
    // The host's replace still goes through.
    folio.replaceMarkdown('five');
    expect(sent).toHaveLength(1);
    folio.destroy();
  });

  it('turns read-only while open, refuses every edit and still takes updates from others', async () => {
    const changes: boolean[] = [];
    const stored: string[] = [];
    const folio = await createFolio({
      parent: document.body,
      markdown: 'one',
      host: {
        storeFile: async (file) => {
          stored.push(file.name);
          return 'cat.png';
        }
      },
      onChange: (local) => changes.push(local)
    });
    const peer = await createFolio({ parent: document.body });
    peer.applyUpdate(folio.encodeUpdate());
    expect(folio.readOnly()).toBe(false);
    folio.setReadOnly(true);
    expect(folio.readOnly()).toBe(true);
    expect(folio.view.state.readOnly).toBe(true);

    caret(folio.view, 3);
    folio.view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true, cancelable: true }));
    const paste = new Event('paste', { bubbles: true, cancelable: true });
    const file = new File(['x'], 'cat.png', { type: 'image/png' });
    Object.defineProperty(paste, 'clipboardData', { value: { files: [file], getData: () => '' } });
    folio.view.contentDOM.dispatchEvent(paste);
    // A change that reaches the view anyway is taken back.
    type(folio.view, '!');
    expect(stored).toEqual([]);
    expect(folio.view.state.doc.toString()).toBe('one');
    expect(folio.markdown()).toBe('one\n');
    expect(changes).toEqual([]);

    caret(peer.view, 3);
    type(peer.view, '?');
    folio.applyUpdate(peer.encodeUpdate(folio.stateVector()));
    expect(folio.markdown()).toBe('one?\n');
    expect(changes).toEqual([false]);

    folio.setReadOnly(false);
    caret(folio.view, 4);
    type(folio.view, '!');
    expect(folio.markdown()).toBe('one?!\n');
    folio.destroy();
    peer.destroy();
  });

  it('replaces the note outside undo, while read-only too, and tells the host to save', async () => {
    const changes: boolean[] = [];
    const folio = await createFolio({ parent: document.body, markdown: 'one\n\ntwo', onChange: (local) => changes.push(local) });
    caret(folio.view, 3);
    type(folio.view, '!');
    folio.setReadOnly(true);
    folio.replaceMarkdown('one!\n\nthree');
    expect(folio.view.state.doc.toString()).toBe('one!\nthree');
    expect(changes).toEqual([true, true]);
    folio.setReadOnly(false);
    // Undo takes back what the user typed, not the replace.
    expect(folio.run('undo')).toBe(true);
    expect(folio.markdown()).toBe('one\n\nthree\n');
    expect(folio.run('undo')).toBe(false);
    expect(folio.view.state.doc.toString()).toBe('one\nthree');
    folio.destroy();
  });

  it('inserts Markdown at the caret in one undo step, but not while read-only', async () => {
    const folio = await createFolio({ parent: document.body, markdown: 'one' });
    caret(folio.view, 3);
    folio.insertMarkdown('**two**\n\n- three');
    expect(folio.markdown()).toBe('one**two**\n\n- three\n');
    folio.setReadOnly(true);
    folio.insertMarkdown('four');
    expect(folio.markdown()).toBe('one**two**\n\n- three\n');
    folio.setReadOnly(false);
    folio.run('undo');
    expect(folio.markdown()).toBe('one\n');
    expect(folio.view.state.doc.toString()).toBe('one');
    folio.destroy();
  });

  it('runs commands and toolbar buttons by name and answers false while read-only', async () => {
    const folio = await createFolio({ parent: document.body, markdown: 'one' });
    folio.view.dispatch({ selection: { anchor: 0, head: 3 } });
    expect(folio.run('strong')).toBe(true);
    expect(folio.run('heading_2')).toBe(true);
    expect(folio.markdown()).toBe('## **one**\n');
    expect(() => folio.run('nothing')).toThrow('no command nothing');
    folio.setReadOnly(true);
    for (const command of ['em', 'heading_1', 'undo', 'enter']) expect(folio.run(command)).toBe(false);
    expect(folio.markdown()).toBe('## **one**\n');
    folio.destroy();

    // `open_start` takes the caret from a title into the note.
    const note = await createFolio({ parent: document.body, markdown: '> [!note] Note\n> a' });
    expect(note.view.hasFocus).toBe(false);
    expect(note.run('open_start')).toBe(true);
    expect(note.view.hasFocus).toBe(true);
    expect(note.markdown()).toBe('<br>\n\n> [!note] Note\n> a\n');
    expect(note.view.state.selection.main.head).toBe(0);
    expect(note.run('open_start')).toBe(false);
    note.destroy();

    // `image` asks for a picture, only with `storeFile` and not while read-only.
    const picker = vi.spyOn(HTMLInputElement.prototype, 'click').mockImplementation(() => {});
    const plain = await createFolio({ parent: document.body, markdown: 'one' });
    expect(plain.run('image')).toBe(false);
    const keeper = await createFolio({ parent: document.body, markdown: 'one', host: { storeFile: async () => undefined } });
    expect(keeper.run('image')).toBe(true);
    expect(picker).toHaveBeenCalledTimes(1);
    keeper.setReadOnly(true);
    expect(keeper.run('image')).toBe(false);
    expect(picker).toHaveBeenCalledTimes(1);
    picker.mockRestore();
    plain.destroy();
    keeper.destroy();
  });

  it('leaves its keys to the host, and keeps them from the browser', async () => {
    const link = recorder<LinkState>();
    const find = recorder<FindState>();
    const plain = await createFolio({ parent: document.body, markdown: 'one\n\ntwo', surfaces: { find } });
    plain.view.dispatch({ selection: { anchor: 0, head: 3 } });
    pressMod(plain.view, 'b');
    pressMod(plain.view, 'ArrowDown');
    expect(plain.markdown()).toBe('two\n\n**one**\n');
    pressMod(plain.view, 'f');
    expect(find.state).not.toBeNull();
    plain.destroy();
    find.state = null;

    const host: string[] = [];
    const folio = await createFolio({
      parent: document.body,
      markdown: 'one\n\ntwo',
      hostKeys: true,
      surfaces: { link, find },
      extensions: keymap.of([{ key: 'Mod-i', run: () => host.push('em') > 0 }])
    });
    const two = folio.view.state.doc.toString().indexOf('two');
    folio.view.dispatch({ selection: { anchor: two, head: two + 3 } });
    for (const [key, shift] of leftToHost) {
      expect(pressMod(folio.view, key, shift).defaultPrevented, `Mod-${shift ? 'Shift-' : ''}${key}`).toBe(true);
    }
    await measured(folio.view);
    expect(folio.markdown()).toBe('one\n\ntwo\n');
    expect(folio.view.state.selection.main).toMatchObject({ anchor: two, head: two + 3 });
    expect(link.state).toBeNull();
    expect(find.state).toBeNull();
    expect(host).toEqual(['em']);
    folio.destroy();
  });

  it('opens the link popover and the find bar by name', async () => {
    const link = recorder<LinkState>();
    const find = recorder<FindState>();
    const folio = await createFolio({
      parent: document.body,
      markdown: 'one two',
      hostKeys: true,
      surfaces: { link, find }
    });
    folio.view.dispatch({ selection: { anchor: 4, head: 7 } });
    expect(folio.run('link')).toBe(true);
    await measured(folio.view);
    expect(link.state).toMatchObject({ href: '', existing: false });
    expect(folio.run('find')).toBe(true);
    expect(find.state).toMatchObject({ query: 'two' });
    expect(folio.markdown()).toBe('one two\n');
    folio.destroy();
  });

  it('focuses at the end, and puts the caret there on a click below the last block', async () => {
    const folio = await createFolio({ parent: document.body, markdown: 'one\n\ntwo' });
    caret(folio.view, 1);
    folio.focus('end');
    expect(folio.view.state.selection.main.head).toBe(7);
    expect(folio.view.hasFocus).toBe(true);
    folio.focus('start');
    expect(folio.view.state.selection.main.head).toBe(0);
    const below = new MouseEvent('mousedown', { button: 0, clientY: 10_000, bubbles: true, cancelable: true });
    folio.view.scrollDOM.dispatchEvent(below);
    expect(below.defaultPrevented).toBe(true);
    expect(folio.view.state.selection.main.head).toBe(7);
    type(folio.view, '!');
    expect(folio.markdown()).toBe('one\n\ntwo!\n');
    folio.destroy();
  });

  it('lists the headings as the note changes and reveals one', async () => {
    const folio = await createFolio({ parent: document.body, markdown: '# One\n\ntext\n\n## Two' });
    expect(folio.headings()).toEqual([
      { level: 1, text: 'One', from: 0 },
      { level: 2, text: 'Two', from: 11 }
    ]);
    caret(folio.view, 5);
    type(folio.view, '!');
    expect(folio.headings()).toEqual([
      { level: 1, text: 'One!', from: 0 },
      { level: 2, text: 'Two', from: 12 }
    ]);
    const scroll = vi.spyOn(EditorView, 'scrollIntoView');
    try {
      // The caret goes past the heading's marker, to its text.
      folio.reveal(12);
      expect(folio.view.state.selection.main.head).toBe(15);
      expect(folio.view.hasFocus).toBe(true);
      expect(scroll).toHaveBeenCalledWith(15, { y: 'start' });
    } finally {
      scroll.mockRestore();
    }
    folio.destroy();
  });

  it('shows the placeholder only while the note is empty', async () => {
    const shown = (folio: { view: EditorView }) => folio.view.contentDOM.querySelector('.cm-placeholder')?.textContent;
    const folio = await createFolio({ parent: document.body, markdown: '', placeholder: 'Write' });
    expect(shown(folio)).toBe('Write');
    expect(folio.view.contentDOM.getAttribute('aria-placeholder')).toBe('Write');
    type(folio.view, 'a');
    expect(shown(folio)).toBeUndefined();
    folio.run('undo');
    expect(shown(folio)).toBe('Write');
    // An empty list item has no text in the view either.
    folio.replaceMarkdown('- [ ] ');
    expect(folio.view.state.doc.toString()).toBe('');
    expect(shown(folio)).toBeUndefined();
    // An empty text is one empty paragraph, as when a note opens.
    folio.replaceMarkdown('');
    expect(folio.markdown()).toBe('<br>\n');
    expect(shown(folio)).toBe('Write');
    folio.destroy();
    const replica = await createFolio({ parent: document.body, placeholder: 'Write' });
    expect(shown(replica)).toBe('Write');
    replica.destroy();
  });

  it('tells the host about a change that leaves the text as it was', async () => {
    const changes: boolean[] = [];
    const folio = await createFolio({ parent: document.body, markdown: '- [ ] todo', onChange: (local) => changes.push(local) });
    (folio.view.contentDOM.querySelector('input.cm-folio-task') as HTMLInputElement).dispatchEvent(
      new MouseEvent('mousedown', { bubbles: true })
    );
    expect(folio.markdown()).toBe('- [x] todo\n');
    expect(changes).toEqual([true]);
    // Deleting text leaves the state vector as it was.
    caret(folio.view, 4);
    folio.view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true, cancelable: true }));
    expect(folio.markdown()).toBe('- [x] tod\n');
    expect(changes).toEqual([true, true]);
    folio.destroy();
  });

  it('keeps undo, redo and the selection across a detach and an attach', async () => {
    const folio = await createFolio({ parent: document.body, markdown: '' });
    expect([folio.canUndo(), folio.canRedo()]).toEqual([false, false]);
    type(folio.view, 'abc');
    folio.view.dispatch({ changes: { from: 1, to: 2 }, userEvent: 'delete.backward' });
    expect(folio.run('undo')).toBe(true);
    expect(folio.markdown()).toBe('abc\n');
    expect([folio.canUndo(), folio.canRedo()]).toEqual([true, true]);
    caret(folio.view, 2);
    const core = folio.detach()!;
    expect([core.canUndo(), core.canRedo()]).toEqual([true, true]);

    const again = attachFolio(core, { parent: document.body });
    expect(again.view.state.selection.main.head).toBe(2);
    // Undo goes on past the deletion it took back, to the typing.
    expect(again.run('undo')).toBe(true);
    expect(again.view.state.doc.toString()).toBe('');
    expect([again.canUndo(), again.canRedo()]).toEqual([false, true]);
    again.run('redo');
    expect(again.markdown()).toBe('abc\n');
    again.run('redo');
    expect(again.markdown()).toBe('ac\n');
    expect(again.canRedo()).toBe(false);
    again.destroy();
  });

  it('attaches to a core that took updates while detached, with its own options, and undo passes the updates by', async () => {
    const folio = await createFolio({ parent: document.body, markdown: 'one', math: false });
    const peer = await createFolio({ parent: document.body });
    peer.applyUpdate(folio.encodeUpdate());
    caret(folio.view, 3);
    type(folio.view, '!');
    const core = folio.detach()!;
    const offersMath = () => (core.tools() as Record<string, { enabled: boolean }>).math_block.enabled;
    expect(offersMath()).toBe(false);
    caret(peer.view, 0);
    type(peer.view, 'x');
    core.applyUpdate(peer.encodeUpdate(core.stateVector()));

    const again = attachFolio(core, { parent: document.body });
    expect(offersMath()).toBe(true);
    expect(again.view.state.doc.toString()).toBe('xone!');
    again.run('undo');
    expect(again.markdown()).toBe('xone\n');
    again.destroy();
    peer.destroy();
  });

  it('reports after an attach only what changed after it', async () => {
    const core = new FolioEditor('one');
    const peer = await createFolio({ parent: document.body });
    peer.applyUpdate(core.encodeUpdate(undefined));
    const folio = attachFolio(core, { parent: document.body });
    caret(peer.view, 0);
    type(peer.view, 'x');
    // A change the view never saw, such as one the host gave the core.
    core.applyUpdate(peer.encodeUpdate(core.stateVector()));
    folio.detach();
    expect(core.takeUpdates()).toEqual([]);
    type(peer.view, 'y');
    core.applyUpdate(peer.encodeUpdate(core.stateVector()));

    const again = attachFolio(core, { parent: document.body });
    const sent: unknown[] = [];
    again.on('update', (_, origin) => sent.push(origin));
    caret(again.view, 0);
    type(again.view, 'z');
    expect(sent).toEqual([null]);
    again.destroy();
    peer.destroy();
  });

  it.each(['destroy', 'detach'] as const)('does nothing on a second %s, refuses reads after it and drops what comes in late', async (close) => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const errors = vi.spyOn(console, 'error');
    try {
      const checker = fakeChecker();
      let picture: (url: string) => void = () => {};
      const imageUrl = () => new Promise<string>((resolve) => (picture = resolve));
      const [awareness, other] = [new Awareness(new Y.Doc()), new Awareness(new Y.Doc())];
      const folio = await createFolio({
        parent: document.body,
        markdown: 'a teh\n\n![cat](cat.png)',
        awareness,
        host: { check: checker.check, imageUrl }
      });
      const peer = await createFolio({ parent: document.body, markdown: 'other' });
      await vi.advanceTimersByTimeAsync(0);
      const [check] = checker.calls;
      const heard = vi.fn();
      folio.on('update', heard);
      // The next check waits on its timer.
      type(folio.view, 'x');
      heard.mockClear();

      const core = close === 'detach' ? folio.detach() : (folio.destroy(), undefined);
      expect(folio.detach()).toBeUndefined();
      folio.destroy();
      expect(folio.view.dom.isConnected).toBe(false);

      expect(check.signal.aborted).toBe(true);
      check.partial([checkFinding(check.segments[0], 'teh', 'spelling')]);
      check.done([]);
      picture('blob:cat');
      other.setLocalStateField('folio', { selection: 'AA==' });
      applyAwarenessUpdate(awareness, encodeAwarenessUpdate(other, [other.clientID]), 'wire');
      await vi.advanceTimersByTimeAsync(1000);
      expect(checker.calls).toHaveLength(1);

      const gone = 'this Folio is closed';
      expect(() => folio.markdown()).toThrow(gone);
      expect(() => folio.encodeUpdate()).toThrow(gone);
      expect(() => folio.stateVector()).toThrow(gone);
      expect(() => folio.headings()).toThrow(gone);
      expect(folio.run('strong')).toBe(false);
      folio.applyUpdate(peer.encodeUpdate());
      folio.replaceMarkdown('new');
      folio.insertMarkdown('more');
      folio.configure({ math: false, spellcheck: true });
      folio.setReadOnly(true);
      folio.setPeers([]);
      folio.recheck();
      folio.redraw();
      folio.focus('end');
      folio.reveal(0);
      folio.on('update', heard);
      folio.off('update', heard);
      expect(() => folio.canUndo()).toThrow(gone);
      expect(heard).not.toHaveBeenCalled();
      expect(errors).not.toHaveBeenCalled();
      // A detached core is the host's and still holds the note.
      expect(core?.markdown()).toBe(close === 'detach' ? 'xa teh\n\n![cat](cat.png)\n' : undefined);
      core?.free();
      peer.destroy();
      awareness.destroy();
      other.destroy();
    } finally {
      errors.mockRestore();
      vi.useRealTimers();
    }
  });
});

describe('checks', () => {
  afterEach(() => vi.useRealTimers());

  const underlined = (view: EditorView) =>
    Array.from(view.contentDOM.querySelectorAll('.cm-folio-diagnostic')).map(
      (element) => `${element.textContent} ${element.className.split(' ').at(-1)}`
    );

  it('checks the note on open, then what changed once typing stops', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const checker = fakeChecker();
    const { view } = open('a teh b\n\nc teh', { check: checker.check });
    await vi.advanceTimersByTimeAsync(0);
    const [first] = checker.calls;
    expect(first.segments).toEqual([
      { from: 0, to: 7, text: 'a teh b' },
      { from: 8, to: 13, text: 'c teh' }
    ]);
    // What the fast checkers found shows before the slow ones answer.
    first.partial([checkFinding(first.segments[0], 'teh', 'spelling')]);
    expect(underlined(view)).toEqual(['teh cm-folio-diagnostic-spelling']);
    first.done([checkFinding(first.segments[0], 'teh', 'spelling'), checkFinding(first.segments[1], 'teh', 'grammar')]);
    await vi.advanceTimersByTimeAsync(0);
    expect(underlined(view)).toEqual(['teh cm-folio-diagnostic-spelling', 'teh cm-folio-diagnostic-grammar']);

    caret(view, view.state.doc.length);
    type(view, 's');
    await vi.advanceTimersByTimeAsync(399);
    expect(checker.calls).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(checker.calls[1].segments.map((segment) => segment.text)).toEqual(['c tehs']);
    // Typing on aborts the check of the text that was, and its answer is
    // dropped.
    type(view, '!');
    await vi.advanceTimersByTimeAsync(400);
    expect(checker.calls[1].signal.aborted).toBe(true);
    expect(checker.calls[2].segments.map((segment) => segment.text)).toEqual(['c tehs!']);
    checker.calls[1].done([]);
    await vi.advanceTimersByTimeAsync(0);
    expect(underlined(view)).toHaveLength(2);

    recheck(view);
    await vi.advanceTimersByTimeAsync(0);
    expect(checker.calls[2].signal.aborted).toBe(true);
    expect(checker.calls[3].segments).toHaveLength(2);
    // Nothing found takes the underlines away.
    checker.calls[3].done([]);
    await vi.advanceTimersByTimeAsync(0);
    expect(underlined(view)).toEqual([]);
  });

  it('opens the host menu on a right click over a finding and applies a fix as one undo step', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const checker = fakeChecker();
    const menu = vi.fn();
    const { core, view } = open('a **teh** b', { check: checker.check, diagnosticMenu: menu });
    await vi.advanceTimersByTimeAsync(0);
    const [call] = checker.calls;
    call.done([checkFinding(call.segments[0], 'teh', 'spelling')]);
    await vi.advanceTimersByTimeAsync(0);
    expect(underlined(view)).toHaveLength(1);
    view.posAtCoords = () => 5;
    const click = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    const underline = view.contentDOM.querySelector('.cm-folio-diagnostic')!;
    expect(underline.getAttribute('data-diagnostic-kind')).toBe('spelling');
    underline.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    const [diagnostic, event, context] = menu.mock.calls[0];
    expect(event).toBe(click);
    expect(diagnostic).toMatchObject({ from: 4, to: 7, kind: 'spelling', word: 'teh', source: 'test' });
    expect(context.word).toBe('teh');
    setReadOnly(view, true);
    context.apply('the');
    expect(core.markdown()).toBe('a **teh** b\n');
    setReadOnly(view, false);
    context.apply('tea');
    expect(core.markdown()).toBe('a **tea** b\n');
    expect(view.state.doc.toString()).toBe(core.text());
    // Off a finding, the browser keeps its own menu.
    view.posAtCoords = () => 0;
    const plain = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    view.contentDOM.dispatchEvent(plain);
    expect(plain.defaultPrevented).toBe(false);
    applyAnswer(view, core.command('undo'));
    expect(core.markdown()).toBe('a **teh** b\n');
  });

  it('reports a fix from the host menu as one update', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const checker = fakeChecker();
    const menu = vi.fn();
    const folio = await createFolio({
      parent: document.body,
      markdown: 'a **teh** b',
      host: { check: checker.check, diagnosticMenu: menu }
    });
    const sent: Uint8Array[] = [];
    folio.on('update', (update) => sent.push(update));
    await vi.advanceTimersByTimeAsync(0);
    const [call] = checker.calls;
    call.done([checkFinding(call.segments[0], 'teh', 'spelling')]);
    await vi.advanceTimersByTimeAsync(0);
    folio.view.posAtCoords = () => 5;
    folio.view.contentDOM
      .querySelector('.cm-folio-diagnostic')!
      .dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    expect(sent).toEqual([]);
    menu.mock.calls[0][2].apply('the');
    expect(folio.markdown()).toBe('a **the** b\n');
    expect(sent).toHaveLength(1);
    folio.destroy();
  });

  it('leaves links to unchecked addresses out of what a note made in one call checks', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const checker = fakeChecker();
    const folio = await createFolio({
      parent: document.body,
      markdown: 'see [a note](app://note/1) and [the web](https://x.y)',
      uncheckedLinks: ['app://'],
      host: { check: checker.check }
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(checker.calls[0].segments[0].text).toBe('see \ufffc and the web');
    checker.calls[0].done([]);
    await vi.advanceTimersByTimeAsync(0);
    folio.recheck();
    await vi.advanceTimersByTimeAsync(0);
    expect(checker.calls).toHaveLength(2);
    folio.destroy();
  });

  it('lets the browser check prose but not code or markers', () => {
    const { view } = open('a `b` **c**', {}, { spellcheck: true });
    // Markers show around the caret.
    caret(view, view.state.doc.length - 2);
    const nonProse = () =>
      ['.cm-folio-mark-code', '.cm-folio-marker'].map((look) =>
        view.contentDOM.querySelector(look)?.getAttribute('spellcheck')
      );
    expect(view.contentDOM.getAttribute('spellcheck')).toBe('true');
    expect(nonProse()).toEqual(['false', 'false']);
    // It switches while the note is open.
    configure(view, { spellcheck: false });
    expect(view.contentDOM.getAttribute('spellcheck')).toBe('false');
    expect(nonProse()).toEqual(['false', 'false']);
    configure(view, { spellcheck: true });
    expect(view.contentDOM.getAttribute('spellcheck')).toBe('true');
    const { view: plain } = open('a');
    expect(plain.contentDOM.getAttribute('spellcheck')).toBe('false');
  });
});
