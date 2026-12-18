/**
 * One call that makes a Folio editor: it loads the core, opens a note and
 * puts a CodeMirror view on it. A host such as mindstream-notes needs no
 * more than this and its `FolioHost`.
 */
import type { Extension } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import init, { FolioEditor, seedUpdate } from '../wasm/folio_web.js';
import { runCore } from './commands';
import { applyAnswer, type CoreHeading, type FolioFeatures } from './core';
import { configure, type FolioOptions, focusAt, folioState, setReadOnly } from './index';
import { type Peer, setPeers } from './presence';
import { recheck } from './checks';
import { redrawView } from './pictures';

export interface CreateOptions extends FolioOptions {
  parent: HTMLElement;
  /** Whether `@name` is a mention: on unless set. It is fixed for the
   *  life of the core. Every reader and writer of the note has to agree
   *  on it, `seedUpdate` too: off, `@name` is text. */
  mentions?: boolean;
  /** Links whose address starts with one of these hold no prose for
   *  `host.check`, like links to notes or people. Fixed for the life of
   *  the core. */
  uncheckedLinks?: string[];
  /** The note's Yjs state, for a note that syncs. A state that nothing
   *  ever wrote to, such as an empty one, is seeded from `markdown` as
   *  `seedUpdate` does, so devices that seed the same note apart hold one
   *  copy once they merge. */
  state?: Uint8Array;
  /** The note as Markdown. Without `state` the editor opens it with
   *  random ids, for a note that does not sync, and without either it is
   *  an empty replica that gets its content through `applyUpdate`. */
  markdown?: string;
  /** More CodeMirror extensions, such as a theme. */
  extensions?: Extension;
  /** The document changed: `local` for a change made here, by the user
   *  or `replaceMarkdown`, not for one from `applyUpdate`. A host saves
   *  here. What others need comes from `on('update')`. */
  onChange?(local: boolean): void;
}

export type UpdateListener = (update: Uint8Array, origin: unknown) => void;

/** What `attachFolio` takes: what `createFolio` does, but what the core
 *  holds already. `mentions` and `uncheckedLinks` stay as the core was
 *  made with; the types leave them out and a value passed anyway does
 *  nothing. */
export type AttachOptions = Omit<CreateOptions, 'state' | 'markdown' | 'mentions' | 'uncheckedLinks'>;

export interface Folio {
  view: EditorView;
  /** The note as Markdown, as it would be saved. */
  markdown(): string;
  /** What a replica with `remoteState` lacks, or everything. These are
   *  Yjs updates. */
  encodeUpdate(remoteState?: Uint8Array): Uint8Array;
  stateVector(): Uint8Array;
  /** Take in an update from another replica. `update` listeners hear
   *  what it brought with `origin`, so a provider can pass over its own. */
  applyUpdate(update: Uint8Array, origin?: unknown): void;
  /** Hear every change as a Yjs update, as from a `Y.Doc`'s `update`
   *  event: one for each local change, with origin `null`, and one for
   *  what each `applyUpdate` brought, with its origin. */
  on(event: 'update', listener: UpdateListener): void;
  off(event: 'update', listener: UpdateListener): void;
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
   *  false while read-only. `open_start` focuses the editor too. */
  run(command: string): boolean;
  /** Check all of the note again with `host.check`, as when the
   *  languages or the dictionary changed. To turn checking off, have it
   *  answer nothing and call this. */
  recheck(): void;
  /** Ask the host again for what it draws: `imageUrl` for every picture,
   *  showing the old one until the new URL comes, and `linkLook`. */
  redraw(): void;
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
  /** Whether `run('undo')` or `run('redo')` has a group of local
   *  changes to take back, as the toolbar's buttons show it. */
  canUndo(): boolean;
  canRedo(): boolean;
  /** Close the editor and free the core. A second call does nothing.
   *  After it, the methods that answer from the note, such as `markdown`,
   *  throw, and the others do nothing: `run` answers false. */
  destroy(): void;
  /** Close the editor as `destroy` does, but keep the core, with the
   *  note, its undo history and its selection, and hand it to the host,
   *  which gives it to `attachFolio` later or frees it with `free()`.
   *  Updates the core held for listeners are dropped. Answers undefined
   *  once the `Folio` is closed. */
  detach(): FolioEditor | undefined;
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
  const { state, markdown } = options;
  if (state === undefined) {
    const core = markdown === undefined ? FolioEditor.replica(syntax) : new FolioEditor(markdown, syntax);
    return attachFolio(core, options);
  }
  const core = FolioEditor.replica(syntax);
  try {
    if (state.length > 0) core.applyUpdate(state);
    // A state vector of no clients: nothing ever wrote to the note. One
    // whose blocks were all deleted has a history and is not seeded.
    const unwritten = core.stateVector().every((byte) => byte === 0);
    if (unwritten) core.applyUpdate(seedUpdate(markdown ?? '', { mentions: options.mentions }));
  } catch (error) {
    core.free();
    throw error;
  }
  return attachFolio(core, options);
}

