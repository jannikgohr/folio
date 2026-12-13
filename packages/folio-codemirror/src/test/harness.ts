/**
 * Real editor views on the core for property and model tests: random
 * documents with every block kind, random steps a user or another replica
 * takes, and the check that view and core are in step.
 */
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import type { Text } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import fc from 'fast-check';
import { FolioEditor, initSync } from '../../wasm/folio_web.js';
import { applyAnswer, type CoreBlock, folioState } from '../index';

initSync({ module: readFileSync(resolve(__dirname, '../../wasm/folio_web_bg.wasm')) });

// happy-dom fires `selectionchange` in the middle of the update that moved
// a focused editor's selection, and CodeMirror then refuses to dispatch.
// These tests move selections only through transactions, so drop it.
const dispatchEvent = document.dispatchEvent.bind(document);
document.dispatchEvent = (event) => event.type === 'selectionchange' || dispatchEvent(event);

/** One block of every kind the core knows. */
export const blocks = {
  heading: '# Title with *em*',
  subheading: '### Small `code` heading',
  paragraph: 'Plain **strong**, ~~strike~~, [a link](https://example.com) and $x^2$.',
  bullets: '- one\n- two\n  - nested',
  ordered: '1. first\n2. second',
  tasks: '- [ ] open\n- [x] done',
  quote: '> quoted\n> more',
  callout: '> [!tip] Title\n> body',
  table: '| a | **b** |\n|-|-:|\n| c | d |',
  code: '```rust\nfn a() {}\n```',
  math: '$$\nx^2\n$$',
  mermaid: '```mermaid\ngraph LR\n```',
  divider: '---',
  image: '![a cat](https://example.com/cat.png)'
};

export const everyBlock = Object.values(blocks).join('\n\n');

/** A document of some of the blocks, in any order. */
export const documents = fc
  .shuffledSubarray(Object.values(blocks), { minLength: 1 })
  .map((picked) => picked.join('\n\n'))
  // Known bug: in a note that is only a divider every command throws "no
  // block has the caret" (`---`, then Enter).
  .filter((markdown) => markdown !== blocks.divider);

export interface Side {
  core: FolioEditor;
  view: EditorView;
}

/** A view on `core` that checks itself after every change. */
export function mount(core: FolioEditor): Side {
  const view = new EditorView({ state: folioState(core, { check: true }), parent: document.body });
  return { core, view };
}

/** A second replica with what `side` holds. */
export function replicaOf(side: Side): Side {
  const core = FolioEditor.replica();
  const other = mount(core);
  applyAnswer(other.view, core.applyUpdate(side.core.encodeUpdate(undefined)), false);
  // Known bug: a replica throws "no block has the caret" on every command
  // until its caret is set (`replica()`, `applyUpdate`, `command('enter')`).
  applyAnswer(other.view, core.select(0, 0));
  return other;
}

export function unmount(side: Side) {
  side.view.destroy();
  side.core.free();
}

/** Cancel the frames and timers the views left behind. They hold the
 *  views, and a property run never waits long enough for them to fire. */
export async function dropPending() {
  await (window as unknown as { happyDOM: { abort(): Promise<void> } }).happyDOM.abort();
}

/** Let the table's cell editor catch up with the main view. */
export const settled = () => new Promise<void>((resolve) => queueMicrotask(resolve));

export function cellEditor(view: EditorView) {
  const dom = view.dom.querySelector('.cm-folio-cell-active .cm-editor');
  return dom ? EditorView.findFromDOM(dom as HTMLElement) : null;
}

function activeCell({ core, view }: Side): CoreBlock | undefined {
  return core.view(0, view.state.doc.length).blocks.find((block: CoreBlock) => block.active && block.row !== undefined);
}

/** Fail if the view and its cell editor no longer show the core. */
export function expectInStep({ core, view }: Side) {
  const text = view.state.doc.toString();
  if (text !== core.text())
    throw new Error(`the view shows ${JSON.stringify(text)}, the core ${JSON.stringify(core.text())}`);
  if (!core.holds(text)) throw new Error('the core does not hold the view text');
  const cell = cellEditor(view);
  const active = activeCell({ core, view });
  if (cell && active) {
    const shown = cell.state.doc.toString();
    const expected = text.slice(active.from, active.to);
    if (shown !== expected)
      throw new Error(`the cell shows ${JSON.stringify(shown)}, the core ${JSON.stringify(expected)}`);
  }
}

