/**
 * Folio in CodeMirror 6.
 *
 * The core, compiled to Wasm as `folio-web`, owns the document and decides
 * every edit. CodeMirror shows the core's projection of the document as
 * text, takes input, moves the caret and applies what the core answers.
 * Nothing here changes the document on its own.
 */
import {
  Compartment,
  EditorSelection,
  EditorState,
  Facet,
  Prec,
  type Extension,
  type StateEffect
} from '@codemirror/state';
import { Decoration, EditorView, keymap, ViewPlugin, WidgetType } from '@codemirror/view';
import { codeTheme, codeTools } from './code';
import { commands, editKeys, fixedKeys, runCore } from './commands';
import { applyAnswer, type FolioCore, type FolioFeatures, handOver, reconfigured, switched } from './core';
import { type FolioHost, withDefaults } from './host';
import { defaultSurfaces, surfaceTheme } from './defaults';
import { fileKeeper, files } from './files';
import { handles } from './handles';
import { linksOnClick } from './links';
import { diagramExternal, looks, redraw, spellcheck, spellchecked, theme } from './looks';
import { checks } from './checks';
import { menus, menuTheme, passKey } from './menus';
import { Pictures, pictures } from './pictures';
import { type FolioAwareness, presence } from './presence';
import { liftOpen, sizingTheme, tableSettings, type TableSizing, type TableWidth } from './sizing';
import { revealOpen, tableTheme } from './tables';
import { widgets } from './widgets';
import type { FolioSurfaces } from './surface';

export * from './core';
export { defaultSurfaces } from './defaults';
export { recheck } from './checks';
export {
  type AttachOptions,
  attachFolio,
  type CreateOptions,
  createFolio,
  type Folio,
  loadFolio,
  type UpdateListener
} from './editor';
export { type FolioEditor, seedUpdate } from '../wasm/folio_web.js';
export type {
  CheckFinding,
  CheckSegment,
  DiagnosticKind,
  DiagnosticMenuContext,
  FolioHost,
  FoundDiagnostic,
  HighlightSpan,
  ImageUrl,
  LinkKind,
  LinkLook,
  LookedLink
} from './host';
export { redraw } from './looks';
export { redrawView } from './pictures';
export { openFind, openLink } from './menus';
export { type AwarenessListener, type FolioAwareness, type Peer, setPeers } from './presence';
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
function keys(core: FolioCore, hostKeys: boolean) {
  return Prec.high(
    keymap.of([
      { key: 'Enter', run: run(core, 'enter') },
      { key: 'Shift-Enter', run: run(core, 'line_break') },
      { key: 'Backspace', run: run(core, 'backspace') },
      { key: 'Delete', run: run(core, 'delete') },
      { key: 'Tab', run: run(core, 'indent') },
      { key: 'Shift-Tab', run: run(core, 'outdent') },
      ...(hostKeys ? [] : editKeys.map(([key, name]) => ({ key, run: run(core, name) }))),
      ...(hostKeys ? [] : fixedKeys.map(([key, name]) => ({ key, run: runFixed(core, name) }))),
      { key: 'ArrowDown', run: (view) => leave(core, view, true) },
      { key: 'ArrowUp', run: (view) => leave(core, view, false) }
    ])
  );
}

function runFixed(core: FolioCore, name: string) {
  if (name === 'link' || name === 'find') return (view: EditorView) => runCore(view, core, name);
  return run(core, name);
}

/** With `hostKeys` the host binds Folio's keys. Folio still takes them
 *  below every other binding, as the browser's own act behind the core
 *  or outside the note: undo and bold change the DOM, Mod-Enter can insert
 *  a line break, Mod-ArrowUp moves the caret to the start on a Mac, Mod-F
 *  opens the page's find and Mod-K the address bar. */
const keptFromBrowser = Prec.lowest(
  keymap.of([...editKeys, ...fixedKeys].map(([key]) => ({ key, run: () => true })))
);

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

/** Put the caret at `at` and the focus in the editor. */
export function focusAt(view: EditorView, core: FolioCore, at: number) {
  applyAnswer(view, core.select(at, at));
  view.focus();
}

/** A click in the empty space below the last block puts the caret at the
 *  end of the note. CodeMirror leaves a click outside its content alone,
 *  and one in the content's padding goes to the nearest line. */
