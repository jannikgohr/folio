import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { StateEffect } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { FolioEditor, initSync } from '../wasm/folio_web.js';
import {
  applyAnswer,
  type CommandsActions,
  type CommandsState,
  type CompletionActions,
  type CompletionState,
  type FindActions,
  type FindState,
  type FolioHost,
  type FolioOptions,
  folioState,
  type LanguageActions,
  type LanguageState,
  type LinkActions,
  type LinkState,
  openFind,
  openLink,
  type Surface,
  type ToolbarActions,
  type ToolbarState
} from './index';

initSync({ module: readFileSync(resolve(__dirname, '../wasm/folio_web_bg.wasm')) });

const views: EditorView[] = [];
afterEach(() => views.splice(0).forEach((view) => view.destroy()));

/** A surface that keeps what it was last shown and lets a test wait for
 *  the next time it is shown. */
class Recorder<State, Actions> implements Surface<State, Actions> {
  state: State | null = null;
  actions!: Actions;
  waiting: { test: (state: State) => boolean; resolve: (state: State) => void }[] = [];
  update(state: State | null, actions: Actions) {
    this.state = state;
    this.actions = actions;
    if (!state) return;
    this.waiting = this.waiting.filter(({ test, resolve }) => !(test(state) && (resolve(state), true)));
  }
  /** The next state that is shown. */
  shown(test: (state: State) => boolean = () => true): Promise<State> {
    return new Promise((resolve) => this.waiting.push({ test, resolve }));
  }
}

function open(markdown: string, host: FolioHost = {}, options: FolioOptions = {}) {
  const surfaces = {
    completion: new Recorder<CompletionState, CompletionActions>(),
    toolbar: new Recorder<ToolbarState, ToolbarActions>(),
    link: new Recorder<LinkState, LinkActions>(),
    find: new Recorder<FindState, FindActions>(),
    language: new Recorder<LanguageState, LanguageActions>(),
    commands: new Recorder<CommandsState, CommandsActions>()
  };
  const core = new FolioEditor(markdown);
  const view = new EditorView({
    state: folioState(core, { check: true, host, surfaces, ...options }),
    parent: document.body
  });
  views.push(view);
  // happy-dom reports selection changes of a focused editor in the middle
  // of an update, which CodeMirror refuses, so the focus is only pretended.
  Object.defineProperty(view, 'hasFocus', { get: () => true });
  // The next update would report the pretended focus as one that came.
  view.dispatch({});
  return { core, view, surfaces };
}

function type(view: EditorView, text: string) {
  const { from, to } = view.state.selection.main;
  view.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length }, userEvent: 'input.type' });
}

function key(view: EditorView, name: string) {
  view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true }));
}

