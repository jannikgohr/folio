/**
 * One call that makes a Folio editor: it loads the core, opens a note and
 * puts a CodeMirror view on it. A host such as mindstream-notes needs no
 * more than this and its `FolioHost`.
 */
import type { Extension } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import init, { FolioEditor } from '../wasm/folio_web.js';
import { applyAnswer, type FolioFeatures } from './core';
import { configure, type FolioOptions, folioState, setReadOnly } from './index';
import { type Peer, setPeers } from './presence';

export interface CreateOptions extends FolioOptions {
  parent: HTMLElement;
  /** Whether `@name` is a mention: on unless set. It is fixed for the
   *  life of the editor. Every reader and writer of the note has to agree
   *  on it, `seedUpdate` too: off, `@name` is text. */
  mentions?: boolean;
  /** The note as Markdown. Leave it out for a replica that gets its
   *  content from another one through `applyUpdate`. */
  markdown?: string;
  /** More CodeMirror extensions, such as a theme. */
  extensions?: Extension;
  /** The document changed: `local` for the user's own change, not for one
   *  from `applyUpdate`. A host saves here and sends updates to others. */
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
  focus(): void;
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
  const syntax = { mentions: options.mentions };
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
    focus: () => view.focus(),
    destroy() {
      view.destroy();
      core.free();
    }
  };
}
