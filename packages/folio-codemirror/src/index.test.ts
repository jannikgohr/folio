import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { EditorView } from '@codemirror/view';
import { afterEach, describe, expect, it } from 'vitest';
import { FolioEditor, initSync } from '../wasm/folio_web.js';
import { applyAnswer, folioState } from './index';

initSync({ module: readFileSync(resolve(__dirname, '../wasm/folio_web_bg.wasm')) });

const views: EditorView[] = [];
afterEach(() => views.splice(0).forEach((view) => view.destroy()));

function open(markdown: string) {
  const core = new FolioEditor(markdown);
  const view = new EditorView({ state: folioState(core, { check: true }), parent: document.body });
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

function caret(view: EditorView, at: number) {
  view.dispatch({ selection: { anchor: at } });
}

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

  it('hides markers away from the caret and shows them at it', () => {
    const { view } = open('a **b** c\n\nnext');
    caret(view, view.state.doc.length);
    expect(view.contentDOM.textContent).toContain('a b c');
    caret(view, 4);
    expect(view.contentDOM.textContent).toContain('a **b** c');
  });

  it('ticks a task through its box', () => {
    const { core, view } = open('- [ ] todo');
    const box = view.contentDOM.querySelector('input.cm-folio-task') as HTMLInputElement;
    box.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    expect(core.markdown()).toBe('- [x] todo\n');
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
});