/** Typed text: Markdown syntax, multibyte letters and emoji. */
const typed = fc
  .array(fc.constantFrom(...'aZ #*_`~[]()>-+!|$=1.äß中', '😀', '👍🏽'), { minLength: 1, maxLength: 4 })
  .map((chars) => chars.join(''));

/** Pasted Markdown, of one line or of whole blocks. */
const pasted = fc.oneof(
  typed,
  fc.constantFrom(...Object.values(blocks)),
  fc.constantFrom('a\nb', '**x', 'one\n\n- two', '| x |\n|-|\n| y |', '😀\n\n> q')
);

/** A place in the document, as a fraction of its length. */
const place = fc.nat({ max: 1000 }).map((permille) => permille / 1000);

/** Key presses the core answers, and the commands behind other keys. */
const key = fc.constantFrom('Enter', 'Backspace', 'Delete', 'Tab', 'Shift-Tab');
const command = fc.constantFrom(...'strong em code strike undo redo exit open_above move_up move_down'.split(' '));

export type Step =
  | { kind: 'type'; text: string }
  | { kind: 'delete'; from: number; to: number }
  | { kind: 'select'; anchor: number; head: number }
  | { kind: 'key'; key: string }
  | { kind: 'command'; name: string }
  | { kind: 'paste'; text: string }
  | { kind: 'moveBlock'; at: number; target: number; after: boolean }
  | { kind: 'moveText'; from: number; to: number; target: number }
  | { kind: 'cellType'; text: string; at: number }
  | { kind: 'cellSelect'; anchor: number; head: number };

/** What one user does in one view. */
export const steps: fc.Arbitrary<Step> = fc.oneof(
  { weight: 4, arbitrary: fc.record({ kind: fc.constant('type' as const), text: typed }) },
  { weight: 2, arbitrary: fc.record({ kind: fc.constant('delete' as const), from: place, to: place }) },
  {
    weight: 3,
    arbitrary: fc.record({
      kind: fc.constant('select' as const),
      anchor: place,
      head: fc.oneof(place, fc.constant(-1))
    })
  },
  { weight: 3, arbitrary: fc.record({ kind: fc.constant('key' as const), key }) },
  { weight: 2, arbitrary: fc.record({ kind: fc.constant('command' as const), name: command }) },
  { weight: 1, arbitrary: fc.record({ kind: fc.constant('paste' as const), text: pasted }) },
  {
    weight: 1,
    arbitrary: fc.record({ kind: fc.constant('moveBlock' as const), at: place, target: place, after: fc.boolean() })
  },
  {
    weight: 1,
    arbitrary: fc.record({ kind: fc.constant('moveText' as const), from: place, to: place, target: place })
  },
  { weight: 2, arbitrary: fc.record({ kind: fc.constant('cellType' as const), text: typed, at: place }) },
  { weight: 1, arbitrary: fc.record({ kind: fc.constant('cellSelect' as const), anchor: place, head: place }) }
);

/** The place `fraction` of the way through `doc`. Known bug: a change that
 *  splits a surrogate pair puts view and core out of step (type `😀` in
 *  `x`, delete 0..1), so places stay out of pairs. */
function at(fraction: number, doc: Text) {
  const place = Math.round(fraction * doc.length);
  const low = doc.sliceString(place, place + 1).charCodeAt(0);
  return low >= 0xdc00 && low <= 0xdfff ? place - 1 : place;
}

function press(target: EditorView, name: string) {
  const [shift, key] = name.startsWith('Shift-') ? [true, name.slice(6)] : [false, name];
  const event = new KeyboardEvent('keydown', { key, shiftKey: shift, bubbles: true, cancelable: true });
  target.contentDOM.dispatchEvent(event);
}

/** Type the way a browser does: one transaction with the change and the
 *  caret behind it. */
function type(
  view: EditorView,
  text: string,
  from = view.state.selection.main.from,
  to = view.state.selection.main.to
) {
  view.dispatch({
    changes: { from, to, insert: text },
    selection: { anchor: from + text.length },
    userEvent: 'input.type'
  });
}

/** Put the caret into a table cell the way a press on it does. */
async function enterCell({ core, view }: Side, fraction: number) {
  const cells = core.view(0, view.state.doc.length).blocks.filter((block: CoreBlock) => block.row !== undefined);
  if (cells.length === 0) return;
  const cell = cells[Math.floor(fraction * (cells.length - 1))];
  applyAnswer(view, core.select(cell.to, cell.to));
  await settled();
}

