// Two replicas of one note, side by side. Every change on one side goes to
// the other as a Yjs update.
import { EditorView } from '@codemirror/view';
import init, { FolioEditor } from '../wasm/folio_web.js';
import { applyAnswer, folioState } from '../src/index';

const sample = `# Folio in CodeMirror

Type here. **Bold**, *emphasis*, ~~strike~~, \`code\` and [a link](https://example.com) show their markers only at the caret.

- A list item
  - A nested one
- [ ] A task
- [x] A done task

1. First
2. Second
`;

/** A note of about a megabyte, the size Folio is measured on. */
function largeNote() {
  let note = '';
  for (let n = 0; note.length < 1_000_000; n++) {
    note += `## Section ${n}\n\nA paragraph with **bold** and a [link](https://example.com/${n}), long enough to wrap around once on a narrow screen.\n\n- An item\n  - A nested item\n- [ ] A task\n\n`;
  }
  return note;
}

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
    const state = folioState(core, { check: !large }, [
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