/** A `Folio` on a core that is open already, such as one `detach`
 *  handed over. The options apply as at `createFolio`: one left out takes
 *  its default, not what the last `Folio` on the core had. The view starts
 *  with the core's selection. Updates the core held from before are not
 *  reported. The `Folio` owns the core until `destroy` frees it or
 *  `detach` hands it back. */
export function attachFolio(core: FolioEditor, options: AttachOptions): Folio {
  let remote = false;
  let origin: unknown = null;
  const listeners = new Set<UpdateListener>();
  core.shareUpdates();
  core.takeUpdates();
  const report = () => {
    for (const shared of core.takeUpdates()) {
      for (const listener of [...listeners]) listener(shared.update, shared.remote ? origin : null);
    }
  };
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
        report();
        options.onChange?.(!remote);
      })
    ])
  });
  let closed = false;
  const close = () => {
    if (closed) return false;
    closed = true;
    listeners.clear();
    view.destroy();
    return true;
  };
  const reads =
    <A extends unknown[], R>(read: (...args: A) => R) =>
    (...args: A) => {
      if (closed) throw new Error('[folio] this Folio is closed');
      return read(...args);
    };
  const acts =
    <A extends unknown[]>(act: (...args: A) => unknown) =>
    (...args: A) => {
      if (!closed) act(...args);
    };
  return {
    view,
    markdown: reads(() => core.markdown()),
    encodeUpdate: reads((remoteState?: Uint8Array) => core.encodeUpdate(remoteState)),
    stateVector: reads(() => core.stateVector()),
    applyUpdate: acts((update: Uint8Array, from: unknown = null) => {
      remote = true;
      origin = from;
      try {
        applyAnswer(view, core.applyUpdate(update), false);
      } finally {
        report();
        remote = false;
        origin = null;
      }
    }),
    on: acts((_: 'update', listener: UpdateListener) => listeners.add(listener)),
    off: (_, listener) => void listeners.delete(listener),
    setPeers: acts((peers: Peer[]) => setPeers(view, peers)),
    readOnly: () => view.state.readOnly,
    setReadOnly: acts((on: boolean) => setReadOnly(view, on)),
    configure: acts((features: FolioFeatures) => configure(view, features)),
    replaceMarkdown: acts((markdown: string) => applyAnswer(view, core.replaceMarkdown(markdown), false)),
    insertMarkdown: acts((markdown: string) => applyAnswer(view, core.paste(markdown))),
    run: (command) => {
      if (closed) return false;
      const done = runCore(view, core, command);
      if (command === 'open_start') view.focus();
      return done;
    },
    recheck: acts(() => recheck(view)),
    redraw: acts(() => redrawView(view)),
    focus: acts((at?: 'start' | 'end') => {
      if (at === undefined) view.focus();
      else focusAt(view, core, at === 'start' ? 0 : view.state.doc.length);
    }),
    headings: reads(() => core.headings()),
    reveal: acts((pos: number) => {
      applyAnswer(view, core.select(pos, pos), false);
      view.dispatch({ effects: EditorView.scrollIntoView(view.state.selection.main.head, { y: 'start' }) });
      view.focus();
    }),
    canUndo: reads(() => core.canUndo()),
    canRedo: reads(() => core.canRedo()),
    destroy() {
      if (close()) core.free();
    },
    detach() {
      if (!close()) return undefined;
      core.takeUpdates();
      return core;
    }
  };
}