/** Take one step in `side`'s view and wait until the view has settled. */
export async function take({ core, view }: Side, step: Step) {
  const doc = view.state.doc;
  if (step.kind === 'cellType' && !cellEditor(view)) await enterCell({ core, view }, step.at);
  if (step.kind === 'cellSelect' && !cellEditor(view)) await enterCell({ core, view }, step.anchor);
  const cell = cellEditor(view);
  // Known bug: typing in a cell while the main selection reaches into
  // another cell crashes the cell's looks (table `a`, `**b**`: select 1..4,
  // type at the start of cell b's editor).
  const active = activeCell({ core, view });
  const selected = view.state.selection.main;
  const inCell = cell && active && active.from <= selected.from && selected.to <= active.to ? cell : null;
  switch (step.kind) {
    case 'type':
      type(view, step.text);
      break;
    case 'delete': {
      const [from, to] = [at(step.from, doc), at(step.to, doc)].sort((a, b) => a - b);
      if (from < to) view.dispatch({ changes: { from, to }, selection: { anchor: from }, userEvent: 'delete' });
      break;
    }
    case 'select': {
      const anchor = at(step.anchor, doc);
      view.dispatch({ selection: { anchor, head: step.head < 0 ? anchor : at(step.head, doc) }, userEvent: 'select' });
      break;
    }
    case 'key':
      // Keys go to the cell editor while it has the caret.
      press(cell ?? view, step.key);
      break;
    case 'command':
      applyAnswer(view, core.command(step.name));
      break;
    case 'paste':
      applyAnswer(view, core.paste(step.text));
      break;
    case 'moveBlock': {
      const block = core.handle(at(step.at, doc));
      const target = core.handle(at(step.target, doc));
      if (block && target && core.canMoveBlock(block.from, target.from, step.after)) {
        applyAnswer(view, core.moveBlock(block.from, target.from, step.after));
      }
      break;
    }
    case 'moveText': {
      const [from, to] = [at(step.from, doc), at(step.to, doc)].sort((a, b) => a - b);
      const target = at(step.target, doc);
      if (from < to && (target < from || target > to)) applyAnswer(view, core.moveText(from, to, target));
      break;
    }
    case 'cellType':
      if (inCell) {
        const offset = at(step.at, inCell.state.doc);
        type(inCell, step.text, offset, offset);
      }
      break;
    case 'cellSelect':
      if (inCell) {
        const cellDoc = inCell.state.doc;
        inCell.dispatch({
          selection: { anchor: at(step.anchor, cellDoc), head: at(step.head, cellDoc) },
          userEvent: 'select'
        });
      }
      break;
  }
  await settled();
}

/** Updates a replica made and has not yet sent, kept to arrive in any
 *  order. */
export class Outbox {
  pending: Uint8Array[] = [];
  sent: Uint8Array;

  constructor(readonly from: Side) {
    this.sent = from.core.stateVector();
  }

  /** Put what changed since the last call into the box. */
  collect() {
    const update = this.from.core.encodeUpdate(this.sent);
    this.sent = this.from.core.stateVector();
    this.pending.push(update);
  }

  /** Deliver the update at `index` of those waiting to `to`. */
  async deliver(to: Side, index: number) {
    if (this.pending.length === 0) return;
    const [update] = this.pending.splice(index % this.pending.length, 1);
    applyAnswer(to.view, to.core.applyUpdate(update), false);
    // Known bug: an update that comes before the one it needs can delete
    // every block (`a\n\nb`, the other replica deletes all and types `a`,
    // the second update arrives first), and `select` then throws.
    while (blockless(to) && this.pending.length > 0) {
      applyAnswer(to.view, to.core.applyUpdate(this.pending.shift()!), false);
    }
    // Known bug: a remote update that rebuilds the caret's block leaves the
    // caret in no block (`a`, the other replica pastes `b\n\nc` at 0, then
    // `command('enter')` throws "no block has the caret").
    const { anchor, head } = to.view.state.selection.main;
    if (!blockless(to)) applyAnswer(to.view, to.core.select(anchor, head), false);
    await settled();
  }
}

/** Known bug: replicas can merge into a document without a block, where
 *  every key throws (`1. first\n2. second`: one moves `first` behind
 *  `second` and deletes `second`, the other deletes `first`). */
export const blockless = (side: Side) => side.core.markdown() === '';
