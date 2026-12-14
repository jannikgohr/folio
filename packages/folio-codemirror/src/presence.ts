/**
 * Remote cursors: the carets and selections of the other people in a
 * note. A selection travels as bytes that stick to the text, so it stays
 * on its words while anyone edits. They travel in a y-protocols awareness
 * that the host gives, or however the host carries them.
 */
import { type Range, StateEffect } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from '@codemirror/view';
import type { FolioCore } from './core';
import type { FolioHost } from './host';
import { focused } from './surface';

export interface Peer {
  /** Tells peers apart, such as an awareness client id. */
  id: string | number;
  name: string;
  /** A CSS color for the caret and, lighter, the selection. */
  color: string;
  /** What the peer's editor gave as its presence. */
  selection?: Uint8Array;
}

/** The members of a y-protocols `Awareness` that Folio uses. */
export interface FolioAwareness {
  clientID: number;
  getLocalState(): Record<string, any> | null;
  setLocalStateField(field: string, value: unknown): void;
  getStates(): Map<number, Record<string, any>>;
  on(event: 'change', listener: AwarenessListener): void;
  off(event: 'change', listener: AwarenessListener): void;
}

export type AwarenessListener = (
  changes: { added: number[]; updated: number[]; removed: number[] },
  origin: unknown
) => void;

/** The field of the awareness state that holds the selection, as
 *  `{ selection }` with the presence bytes in base64, or `null`. */
const field = 'folio';

const peersEffect = StateEffect.define<Peer[]>();
const sharedEffect = StateEffect.define<Peer[]>();

/** Show these peers, in place of the ones shown before. */
export function setPeers(view: EditorView, peers: Peer[]) {
  view.dispatch({ effects: peersEffect.of(peers) });
}

class Caret extends WidgetType {
  constructor(readonly peer: Peer) {
    super();
  }
  eq(other: Caret) {
    return other.peer.id === this.peer.id && other.peer.name === this.peer.name && other.peer.color === this.peer.color;
  }
  toDOM() {
    const caret = document.createElement('span');
    caret.className = 'cm-folio-peer';
    caret.style.borderColor = this.peer.color;
    const name = document.createElement('span');
    name.className = 'cm-folio-peer-name';
    name.textContent = this.peer.name;
    name.style.background = this.peer.color;
    caret.appendChild(name);
    return caret;
  }
  ignoreEvent() {
    return true;
  }
}

function decorate(core: FolioCore, peers: Peer[], length: number): DecorationSet {
  const ranges: Range<Decoration>[] = [];
  for (const peer of peers) {
    if (!peer.selection) continue;
    const selection = core.remoteSelection(peer.selection);
    if (!selection || selection.head > length || selection.anchor > length) continue;
    const from = Math.min(selection.anchor, selection.head);
    const to = Math.max(selection.anchor, selection.head);
    if (to > from) {
      const style = `background-color: color-mix(in srgb, ${peer.color} 25%, transparent)`;
      ranges.push(Decoration.mark({ attributes: { style }, class: 'cm-folio-peer-selection' }).range(from, to));
    }
    ranges.push(Decoration.widget({ widget: new Caret(peer), side: selection.head < selection.anchor ? -1 : 1 }).range(selection.head));
  }
  return Decoration.set(ranges, true);
}

function toBase64(bytes: Uint8Array) {
  return btoa(String.fromCharCode(...bytes));
}

function fromBase64(text: unknown) {
  if (typeof text !== 'string') return undefined;
  try {
    return Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
  } catch {
    return undefined;
  }
}

/** The other clients with a selection, named and colored as y-prosemirror
 *  does. */
function peersOf(awareness: FolioAwareness): Peer[] {
  const peers: Peer[] = [];
  for (const [id, state] of awareness.getStates()) {
    const selection = id === awareness.clientID ? undefined : fromBase64(state[field]?.selection);
    if (!selection) continue;
    const user = state.user ?? {};
    peers.push({ id, name: user.name ?? `User: ${id}`, color: user.color ?? '#ffa500', selection });
  }
  return peers;
}

/** Keep the user's selection in `awareness` while the editor has the
 *  focus, and draw the selections of the other clients. */
function share(core: FolioCore, awareness: FolioAwareness) {
  const write = (view: EditorView, active = focused(view)) => {
    const bytes = active ? core.presence() : undefined;
    const value = bytes ? { selection: toBase64(bytes) } : null;
    const state = awareness.getLocalState();
    if (state && state[field]?.selection !== value?.selection) awareness.setLocalStateField(field, value);
  };
  const plugin = ViewPlugin.define((view) => {
    const changed: AwarenessListener = ({ added, updated, removed }) => {
      // What `write` sets draws nothing here.
      if ([...added, ...updated, ...removed].every((id) => id === awareness.clientID)) return;
      view.dispatch({ effects: sharedEffect.of(peersOf(awareness)) });
    };
    // Into a table cell is no blur: the cell's editor is inside.
    const left = (event: FocusEvent) => {
      if (!(event.relatedTarget instanceof Node && view.dom.contains(event.relatedTarget))) write(view, false);
    };
    awareness.on('change', changed);
    view.dom.addEventListener('focusout', left);
    return {
      destroy() {
        awareness.off('change', changed);
        view.dom.removeEventListener('focusout', left);
        if (awareness.getLocalState()?.[field]) awareness.setLocalStateField(field, null);
      }
    };
  });
  const send = EditorView.updateListener.of((update) => {
    if (update.selectionSet || update.focusChanged) write(update.view);
  });
  return [plugin, send];
}

export function presence(core: FolioCore, host: Required<FolioHost>, awareness?: FolioAwareness) {
  const peers = ViewPlugin.fromClass(
    class {
      peers: Peer[] = [];
      shared: Peer[] = awareness ? peersOf(awareness) : [];
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = decorate(core, this.shared, view.state.doc.length);
      }
      update(update: ViewUpdate) {
        let changed = update.docChanged;
        for (const tr of update.transactions) {
          for (const effect of tr.effects) {
            if (effect.is(peersEffect)) this.peers = effect.value;
            else if (effect.is(sharedEffect)) this.shared = effect.value;
            else continue;
            changed = true;
          }
        }
        if (changed) this.decorations = decorate(core, [...this.peers, ...this.shared], update.state.doc.length);
      }
    },
    { decorations: (plugin) => plugin.decorations }
  );
  const send = EditorView.updateListener.of((update) => {
    if (update.selectionSet) host.presence(core.presence());
  });
  return [peers, send, awareness ? share(core, awareness) : [], presenceTheme];
}

const presenceTheme = EditorView.baseTheme({
  '.cm-folio-peer': {
    position: 'relative',
    borderLeft: '2px solid',
    marginLeft: '-1px',
    marginRight: '-1px',
    pointerEvents: 'none'
  },
  '.cm-folio-peer-name': {
    position: 'absolute',
    bottom: '100%',
    left: '-2px',
    fontSize: '10px',
    lineHeight: '1.3',
    padding: '0 3px',
    borderRadius: '3px 3px 3px 0',
    color: '#fff',
    whiteSpace: 'nowrap',
    fontStyle: 'normal',
    fontWeight: '500',
    userSelect: 'none'
  }
});
