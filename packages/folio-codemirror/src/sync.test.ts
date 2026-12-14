import fc from 'fast-check';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FolioEditor } from '../wasm/folio_web.js';
import { applyAnswer } from './core';
import { redraw, seedUpdate } from './index';
import {
  cellEditor,
  documents,
  dropPending,
  expectInStep,
  mount,
  Outbox,
  replicaOf,
  type Side,
  settled,
  type Step,
  steps,
  take,
  type,
  unmount,
  Wire
} from './test/harness';

const sides: Side[] = [];
let errors: unknown[][] = [];

beforeEach(() => {
  errors = [];
  // `check: true` and a refused change report through the console.
  vi.spyOn(console, 'error').mockImplementation((...args) => void errors.push(args));
});

afterEach(async () => {
  vi.restoreAllMocks();
  await close();
});

function open(core: FolioEditor) {
  errors = [];
  const side = mount(core);
  sides.push(side);
  return side;
}

async function close() {
  sides.splice(0).forEach(unmount);
  document.getSelection()?.removeAllRanges();
  await dropPending();
}

function expectQuiet(side: Side) {
  if (errors.length > 0) throw new Error(`the editor reported: ${errors.map((args) => args.join(' ')).join('; ')}`);
  expectInStep(side);
}

/** A step of one of two replicas, or an update one sends the other. */
type Action = { side: 0 | 1; step: Step } | { side: 0 | 1; deliver: number };

const actions: fc.Arbitrary<Action> = fc.oneof(
  { weight: 4, arbitrary: fc.record({ side: fc.constantFrom(0 as const, 1 as const), step: steps }) },
  { weight: 1, arbitrary: fc.record({ side: fc.constantFrom(0 as const, 1 as const), deliver: fc.nat() }) }
);

// A long search with a high FC_NUM_RUNS takes minutes.
describe('the view and the core', { timeout: 30 * 60_000 }, () => {
  it('stay in step through random steps in one view', async () => {
    await fc.assert(
      fc.asyncProperty(documents, fc.array(steps, { maxLength: 30 }), async (markdown, taken) => {
        const side = open(new FolioEditor(markdown));
        try {
          for (const step of taken) {
            await take(side, step);
            expectQuiet(side);
          }
        } finally {
          await close();
        }
      })
    );
  });

  it.each([
    ['diffs of state vectors', Outbox],
    ['update events', Wire]
  ])('stay in step on two replicas that exchange %s in any order, and agree once synced', async (_, Kind) => {
    await fc.assert(
      fc.asyncProperty(documents, fc.array(actions, { maxLength: 30 }), async (markdown, taken) => {
        const left = open(new FolioEditor(markdown));
        const right = replicaOf(left);
        sides.push(right);
        try {
          const pair = [left, right];
          const outboxes = [new Kind(left), new Kind(right)];
          for (const action of taken) {
            const side = pair[action.side];
            if ('step' in action) {
              await take(side, action.step);
              outboxes[action.side].collect();
            } else {
              await outboxes[1 - action.side].deliver(side, action.deliver);
            }
            expectQuiet(side);
          }
          for (const [index, outbox] of outboxes.entries()) {
            while (outbox.pending.length > 0) await outbox.deliver(pair[1 - index], 0);
          }
          expectQuiet(left);
          expectQuiet(right);
          expect(right.core.markdown()).toBe(left.core.markdown());
        } finally {
          await close();
        }
      })
    );
  });

  it('draw an image whose alt text another replica split over two lines', async () => {
    const left = open(new FolioEditor('![a cat](https://example.com/cat.png)\n\n```mermaid\ngraph LR\n```'));
    const right = replicaOf(left);
    sides.push(right);
    const outbox = new Outbox(right);
    await take(right, { kind: 'select', anchor: 0.033, head: -1 });
    await take(right, { kind: 'paste', text: 'a\nb' });
    await take(right, { kind: 'paste', text: 'one\n\n- two' });
    outbox.collect();
    while (outbox.pending.length > 0) await outbox.deliver(left, 0);
    expectQuiet(left);
    expect(left.view.dom.querySelector('.cm-folio-image')).not.toBeNull();
    expect(left.core.markdown()).toBe(right.core.markdown());
  });

  it('keep what a peer typed into a block that a replace leaves as it was', async () => {
    const left = open(new FolioEditor('# Note\n\nkept\n\nold'));
    const right = replicaOf(left);
    sides.push(right);
    const outboxes = [new Outbox(left), new Outbox(right)];
    right.view.dispatch({ selection: { anchor: 'Note\nkept'.length + 2 } });
    type(right.view, ' by a peer');
    applyAnswer(left.view, left.core.replaceMarkdown('# Note\n\nkept\n\nnew'), false);
    outboxes[0].collect();
    outboxes[1].collect();
    await outboxes[0].deliver(right, 0);
    await outboxes[1].deliver(left, 0);
    expectQuiet(left);
    expectQuiet(right);
    expect(left.core.markdown()).toBe('# Note\n\nkept by a peer\n\nnew\n');
    expect(right.core.markdown()).toBe(left.core.markdown());
  });

  it('draw an open cell again only once it shows what a peer typed into it', async () => {
    const left = open(new FolioEditor('| a | b |\n|-|-|\n| c | d |'));
    const right = replicaOf(left);
    sides.push(right);
    const outbox = new Outbox(left);
    applyAnswer(right.view, right.core.select(1, 1));
    await settled();
    expect(cellEditor(right.view)).not.toBeNull();
    type(left.view, 'xyz', 0, 0);
    outbox.collect();
    // Something the looks depend on arrives, such as a language, just
    // before the update.
    right.view.dispatch({ effects: redraw.of(null) });
    await outbox.deliver(right, 0);
    expectQuiet(right);
    expect(cellEditor(right.view)!.state.doc.toString()).toBe('xyza');
  });

  it('show a note seeded twice on a replica once', async () => {
    const side = open(FolioEditor.replica());
    const note = '# Note\n\n- one\n  - two\n';
    applyAnswer(side.view, side.core.applyUpdate(seedUpdate(note)), false);
    applyAnswer(side.view, side.core.applyUpdate(seedUpdate(note)), false);
    expectQuiet(side);
    expect(side.core.markdown()).toBe(note);
  });
});
