import { readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FolioEditor } from '../wasm/folio_web.js';
import { applyAnswer, type CoreBlock } from './index';
import { dropPending, expectInStep, mount, replicaOf, type Side, settled, unmount } from './test/harness';

const corpus = resolve(__dirname, '../../../crates/folio-markdown/tests/corpus');
const files = readdirSync(corpus).filter((name) => name.endsWith('.md'));

// The view checks the whole document after every change, so visiting each
// of the long file's blocks takes a minute. By default a file gets about a
// hundred visits spread over it. FOLIO_CORPUS_ALL_BLOCKS=1 visits each block.
const allBlocks = process.env.FOLIO_CORPUS_ALL_BLOCKS === '1';

const sides: Side[] = [];
let errors: unknown[][] = [];

beforeEach(() => {
  errors = [];
  vi.spyOn(console, 'error').mockImplementation((...args) => void errors.push(args));
});

afterEach(async () => {
  vi.restoreAllMocks();
  sides.splice(0).forEach(unmount);
  document.getSelection()?.removeAllRanges();
  await dropPending();
});

function expectQuiet(side: Side) {
  if (errors.length > 0) throw new Error(`the editor reported: ${errors.map((args) => args.join(' ')).join('; ')}`);
  expectInStep(side);
}

const blocksOf = ({ core, view }: Side): CoreBlock[] => core.view(0, view.state.doc.length).blocks;

/** Put the caret into a block, the way a click does. A table cell takes
 *  it through the core, as a press on the cell does. */
async function enter(side: Side, block: CoreBlock) {
  const at = Math.floor((block.from + block.to) / 2);
  if (block.row === undefined) side.view.dispatch({ selection: { anchor: at }, userEvent: 'select' });
  else applyAnswer(side.view, side.core.select(at, at));
  await settled();
}

describe('the documents in the corpus', () => {
  it.each(files)('%s stays the same while the caret visits each block', async (name) => {
    const side = mount(new FolioEditor(readFileSync(resolve(corpus, name), 'utf8')));
    sides.push(side);
    const saved = side.core.markdown();
    const count = blocksOf(side).length;
    const every = allBlocks ? 1 : Math.ceil(count / 100);
    for (let index = 0; index < count; index += every) {
      await enter(side, blocksOf(side)[index]);
      expectQuiet(side);
    }
    await enter(side, blocksOf(side)[0]);
    expectQuiet(side);
    expect(side.core.markdown()).toBe(saved);

    const replica = replicaOf(side);
    sides.push(replica);
    expect(replica.core.markdown()).toBe(saved);
  });
});
