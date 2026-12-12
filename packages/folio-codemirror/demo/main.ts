// Two replicas of one note, side by side. Every change on one side goes to
// the other as a Yjs update.
import { EditorView } from '@codemirror/view';
import init, { FolioEditor } from '../wasm/folio_web.js';
import { applyAnswer, type FolioHost, folioState } from '../src/index';
import sample from './sample.md?raw';


/** A note of about a megabyte, the size Folio is measured on. */
function largeNote() {
  let note = '';
  for (let n = 0; note.length < 1_000_000; n++) {
    note += `## Section ${n}\n\nA paragraph with **bold** and a [link](https://example.com/${n}), long enough to wrap around once on a narrow screen.\n\n- An item\n  - A nested item\n- [ ] A task\n\n`;
  }
  return note;
}

const notes = ['Inbox', 'Ideas', 'Reading list', 'Projects/Folio', 'Projects/Mindstream'];
const people = ['ada', 'grace', 'linus', 'margaret'];

/** Pictures the user brought, by the `src` the note gives them. They last
 *  as long as the page. */
const assets = new Map<string, string>();

/** A host with a few notes for `[[`, a few people for `@`, and pictures
 *  kept in memory. */
const host: FolioHost = {
  async storeFile(file) {
    const src = `assets/${Date.now().toString(36)}-${file.name.replace(/[^\w.-]/g, '_')}`;
    assets.set(src, URL.createObjectURL(file));
    return src;
  },
  imageUrl(src) {
    return assets.get(src) ?? (/^https?:/.test(src) ? src : undefined);
  },
  complete(kind, query) {
    const found = (names: string[]) => names.filter((name) => name.toLowerCase().includes(query.toLowerCase()));
    if (kind === 'wikilink') {
      return found(notes).map((note) => ({
        label: note.split('/').pop()!,
        detail: note.includes('/') ? note.slice(0, note.lastIndexOf('/')) : undefined,
        markdown: `[[${note}]]`
      }));
    }
    if (kind === 'mention') return found(people).map((name) => ({ label: `@${name}`, markdown: `@${name}` }));
    return [];
  }
};

async function main() {
  await init();

  const large = new URLSearchParams(location.search).has('large');
  const opening = performance.now();
  const left = new FolioEditor(large ? largeNote() : sample);
  const right = FolioEditor.replica();
  right.applyUpdate(left.encodeUpdate(undefined));

  const views = new Map<FolioEditor, EditorView>();
  function share(from: FolioEditor, to: FolioEditor) {
    const update = from.encodeUpdate(to.stateVector());
    const view = views.get(to);
    if (view) applyAnswer(view, to.applyUpdate(update));
  }

  for (const [core, other, id] of [
    [left, right, 'left'],
    [right, left, 'right']
  ] as const) {
    const state = folioState(core, { check: !large, host }, [
      EditorView.updateListener.of((update) => {
        if (update.docChanged) queueMicrotask(() => share(core, other));
      })
    ]);
    views.set(core, new EditorView({ state, parent: document.getElementById(id)! }));
  }

  const opened = performance.now() - opening;
  Object.assign(window, { left, right, views, opened });
}

void main();
