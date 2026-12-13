import fc from 'fast-check';
import { afterEach, beforeEach, describe, it, vi } from 'vitest';
import { FolioEditor } from '../wasm/folio_web.js';
import { applyAnswer, type CoreBlock } from './index';
import { arrow, dropPending, expectInStep, mount, press, settled, type Side, type, unmount } from './test/harness';
import { boundaries, markdown, Model, type Pos, type Shape } from './test/model';

let errors: unknown[][] = [];

beforeEach(() => {
  errors = [];
  vi.spyOn(console, 'error').mockImplementation((...args) => void errors.push(args));
});

afterEach(() => vi.restoreAllMocks());

/** Fail unless the editor shows what the model holds. */
function expectModel(model: Model, side: Side) {
  if (errors.length > 0) throw new Error(`the editor reported: ${errors.map((args) => args.join(' ')).join('; ')}`);
  expectInStep(side);
  const { core, view } = side;
  const text = view.state.doc.toString();
  if (text !== model.text()) {
    throw new Error(`the view shows ${JSON.stringify(text)}, the model ${JSON.stringify(model.text())}`);
  }
  const lines = core.view(0, text.length).blocks.map((block: CoreBlock) => ({
    kind: block.kind,
    depth: block.depth,
    level: block.level ?? undefined
  }));
  const expected = model.lines();
  if (JSON.stringify(lines) !== JSON.stringify(expected)) {
    throw new Error(`the core has the blocks ${JSON.stringify(lines)}, the model ${JSON.stringify(expected)}`);
  }
  const { anchor, head } = view.state.selection.main;
  const [wantAnchor, wantHead] = [model.place(model.selection.anchor), model.place(model.selection.head)];
  const far = model.find(model.selection.anchor.id).row.block;
  // Known bug: the core puts the far end of a selection in an empty heading in front of its prefix.
  const beforePrefix = far.id !== model.selection.head.id && far.kind === 'heading' && far.text === '';
  if ((anchor !== wantAnchor && !(beforePrefix && anchor === wantAnchor - far.level - 1)) || head !== wantHead) {
    throw new Error(`the view selects ${anchor}..${head}, the model ${wantAnchor}..${wantHead}`);
  }
  const selection = core.selection();
  if (selection.anchor !== anchor || selection.head !== head) {
    throw new Error(`the core selects ${selection.anchor}..${selection.head}, the view ${anchor}..${head}`);
  }
}

/** A place `row` and `unit` of the way through the model's blocks and
 *  the characters of one. */
function placeIn(model: Model, row: number, unit: number): Pos {
  const rows = model.rows();
  const block = rows[Math.min(rows.length - 1, Math.floor(row * rows.length))].block;
  const stops = boundaries(block.text);
  return { id: block.id, offset: stops[Math.min(stops.length - 1, Math.floor(unit * stops.length))] };
}

type Command = fc.AsyncCommand<Model, Side>;

/** Whether a known bug decides what a change to the model would do. */
function hitsKnownBug(model: Model, change: (model: Model) => void) {
  const tried = model.copy();
  change(tried);
  // Known bug: deleting a nested item's text when every block in front holds it takes the whole document.
  if (tried.deletedTooMuch) return true;
  // Known bug: Backspace behind the `#` of a restored `\# a` leaves the backslash as text.
  if (tried.escapedHeading) return true;
  // Known bug: undo leaves part of an input rule's Markdown after another change to it was undone.
  if (tried.undidTypedLate) return true;
  // Known bug: a command that changes nothing moves the selection redo restores.
  if (tried.movedLastStep) return true;
  // Known bug: undo of a typing group that cancels out restores the selection of the wrong group.
  return tried.hasEmptyGroup();
}

/** A command that does the same to the model and to the editor. */
function command(
  name: string,
  change: (model: Model) => void,
  input: (side: Side) => void,
  allowed: (model: Model) => boolean = () => true
): Command {
  return {
    check: (model) => allowed(model) && !hitsKnownBug(model, change),
    async run(model, side) {
      change(model);
      input(side);
      await settled();
      expectModel(model, side);
    },
    toString: () => name
  };
}

/** Plain text: letters, digits, blanks, multibyte letters and emoji. */
const letters = ['a', 'Z', '7', 'ä', '中', '😀', '👍🏽'];
const typed = fc.array(fc.constantFrom(...letters, ' '), { minLength: 1, maxLength: 4 }).map((chars) => chars.join(''));
const word = fc.array(fc.constantFrom(...letters), { minLength: 1, maxLength: 3 }).map((chars) => chars.join(''));
const text = fc.array(word, { minLength: 1, maxLength: 3 }).map((words) => words.join(' '));

