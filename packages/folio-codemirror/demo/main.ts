// The Folio web demo: a note in the editor, and a second copy of it that
// shares every change and shows where the other caret is, the way two
// people in one note would.
import {
  createFolio,
  type Folio,
  type FolioHost,
  type TableLayout,
  type TableSizing,
  type TableWidth
} from '../src/index';
import sample from './sample.md?raw';
import { aboveKeyboard, toolbar } from './toolbar';

/** A note of about a megabyte, the size Folio is measured on. */
function largeNote() {
  let note = '';
  for (let n = 0; note.length < 1_000_000; n++) {
    note += `## Section ${n}\n\nA paragraph with **bold** and a [link](https://example.com/${n}), long enough to wrap around once on a narrow screen.\n\n- An item\n  - A nested item\n- [ ] A task\n\n`;
  }
  return note;
}

/** A table of many columns, short and long, to try the sizing of tables
 *  on. */
function bigTable() {
  const people = ['Ada Lovelace', 'Grace Hopper', 'Linus Torvalds', 'Margaret Hamilton', 'Alan Kay', 'Barbara Liskov'];
  const notes = [
    'Ships the parser',
    'Waiting on review from the core team before the release can go out',
    '',
    'Blocked: the export drops the alignment of a column that was moved, see the issue',
    'Done',
    'Needs a test for tables inside a callout and inside a list item'
  ];
  const rows = [
    '| # | Task | Owner | Status | Due | Estimate | Notes | Link |',
    '| --: | :-- | :-- | :-: | :-- | --: | :-- | :-- |'
  ];
  for (let n = 1; n <= 24; n++) {
    rows.push(
      `| ${n} | Task number ${n} | ${people[n % people.length]} | ${n % 3 === 0 ? 'done' : 'open'} | 2026-12-${String(n).padStart(2, '0')} | ${(n * 37) % 90}h | ${notes[n % notes.length]} | https://example.com/folio/issues/${1000 + n} |`
    );
  }
  return `\n## A bigger table\n\n${rows.join('\n')}\n`;
}

const notes = ['Inbox', 'Ideas', 'Reading list', 'Projects/Folio', 'Projects/Mindstream'];
const people = ['ada', 'grace', 'linus', 'margaret'];

/** Pictures the user brought, by the `src` the note gives them. They last
 *  as long as the page. */
const assets = new Map<string, string>();

/** Where the browser keeps how the user laid out the demo note's tables.
 *  Storage can be missing or full, and then a layout lasts as long as the
 *  page. */
const tableKey = (index: number) => `folio-demo-table-${large ? 'large' : 'sample'}-${index}`;

function loadTable(index: number): TableLayout | undefined {
  try {
    const layout = JSON.parse(localStorage.getItem(tableKey(index)) ?? 'null');
    return Array.isArray(layout?.widths) && Array.isArray(layout?.shares) ? layout : undefined;
  } catch {
    return undefined;
  }
}

function saveTable(index: number, layout: TableLayout | undefined) {
  try {
    if (layout) localStorage.setItem(tableKey(index), JSON.stringify(layout));
    else localStorage.removeItem(tableKey(index));
  } catch {
    // Nothing to keep it in.
  }
}

/** A host with a few notes for `[[`, a few people for `@`, pictures kept
 *  in memory and table layouts kept in the browser. */
function hostFor(presence: (selection: Uint8Array | undefined) => void): FolioHost {
  return {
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
    },
    async storeFile(file) {
      const src = `assets/${Date.now().toString(36)}-${file.name.replace(/[^\w.-]/g, '_')}`;
      assets.set(src, URL.createObjectURL(file));
      return src;
    },
    imageUrl(src) {
      return assets.get(src) ?? (/^(https?|data|blob):/.test(src) ? src : undefined);
    },
    presence,
    loadTable,
    saveTable
  };
}

const query = new URLSearchParams(location.search);
const large = query.has('large');
const single = query.has('single');
const sizings = ['auto', 'sheet', 'document', 'content'];
const tableSizing = (sizings.includes(query.get('tables') ?? '') ? query.get('tables') : 'content') as TableSizing;
const tableWidth = (query.get('width') === 'fit' ? 'fit' : 'grow') as TableWidth;
/** On a touch screen the toolbar stands above the keyboard, and selected
 *  text gets the system's menu to copy and paste instead of the editor's
 *  toolbar. */
const touch = matchMedia('(pointer: coarse)').matches;

async function main() {
  const status = document.getElementById('status')!;
  const output = document.getElementById('markdown')!;
  const opening = performance.now();
  const editors: Folio[] = [];
  const names = ['You', 'Copy'];
  const colors = ['#2563eb', '#db2777'];

  const showMarkdown = () => {
    if (!large) output.textContent = editors[0].markdown();
  };

  for (const [id, name, value] of [
    ['sizing', 'tables', tableSizing],
    ['width', 'width', tableWidth]
  ]) {
    const picker = document.getElementById(id) as HTMLSelectElement;
    picker.value = value;
    picker.addEventListener('change', () => {
      query.set(name, picker.value);
      location.search = query.toString();
    });
  }
  // The browser's own table layout has no room to give.
  (document.getElementById('width') as HTMLSelectElement).disabled = tableSizing === 'auto';

  document.body.classList.toggle('touch', touch);
  const bar = document.getElementById('bar')!;
  const commands = toolbar(bar);
  if (touch) aboveKeyboard(bar);

  for (const [index, id] of (single ? ['left'] : ['left', 'right']).entries()) {
    const other = () => editors[1 - index];
    const editor = await createFolio({
      parent: document.getElementById(id)!,
      markdown: index === 0 ? (large ? largeNote() : sample + bigTable()) : undefined,
      tableSizing,
      tableWidth,
      check: !large,
      surfaces: { commands },
      selectionToolbar: !touch,
      host: hostFor((selection) =>
        queueMicrotask(() => other()?.setPeers([{ id: index, name: names[index], color: colors[index], selection }]))
      ),
      onChange(local) {
        if (!local) return;
        queueMicrotask(() => {
          const to = other();
          if (to) to.applyUpdate(editor.encodeUpdate(to.stateVector()));
          showMarkdown();
        });
      }
    });
    if (index === 1) editor.applyUpdate(editors[0].encodeUpdate());
    editors.push(editor);
  }
  showMarkdown();
  const readable = document.getElementById('readable') as HTMLInputElement;
  const showReadable = () => {
    document.body.classList.toggle('readable', readable.checked);
    for (const editor of editors) editor.view.requestMeasure();
  };
  readable.addEventListener('change', showReadable);
  showReadable();
  status.textContent = `Opened in ${Math.round(performance.now() - opening)} ms`;
  editors[0].focus();
  Object.assign(window, { editors, left: editors[0], right: editors[1] });
}

main().catch((error) => {
  console.error(error);
  document.getElementById('status')!.textContent = `Failed: ${String(error)}`;
});
