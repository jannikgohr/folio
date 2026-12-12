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
import { defaultSurfaces, surfaceTheme } from './defaults';
import { files } from './files';
import { handles } from './handles';
import { looks, theme } from './looks';
import { menus, menuTheme, passKey } from './menus';
import { presence } from './presence';
import { tableTheme } from './tables';
import { widgets } from './widgets';
import type { FolioSurfaces } from './surface';

export * from './core';
export { defaultSurfaces } from './defaults';
export { type CreateOptions, createFolio, type Folio, loadFolio } from './editor';
export type { FolioHost, HighlightSpan } from './host';
export { redraw } from './looks';
export { openFind, openLink } from './menus';
export { type Peer, setPeers } from './presence';
export type * from './surface';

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
      { key: 'Mod-e', run: run(core, 'code') },
      { key: 'Mod-Shift-x', run: run(core, 'strike') },
      { key: 'Mod-Enter', run: run(core, 'exit') },
      { key: 'Mod-Shift-Enter', run: run(core, 'open_above') },
      { key: 'Mod-ArrowUp', run: run(core, 'move_up') },
      { key: 'Mod-ArrowDown', run: run(core, 'move_down') },
      { key: 'ArrowDown', run: (view) => leave(core, view, true) },
      { key: 'ArrowUp', run: (view) => leave(core, view, false) }
    ])
  );
}

/** Blocks that Enter does not leave. */
const closed = new Set(['code_block', 'math', 'table_cell']);

/** Down on the last line of a document that ends in code, math or a
 *  table starts a paragraph behind it, and Up on the first line of one
 *  that starts with it a paragraph in front. */
function leave(core: FolioCore, view: EditorView, down: boolean) {
  const { empty, head } = view.state.selection.main;
  const line = view.state.doc.lineAt(head);
  if (!empty || line.number !== (down ? view.state.doc.lines : 1)) return false;
  const block = core.view(head, head).blocks.find((block) => block.from <= head && head <= block.to);
  if (!block || !closed.has(block.kind)) return false;
  applyAnswer(view, core.command(down ? 'exit' : 'open_above'));
  return true;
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
  /** Surfaces to draw menus, the toolbar, the link popover and the find
   *  bar with, in place of the plain ones. */
  surfaces?: Partial<FolioSurfaces>;
  /** After every change, check that the view holds the core's text. For
   *  development and tests: it reads the whole document. */
  check?: boolean;
}

/** The extensions that make a CodeMirror editor show and edit `core`. */
export function folio(core: FolioCore, options: FolioOptions = {}): Extension {
  const host = withDefaults(options.host ?? {});
  const surfaces = { ...defaultSurfaces(), ...options.surfaces };
  return [
    handOver(core),
    menus(core, host, surfaces),
    handles(core),
    presence(core, host),
    keys(core),
    files(core, host),
    clipboard(core),
    looks(core, host),
    widgets(core, host, { core, host, surfaces, passKey }),
    EditorView.lineWrapping,
    theme,
    surfaceTheme,
    menuTheme,
    tableTheme,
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
