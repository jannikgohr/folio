/**
 * One call that makes a Folio editor: it loads the core, opens a note and
 * puts a CodeMirror view on it. A host such as mindstream-notes needs no
 * more than this and its `FolioHost`.
 */
import type { Extension } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import init, { FolioEditor } from '../wasm/folio_web.js';
import { runCore } from './commands';
import { applyAnswer, type CoreHeading, type FolioFeatures } from './core';
import { configure, type FolioOptions, focusAt, folioState, setReadOnly } from './index';
import { type Peer, setPeers } from './presence';
import { recheck } from './checks';

export interface CreateOptions extends FolioOptions {
  parent: HTMLElement;
  /** Whether `@name` is a mention: on unless set. It is fixed for the
   *  life of the editor. Every reader and writer of the note has to agree
   *  on it, `seedUpdate` too: off, `@name` is text. */
  mentions?: boolean;
  /** Links whose address starts with one of these hold no prose for
   *  `host.check`, like links to notes or people. Fixed for the life of
   *  the editor. */
  uncheckedLinks?: string[];
  /** The note as Markdown. Leave it out for a replica that gets its
   *  content from another one through `applyUpdate`. */
  markdown?: string;
  /** More CodeMirror extensions, such as a theme. */
  extensions?: Extension;
  /** The document changed: `local` for a change made here, by the user
   *  or `replaceMarkdown`, not for one from `applyUpdate`. A host saves
   *  here and sends updates to others. */
  onChange?(local: boolean): void;
}

export interface Folio {
  view: EditorView;
  /** The note as Markdown, as it would be saved. */
  markdown(): string;
  /** What a replica with `remoteState` lacks, or everything. These are
   *  Yjs updates. */
  encodeUpdate(remoteState?: Uint8Array): Uint8Array;
  stateVector(): Uint8Array;
  /** Take in an update from another replica. */
  applyUpdate(update: Uint8Array): void;
  setPeers(peers: Peer[]): void;
  /** Whether the user can change the note. Updates from other replicas
   *  come in either way. */
  readOnly(): boolean;
  setReadOnly(on: boolean): void;
  /** Switch features while the note is open. */
  configure(features: FolioFeatures): void;
  /** Make the note hold `markdown` by the smallest change, so what a peer
   *  edits in a block that stays survives. Undo passes it by, and it
   *  works while read-only, like `applyUpdate`. */
  replaceMarkdown(markdown: string): void;
  /** Insert at the caret, as a paste does, in one undo step. Nothing
   *  while read-only. */
  insertMarkdown(markdown: string): void;
  /** Run a command or a toolbar button by its name, such as `undo` or
   *  `strong`. Answers whether the note or the selection changed, so
   *  false while read-only. */
  run(command: string): boolean;
  /** Check all of the note again with `host.check`, as when the
   *  languages or the dictionary changed. To turn checking off, have it
   *  answer nothing and call this. */
  recheck(): void;
  /** Focus the editor, with the caret where it was or at the start or
   *  end of the note. */
  focus(at?: 'start' | 'end'): void;
  /** The headings of the note in order, also those in quotes, callouts
   *  and list items. Read them again on `onChange`. */
  headings(): CoreHeading[];
  /** Scroll `pos`, such as a heading's `from`, to the top of the view,
   *  put the caret there and focus the editor. The core puts the caret
   *  where it may stand: behind a heading's `#` marker. */
  reveal(pos: number): void;
  destroy(): void;
}

let loading: Promise<unknown> | undefined;

/** Load the core. `createFolio` does this. A host calls it to load early,
 *  or with the URL of the Wasm file when its bundler does not find it. */
export function loadFolio(wasm?: string | URL): Promise<unknown> {
  loading ??= init(wasm === undefined ? undefined : { module_or_path: wasm });
  return loading;
}

export async function createFolio(options: CreateOptions): Promise<Folio> {
  await loadFolio();
  const syntax = { mentions: options.mentions, uncheckedLinks: options.uncheckedLinks };
  const core =
    options.markdown === undefined ? FolioEditor.replica(syntax) : new FolioEditor(options.markdown, syntax);
  let remote = false;
  // Some changes leave the view's text as it was, such as ticking a task,
  // so a change is when the document's version moves.
  let version = core.version();
  const view = new EditorView({
    parent: options.parent,
    state: folioState(core, options, [
      options.extensions ?? [],
      EditorView.updateListener.of(() => {
        const now = core.version();
        if (now === version) return;
        version = now;
        options.onChange?.(!remote);
      })
    ])
  });
  return {
    view,
    markdown: () => core.markdown(),
    encodeUpdate: (remoteState) => core.encodeUpdate(remoteState),
    stateVector: () => core.stateVector(),
    applyUpdate(update) {
      remote = true;
      try {
        applyAnswer(view, core.applyUpdate(update), false);
      } finally {
        remote = false;
      }
    },
    setPeers: (peers) => setPeers(view, peers),
    readOnly: () => view.state.readOnly,
    setReadOnly: (on) => setReadOnly(view, on),
    configure: (features) => configure(view, features),
    replaceMarkdown: (markdown) => applyAnswer(view, core.replaceMarkdown(markdown), false),
    insertMarkdown: (markdown) => applyAnswer(view, core.paste(markdown)),
    run: (command) => runCore(view, core, command),
    recheck: () => recheck(view),
    focus(at) {
      if (at === undefined) view.focus();
      else focusAt(view, core, at === 'start' ? 0 : view.state.doc.length);
    },
    headings: () => core.headings(),
    reveal(pos) {
      applyAnswer(view, core.select(pos, pos), false);
      view.dispatch({ effects: EditorView.scrollIntoView(view.state.selection.main.head, { y: 'start' }) });
      view.focus();
    },
    destroy() {
      view.destroy();
      core.free();
    }
  };
}
