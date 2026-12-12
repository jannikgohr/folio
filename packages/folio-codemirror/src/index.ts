/**
 * Folio in CodeMirror 6.
 *
 * The core, compiled to Wasm as `folio-web`, owns the document and decides
 * every edit. CodeMirror shows the core's projection of the document as
 * text, takes input, moves the caret and applies what the core answers.
 * Nothing here changes the document on its own.
 */
import { EditorState, Prec, type Extension } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { applyAnswer, type FolioCore, handOver } from './core';
import { type FolioHost, withDefaults } from './host';
import { looks, theme, widgets } from './looks';

export * from './core';
export type { FolioHost, HighlightSpan } from './host';
export { redraw } from './looks';

function run(core: FolioCore, name: string) {
  return (view: EditorView) => {
    applyAnswer(view, core.command(name));
    return true;
  };
}

/** Keys with a meaning are core commands. Plain typing and caret movement
 *  stay with CodeMirror. */
function keys(core: FolioCore) {
  return Prec.high(
    keymap.of([
      { key: 'Enter', run: run(core, 'enter') },
      { key: 'Backspace', run: run(core, 'backspace') },
      { key: 'Delete', run: run(core, 'delete') },
      { key: 'Tab', run: run(core, 'indent') },
      { key: 'Shift-Tab', run: run(core, 'outdent') },
      { key: 'Mod-z', run: run(core, 'undo') },
      { key: 'Mod-y', run: run(core, 'redo') },
      { key: 'Mod-Shift-z', run: run(core, 'redo') },
      { key: 'Mod-b', run: run(core, 'strong') },
      { key: 'Mod-i', run: run(core, 'em') },
      { key: 'Mod-e', run: run(core, 'code') }
    ])
  );
}

/** The clipboard carries Markdown, read and written by the core. */
function clipboard(core: FolioCore) {
  return EditorView.domEventHandlers({
    copy(event) {
      event.clipboardData?.setData('text/plain', core.copy());
      event.preventDefault();
      return true;
    },
    cut(event, view) {
      event.clipboardData?.setData('text/plain', core.copy());
      event.preventDefault();
      applyAnswer(view, core.command('backspace'));
      return true;
    },
    paste(event, view) {
      const text = event.clipboardData?.getData('text/plain');
      if (!text) return false;
      event.preventDefault();
      applyAnswer(view, core.paste(text));
      return true;
    }
  });
}

export interface FolioOptions {
  /** What the editor asks its host for. Without it the package's defaults
   *  draw math, diagrams and code. */
  host?: FolioHost;
  /** After every change, check that the view holds the core's text. For
   *  development and tests: it reads the whole document. */
  check?: boolean;
}

/** The extensions that make a CodeMirror editor show and edit `core`. */
export function folio(core: FolioCore, options: FolioOptions = {}): Extension {
  const host = withDefaults(options.host ?? {});
  return [
    handOver(core),
    keys(core),
    clipboard(core),
    looks(core, host),
    widgets(core, host),
    EditorView.lineWrapping,
    theme,
    options.check
      ? EditorView.updateListener.of((update) => {
          if (update.docChanged && !core.holds(update.state.doc.toString())) {
            console.error('[folio] the view no longer holds the core text');
          }
        })
      : []
  ];
}

/** A CodeMirror state for `core`, with its text and these extensions. */
export function folioState(
  core: FolioCore,
  options: FolioOptions = {},
  extensions: Extension = []
): EditorState {
  return EditorState.create({
    doc: core.text(),
    extensions: [folio(core, options), extensions]
  });
}