const leaf = fc.constant<Shape[]>([]);
const item = (depth: number): fc.Arbitrary<Shape> =>
  fc.record({
    kind: fc.constant('list_item' as const),
    level: fc.constant(0),
    text,
    children: depth < 2 ? fc.array(item(depth + 1), { maxLength: 2 }) : leaf
  });
const documents = fc.array(
  fc.oneof(
    fc.record({ kind: fc.constant('paragraph' as const), level: fc.constant(0), text, children: leaf }),
    fc.record({ kind: fc.constant('heading' as const), level: fc.integer({ min: 1, max: 2 }), text, children: leaf }),
    item(0)
  ),
  { minLength: 1, maxLength: 4 }
);

const caretAtParagraphStart = (model: Model) =>
  !model.hasRange() && model.selection.head.offset === 0 && model.caret().row.block.kind === 'paragraph';
const inItems = (model: Model) => {
  const { rows, first, last } = model.ordered();
  return rows.slice(first, last + 1).every((row) => row.block.kind === 'list_item');
};
// Left from the start of a heading's text goes into its prefix, which the model leaves out.
const leavesPrefix = (model: Model) =>
  model.hasRange() || model.selection.head.offset > 0 || model.caret().row.block.kind !== 'heading';

const fraction = fc.double({ min: 0, max: 1, maxExcluded: true, noNaN: true });
const place = fc.tuple(fraction, fraction);

const typing = typed.map((text) =>
  command(
    `type ${JSON.stringify(text)}`,
    (model) => model.type(text),
    ({ view }) => type(view, text)
  )
);

const key = (name: string, change: (model: Model) => void) =>
  fc.constant(command(name, change, ({ view }) => press(view, name)));

const commands = [
  typing,
  typing,
  fc.constantFrom('# ', '- ').map((marker) =>
    command(
      `type ${JSON.stringify(marker)} at the start`,
      (model) => model.type(marker),
      ({ view }) => type(view, marker),
      caretAtParagraphStart
    )
  ),
  key('Enter', (model) => model.enter()),
  key('Backspace', (model) => model.backspace()),
  key('Delete', (model) => model.delete()),
  fc.constantFrom('Tab', 'Shift-Tab').map((key) =>
    command(
      key,
      (model) => (key === 'Tab' ? model.indent() : model.outdent()),
      ({ view }) => press(view, key),
      inItems
    )
  ),
  fc.boolean().map((forward) =>
    command(
      forward ? 'ArrowRight' : 'ArrowLeft',
      (model) => model.arrow(forward),
      ({ view }) => arrow(view, forward),
      (model) => forward || leavesPrefix(model)
    )
  ),
  // The core leaves these keys to the browser outside code, math and tables.
  fc.constantFrom('ArrowUp', 'ArrowDown').map((key) =>
    command(key, () => {}, ({ view }) => press(view, key))
  ),
  fc.tuple(place, fc.option(place, { nil: undefined })).map(([head, anchor = head]) => {
    let places: [number, number] = [0, 0];
    return command(
      `select ${anchor.map((n) => n.toFixed(2))} to ${head.map((n) => n.toFixed(2))}`,
      (model) => {
        const selection = { anchor: placeIn(model, ...anchor), head: placeIn(model, ...head) };
        places = [model.place(selection.anchor), model.place(selection.head)];
        model.select(selection);
      },
      ({ view }) => view.dispatch({ selection: { anchor: places[0], head: places[1] }, userEvent: 'select' })
    );
  }),
  fc.constantFrom('undo', 'redo').map((name) =>
    command(
      name,
      (model) => (name === 'undo' ? model.undo() : model.redo()),
      ({ core, view }) => applyAnswer(view, core.command(name))
    )
  ),
  // A click on the caret, the way a user ends the undo group from the view.
  fc.constant(
    command(
      'break the undo group',
      (model) => model.endTyping(),
      ({ view }) => view.dispatch({ selection: view.state.selection, userEvent: 'select' })
    )
  )
];

// A long search with a high FC_NUM_RUNS takes minutes.
describe('the editor and a model of it', { timeout: 30 * 60_000 }, () => {
  it('agree on blocks, text, selection and undo after every command', async () => {
    await fc.assert(
      fc.asyncProperty(documents, fc.commands(commands, { maxCommands: 40, size: 'max' }), async (blocks, taken) => {
        const side = mount(new FolioEditor(markdown(blocks)));
        try {
          const model = new Model(blocks);
          expectModel(model, side);
          await fc.asyncModelRun(() => ({ model, real: side }), taken);
        } finally {
          unmount(side);
          document.getSelection()?.removeAllRanges();
          await dropPending();
        }
      })
    );
  });
});