describe('menus', () => {
  it('offer the slash commands and run the picked one', async () => {
    const { core, view, surfaces } = open('a');
    view.dispatch({ selection: { anchor: 1 } });
    applyAnswer(view, core.command('enter'));
    const shown = surfaces.completion.shown();
    type(view, '/h');
    const state = await shown;
    expect(state.kind).toBe('slash');
    expect(state.items.map((item) => item.label)).toContain('Heading 2');
    expect(state.items.find((item) => item.label === 'Heading 2')?.icon).toBe('heading-2');
    const next = surfaces.completion.shown();
    key(view, 'ArrowDown');
    expect((await next).highlight).toBe(1);
    key(view, 'Enter');
    expect(core.markdown()).toBe('a\n\n##\n');
    expect(surfaces.completion.state).toBeNull();
  });

  it('put a paragraph below a block from the add button of its handle and open the slash menu there', async () => {
    const { core, view, surfaces } = open('a\n\nb');
    view.dom.dispatchEvent(new MouseEvent('mousemove', { clientX: 0, clientY: 0, bubbles: true }));
    const shown = surfaces.completion.shown();
    view.dom.querySelector('.cm-folio-handle-add')!.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect((await shown).kind).toBe('slash');
    expect(core.markdown()).toBe('a\n\n/\n\nb\n');
    const off = open('a', {}, { blockAdd: false });
    expect(off.view.dom.querySelector('.cm-folio-handle-add')).toBeNull();
    expect(off.view.dom.querySelector('.cm-folio-handle-grip')).not.toBeNull();
  });

  it('offer an image in the slash menu only to a host that keeps files, and ask for a picture', async () => {
    const slash = async (host: FolioHost) => {
      const opened = open('a', host);
      opened.view.dispatch({ selection: { anchor: 1 } });
      applyAnswer(opened.view, opened.core.command('enter'));
      const shown = opened.surfaces.completion.shown();
      type(opened.view, '/ima');
      return { ...opened, state: await shown };
    };
    expect((await slash({})).state.items).toEqual([]);
    let kept: (src: string) => void = () => {};
    const storeFile = vi.fn(() => new Promise<string>((resolve) => (kept = resolve)));
    const { core, view, surfaces, state } = await slash({ storeFile });
    expect(state.items).toEqual([{ label: 'Image', icon: 'image' }]);
    let input: HTMLInputElement | undefined;
    const click = vi.spyOn(HTMLInputElement.prototype, 'click').mockImplementation(function (this: HTMLInputElement) {
      input = this;
    });
    surfaces.completion.actions.pick(0);
    click.mockRestore();
    expect(core.markdown()).toBe('a\n\n<br>\n');
    expect([input?.type, input?.accept]).toEqual(['file', 'image/*']);
    const file = new File(['x'], 'p.png', { type: 'image/png' });
    Object.defineProperty(input, 'files', { value: [file] });
    input!.dispatchEvent(new Event('change'));
    expect(storeFile).toHaveBeenCalledWith(file);
    const changed = new Promise<void>((resolve) => {
      const listener = EditorView.updateListener.of((update) => update.docChanged && resolve());
      view.dispatch({ effects: StateEffect.appendConfig.of(listener) });
    });
    kept('p.png');
    await changed;
    expect(core.markdown()).toBe('a\n\n![](p.png)\n');
  });

  it('ask the host for notes and put the picked one in', async () => {
    const host: FolioHost = {
      complete: async (kind, query) => (kind === 'wikilink' ? [{ label: `${query}ote`, markdown: `[[${query}ote]]` }] : [])
    };
    const { core, view, surfaces } = open('see', host);
    // The host draws wikilinks, and Folio's own menu the rest.
    Object.assign(surfaces.completion, { kinds: ['wikilink'] });
    const drawn = () => new Promise<void>((resolve) => view.requestMeasure({ read: () => {}, write: resolve }));
    const menu = () => view.dom.querySelector('.cm-folio-menu');
    view.dispatch({ selection: { anchor: 3 } });
    type(view, ' ');
    const shown = surfaces.completion.shown((state) => state.items.length > 0);
    type(view, '[[N');
    const state = await shown;
    expect(state.items[0].label).toBe('Note');
    expect(menu()).toBeNull();
    surfaces.completion.actions.pick(0);
    expect(core.markdown()).toBe('see [[Note]]\n');
    applyAnswer(view, core.command('enter'));
    type(view, '/h');
    await drawn();
    expect(surfaces.completion.state).toBeNull();
    expect(menu()?.textContent).toContain('Heading 2');
    key(view, 'Escape');
    expect(menu()).toBeNull();
  });

  it('show the toolbar for a selection and toggle a mark', async () => {
    const { core, view, surfaces } = open('a word here');
    const shown = surfaces.toolbar.shown();
    view.dispatch({ selection: { anchor: 2, head: 6 } });
    const state = await shown;
    expect(state.buttons.map((button) => button.mark)).toEqual(['strong', 'em', 'strike', 'code', 'link']);
    surfaces.toolbar.actions.press('strong');
    expect(core.markdown()).toBe('a **word** here\n');
  });

  it('measure the toolbar on the text the note has when the layout is read', async () => {
    const shrinks = [
      (core: FolioEditor, view: EditorView) => applyAnswer(view, core.paste('short')),
      (core: FolioEditor, view: EditorView) => applyAnswer(view, core.replaceMarkdown('short'), false)
    ];
    for (const shrink of shrinks) {
      const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
      const { core, view, surfaces } = open('a longer note\n\nwith two paragraphs');
      applyAnswer(view, core.select(0, view.state.doc.length));
      shrink(core, view);
      await new Promise<void>((resolve) => view.requestMeasure({ read: () => {}, write: resolve }));
      // CodeMirror logs an error thrown while it measures.
      expect(errors).not.toHaveBeenCalled();
      errors.mockRestore();
      const { from, to } = view.state.selection.main;
      expect(surfaces.toolbar.state === null).toBe(from === to);
    }
  });

  it('leave a selection to the system when the toolbar is off', async () => {
    const { view, surfaces } = open('a word here', {}, { selectionToolbar: false });
    view.dispatch({ selection: { anchor: 2, head: 6 } });
    // The toolbar would be shown in this measure or an earlier one.
    await new Promise<void>((resolve) => view.requestMeasure({ read: () => {}, write: resolve }));
    expect(surfaces.toolbar.state).toBeNull();
  });

  it("tell the host's toolbar what applies and run its buttons", () => {
    const { core, view, surfaces } = open('a word\n\n```\ncode\n```');
    view.dispatch({ selection: { anchor: 2 } });
    expect(surfaces.commands.state).toMatchObject({
      paragraph: { enabled: true, active: true },
      heading_2: { enabled: true, active: false },
      undo: { enabled: false },
      // The host keeps no files.
      image: { enabled: false }
    });
    surfaces.commands.actions.run('heading_2');
    expect(core.markdown()).toMatch(/^## a word\n/);
    expect(surfaces.commands.state).toMatchObject({ heading_2: { active: true }, undo: { enabled: true } });
    surfaces.commands.actions.run('heading_2');
    expect(core.markdown()).toMatch(/^a word\n/);
    // Code takes no marks and does not turn into a heading.
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    expect(surfaces.commands.state).toMatchObject({
      strong: { enabled: false },
      heading_1: { enabled: false },
      code_block: { enabled: true, active: true }
    });
  });

  it('make the selection a link through the popover', async () => {
    const { core, view, surfaces } = open('a word here');
    applyAnswer(view, core.select(2, 6));
    const shown = surfaces.link.shown();
    expect(openLink(view)).toBe(true);
    expect((await shown).existing).toBe(false);
    surfaces.link.actions.apply('https://example.com');
    expect(core.markdown()).toBe('a [word](https://example.com) here\n');
  });

  it('find, step through and replace matches', () => {
    const { core, view, surfaces } = open('a cat\n\nanother cat and a cat');
    openFind(view);
    surfaces.find.actions.search('cat');
    expect(surfaces.find.state).toMatchObject({ matches: 3, current: 0 });
    expect(view.contentDOM.querySelectorAll('.cm-folio-match').length).toBe(3);
    surfaces.find.actions.step(true);
    expect(view.state.sliceDoc(view.state.selection.main.from, view.state.selection.main.to)).toBe('cat');
    surfaces.find.actions.setReplacement('dog');
    surfaces.find.actions.replace();
    expect(core.markdown()).toBe('a dog\n\nanother cat and a cat\n');
    surfaces.find.actions.replaceAll();
    expect(core.markdown()).toBe('a dog\n\nanother dog and a dog\n');
    surfaces.find.actions.close();
    expect(surfaces.find.state).toBeNull();
  });

  it('follow the current match as the find bar steps', () => {
    const { view, surfaces } = open('cat cat cat');
    openFind(view);
    surfaces.find.actions.search('cat');
    surfaces.find.actions.step(true);
    surfaces.find.actions.step(true);
    expect(view.state.selection.main.from).toBe(4);
    expect(surfaces.find.state?.current).toBe(1);
    expect(view.contentDOM.querySelector('.cm-folio-match-current')?.textContent).toBe('cat');
  });

  it('give a code block the language picked for it', async () => {
    const { core, view, surfaces } = open('```rust title\nfn a() {}\n```');
    const button = () => view.dom.querySelector<HTMLElement>('.cm-folio-code-language')!;
    expect(button().textContent).toBe('rust');
    const shown = surfaces.language.shown();
    button().click();
    const state = await shown;
    expect(state.language).toBe('rust');
    expect(state.languages).toContainEqual({ label: 'Python', language: 'python' });
    surfaces.language.actions.apply('python');
    expect(core.markdown()).toBe('```python title\nfn a() {}\n```\n');
    expect(surfaces.language.state).toBeNull();
    expect(button().textContent).toBe('python');
    // Plain text takes the words behind the language along.
    const again = surfaces.language.shown();
    button().click();
    await again;
    surfaces.language.actions.apply('');
    expect(core.markdown()).toBe('```\nfn a() {}\n```\n');
  });

  it('copy the code of a code block', () => {
    const { view } = open('a\n\n```\nfn a() {}\nfn b() {}\n```');
    const written: string[] = [];
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: async (text: string) => void written.push(text) },
      configurable: true
    });
    view.dom.querySelector<HTMLElement>('.cm-folio-code-copy')!.click();
    expect(written).toEqual(['fn a() {}\nfn b() {}']);
  });
});
