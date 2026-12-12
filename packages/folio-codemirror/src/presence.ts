/**
 * Remote cursors: the carets and selections of the other people in a
 * note. A selection travels as bytes that stick to the text, so it stays
 * on its words while anyone edits. How the bytes travel is the host's,
 * such as a y-protocols awareness state.
 */
import { type Range, StateEffect } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from '@codemirror/view';
import type { FolioCore } from './core';
import type { FolioHost } from './host';

export interface Peer {
  /** Tells peers apart, such as an awareness client id. */
  id: string | number;
  name: string;
  /** A CSS color for the caret and, lighter, the selection. */
  color: string;
  /** What the peer's editor gave as its presence. */
  selection?: Uint8Array;
}

const peersEffect = StateEffect.define<Peer[]>();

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

export function presence(core: FolioCore, host: Required<FolioHost>) {
  const peers = ViewPlugin.fromClass(
    class {
      peers: Peer[] = [];
      decorations: DecorationSet = Decoration.none;
      update(update: ViewUpdate) {
        let changed = update.docChanged;
        for (const tr of update.transactions) {
          for (const effect of tr.effects) {
            if (effect.is(peersEffect)) {
              this.peers = effect.value;
              changed = true;
            }
          }
        }
        if (changed) this.decorations = decorate(core, this.peers, update.state.doc.length);
      }
    },
    { decorations: (plugin) => plugin.decorations }
  );
  const send = EditorView.updateListener.of((update) => {
    if (update.selectionSet) host.presence(core.presence());
  });
  return [peers, send, presenceTheme];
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