function clickBelow(core: FolioCore) {
  return ViewPlugin.define((view) => {
    const down = (event: MouseEvent) => {
      if (event.button !== 0 || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
      const end = view.state.doc.length;
      if (event.clientY <= view.documentTop + view.lineBlockAt(end).bottom) return;
      event.preventDefault();
      focusAt(view, core, end);
    };
    view.scrollDOM.addEventListener('mousedown', down, true);
    return { destroy: () => view.scrollDOM.removeEventListener('mousedown', down, true) };
  });
}

class PlaceholderWidget extends WidgetType {
  constructor(readonly text: string) {
    super();
  }

  eq(other: PlaceholderWidget) {
    return other.text === this.text;
  }

  toDOM() {
    const span = document.createElement('span');
    span.className = 'cm-placeholder';
    span.style.pointerEvents = 'none';
    span.setAttribute('aria-hidden', 'true');
    span.textContent = this.text;
    return span;
  }
}

/** The note is one empty paragraph, or has no block yet. An empty list
 *  item or quote has no text in the view either. */
function blank(core: FolioCore, length: number) {
  if (length > 0) return false;
  const { blocks } = core.view(0, 0);
  if (blocks.length === 0) return true;
  const [block] = blocks;
  return blocks.length === 1 && block.kind === 'paragraph' && block.depth === 0 && block.quotes === 0;
}

/** Text shown in an empty note. Like CodeMirror's `placeholder`, screen
 *  readers get it from `aria-placeholder`, not from the drawn text. */
function placeholder(core: FolioCore, text: string) {
  const shown = Decoration.set([Decoration.widget({ widget: new PlaceholderWidget(text), side: 1 }).range(0)]);
  const plugin = ViewPlugin.define(
    (view) => ({
      decorations: blank(core, view.state.doc.length) ? shown : Decoration.none,
      // A change of kind, such as to an empty list item, leaves the text.
      update(update) {
        this.decorations = blank(core, update.state.doc.length) ? shown : Decoration.none;
      }
    }),
    { decorations: (value) => value.decorations }
  );
  return [plugin, EditorView.contentAttributes.of({ 'aria-placeholder': text })];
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
  /** Show the add button next to the block handle, which puts a
   *  paragraph below the block and opens the slash menu there. */
  blockAdd?: boolean;
  /** After every change, check that the view holds the core's text. For
   *  development and tests: it reads the whole document. */
  check?: boolean;
  /** How tables size their columns: `content` unless set. See
   *  `sizing.ts`. */
  tableSizing?: TableSizing;
  /** Whether a table wider than the text column grows into the margins or
   *  fits the column, until the user switches it: `grow` unless set. */
  tableWidth?: TableWidth;
  /** Leave every key Folio binds outside a menu, other than Enter,
   *  Backspace, Delete, Tab, Shift-Tab and the arrows, to the host, which
   *  binds them to `Folio.run` or its own commands. See `editKeys` and
   *  `fixedKeys` in `commands.ts`. */
  hostKeys?: boolean;
  /** Text shown while the note is empty. */
  placeholder?: string;
  /** A y-protocols `Awareness` to share carets through. Folio keeps the
   *  user's selection in the `folio` field of the local state while the
   *  editor has the focus, and draws the other clients' with their
   *  `user.name` and `user.color`. */
  awareness?: FolioAwareness;
}

const coreOf = Facet.define<FolioCore, FolioCore | undefined>({ combine: (cores) => cores[0] });

/** Switch features of the editor in `view` and draw it again. What
 *  `features` leaves out stays as it is. */
export function configure(view: EditorView, features: FolioFeatures) {
  const { math, mermaid, autoPair, callouts, spellcheck, openLinksOnClick, diagramExternal: external } = features;
  view.state.facet(coreOf)?.configure({ math, mermaid, autoPair, callouts });
  const effects: StateEffect<unknown>[] = [redraw.of(null), reconfigured.of(null)];
  if (spellcheck !== undefined) effects.push(spellcheckMode.reconfigure(spellchecked.of(spellcheck)));
  if (openLinksOnClick !== undefined) effects.push(linksMode.reconfigure(linksOnClick.of(openLinksOnClick)));
  if (external !== undefined) effects.push(diagramMode.reconfigure(diagramExternal.of(external)));
  view.dispatch({ effects });
}

const spellcheckMode = new Compartment();
const linksMode = new Compartment();
const diagramMode = new Compartment();

/** The extensions that make a CodeMirror editor show and edit `core`. */
export function folio(core: FolioCore, options: FolioOptions = {}): Extension {
  const { math = true, mermaid = true, autoPair = true, callouts = true } = options;
  core.configure({ math, mermaid, autoPair, callouts });
  const host = withDefaults(options.host ?? {});
  const shown = new Pictures(host.imageUrl);
  host.imageUrl = (src) => shown.url(src);
  const plain = defaultSurfaces();
  const surfaces = { ...plain, ...options.surfaces };
  const code = codeTools(core, surfaces);
  const takesFiles = options.host?.storeFile !== undefined;
  return [
    readOnlyMode.of(EditorState.readOnly.of(options.readOnly ?? false)),
    readOnlySync(core),
    coreOf.of(core),
    pictures(shown),
    handOver(core),
    menus(core, host, surfaces, plain.completion, options.selectionToolbar ?? true, takesFiles),
    commands(core, takesFiles, surfaces.commands),
    takesFiles ? fileKeeper.of(host) : [],
    handles(core, { add: options.blockAdd ?? true }),
    presence(core, host, options.awareness),
    keys(core, options.hostKeys ?? false),
    options.hostKeys ? keptFromBrowser : [],
    files(core, host),
    clipboard(core),
    lineSelection(),
    clickBelow(core),
    options.placeholder ? placeholder(core, options.placeholder) : [],
    looks(core, host, undefined, code.tools),
    checks(core, options.host ?? {}),
    spellcheckMode.of(spellchecked.of(options.spellcheck ?? false)),
    spellcheck,
    linksMode.of(linksOnClick.of(options.openLinksOnClick ?? false)),
    diagramMode.of(diagramExternal.of(options.diagramExternal ?? false)),
    code.picker,
    widgets(core, host, {
      core,
      host,
      surfaces,
      passKey,
      hostKeys: options.hostKeys ?? false,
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
