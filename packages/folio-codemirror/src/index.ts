/**
 * Folio in CodeMirror 6.
 *
 * The core, compiled to Wasm as `folio-web`, owns the document and decides
 * every edit. CodeMirror shows the core's projection of the document as
 * text, takes input, moves the caret and applies what the core answers.
 * Nothing here changes the document on its own.
 */
import { Compartment, EditorSelection, EditorState, Facet, Prec, type Extension } from '@codemirror/state';
import { EditorView, keymap, ViewPlugin } from '@codemirror/view';
import { codeTheme, codeTools } from './code';
import { commands } from './commands';
import { applyAnswer, type FolioCore, type FolioFeatures, handOver, reconfigured, switched } from './core';
import { type FolioHost, withDefaults } from './host';
import { defaultSurfaces, surfaceTheme } from './defaults';
import { files } from './files';
import { handles } from './handles';
import { looks, redraw, theme } from './looks';
import { menus, menuTheme, passKey } from './menus';
import { presence } from './presence';
import { liftOpen, sizingTheme, tableSettings, type TableSizing, type TableWidth } from './sizing';
import { revealOpen, tableTheme } from './tables';
import { widgets } from './widgets';
import type { FolioSurfaces } from './surface';

export * from './core';
export { defaultSurfaces } from './defaults';
export { type CreateOptions, createFolio, type Folio, loadFolio } from './editor';
export { seedUpdate } from '../wasm/folio_web.js';
export type { FolioHost, HighlightSpan } from './host';
export { redraw } from './looks';
export { openFind, openLink } from './menus';
export { type Peer, setPeers } from './presence';
export type * from './surface';
export type { TableLayout, TableSizing, TableWidth } from './sizing';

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

/** A triple click selects whole lines. CodeMirror's own takes the line
 *  break too, which ends the selection in the next block and opens that
 *  one. */
function lineSelection() {
  return EditorView.mouseSelectionStyle.of((view, event) => {
    if (event.button !== 0 || event.detail !== 3 || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) {
      return null;
    }
    const at = (event: MouseEvent) => view.posAtCoords({ x: event.clientX, y: event.clientY }, false);
    let start = at(event);
    return {
      update(update) {
        if (update.docChanged) start = update.changes.mapPos(start);
      },
      get(event) {
        const doc = view.state.doc;
        const [first, last] = [doc.lineAt(start), doc.lineAt(at(event))];
        const range =
          first.from <= last.from
            ? EditorSelection.range(first.from, last.to)
            : EditorSelection.range(first.to, last.from);
        return EditorSelection.create([range]);
      }
    };
  });
}

const readOnlyMode = new Compartment();

/** Turn read-only on or off. The view keeps its caret and selection, so
 *  the user can still select, copy and find. The core refuses every local
 *  edit, and updates from other replicas still come in. */
export function setReadOnly(view: EditorView, on: boolean) {
  view.dispatch({ effects: readOnlyMode.reconfigure(EditorState.readOnly.of(on)) });
}

/** Hands the view's read-only mode to the core before the surfaces ask
 *  the core what they offer. */
function readOnlySync(core: FolioCore) {
  return ViewPlugin.define((view) => {
    core.setReadOnly(view.state.readOnly);
    return {
      update(update) {
        if (switched(update)) core.setReadOnly(update.state.readOnly);
      }
    };
  });
}

export interface FolioOptions extends FolioFeatures {
  /** Show the note without letting the user change it, as for a note in
   *  the trash or a view-only share. `setReadOnly` switches it later. */
  readOnly?: boolean;
  /** What the editor asks its host for. Without it the package's defaults
   *  draw math, diagrams and code. */
  host?: FolioHost;
  /** Surfaces to draw menus, the toolbar, the link popover and the find
   *  bar with, in place of the plain ones, and the host's own toolbars. */
  surfaces?: Partial<FolioSurfaces>;
  /** Show the toolbar over selected text. Turn it off on a phone, where
   *  the system shows its own menu to copy and paste there. */
  selectionToolbar?: boolean;
  /** After every change, check that the view holds the core's text. For
   *  development and tests: it reads the whole document. */
  check?: boolean;
  /** How tables size their columns: `content` unless set. See
   *  `sizing.ts`. */
  tableSizing?: TableSizing;
  /** Whether a table wider than the text column grows into the margins or
   *  fits the column, until the user switches it: `grow` unless set. */
  tableWidth?: TableWidth;
}

const coreOf = Facet.define<FolioCore, FolioCore | undefined>({ combine: (cores) => cores[0] });

/** Switch features of the editor in `view` and draw it again. What
 *  `features` leaves out stays as it is. */
export function configure(view: EditorView, features: FolioFeatures) {
  const { math, mermaid, autoPair, callouts } = features;
  view.state.facet(coreOf)?.configure({ math, mermaid, autoPair, callouts });
  view.dispatch({ effects: [redraw.of(null), reconfigured.of(null)] });
}

/** The extensions that make a CodeMirror editor show and edit `core`. */
export function folio(core: FolioCore, options: FolioOptions = {}): Extension {
  const { math, mermaid, autoPair, callouts } = options;
  core.configure({ math, mermaid, autoPair, callouts });
  const host = withDefaults(options.host ?? {});
  const surfaces = { ...defaultSurfaces(), ...options.surfaces };
  const code = codeTools(core, surfaces);
  return [
    readOnlyMode.of(EditorState.readOnly.of(options.readOnly ?? false)),
    readOnlySync(core),
    coreOf.of(core),
    handOver(core),
    menus(core, host, surfaces, options.selectionToolbar ?? true),
    commands(core, host, options.host?.storeFile !== undefined, surfaces.commands),
    handles(core),
    presence(core, host),
    keys(core),
    files(core, host),
    clipboard(core),
    lineSelection(),
    looks(core, host, undefined, code.tools),
    code.picker,
    widgets(core, host, {
      core,
      host,
      surfaces,
      passKey,
      sizing: options.tableSizing ?? 'content',
      width: options.tableWidth ?? 'grow'
    }),
    tableSettings,
    liftOpen,
    EditorView.lineWrapping,
    theme,
    surfaceTheme,
    menuTheme,
    tableTheme,
    revealOpen,
    sizingTheme,
    codeTheme,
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
    selection: core.selection(),
    extensions: [folio(core, options), extensions]
  });
}
