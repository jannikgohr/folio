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

async function main() {
  await init();

  const left = new FolioEditor(sample);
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
  const state = folioState(core, { check: true }, [
    EditorView.updateListener.of((update) => {
      if (update.docChanged) queueMicrotask(() => share(core, other));
    })
  ]);
  views.set(core, new EditorView({ state, parent: document.getElementById(id)! }));
}

Object.assign(window, { left, right, views });
}

void main();
