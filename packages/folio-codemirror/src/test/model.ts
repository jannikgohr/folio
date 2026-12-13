/**
 * A reference of what the editor holds for paragraphs, headings and
 * bullets with plain text: the blocks, the selection and the undo
 * history, with the rules of `folio-editor`'s commands. Offsets count
 * UTF-16 code units of a block's text, without a heading's prefix.
 */
export type Kind = 'paragraph' | 'heading' | 'list_item';

/** A block as a document to open is written. */
export interface Shape {
  kind: Kind;
  level: number;
  text: string;
  children: Shape[];
}

export interface Block extends Shape {
  id: number;
  children: Block[];
}

export interface Pos {
  id: number;
  offset: number;
}

export interface Selection {
  anchor: Pos;
  head: Pos;
}

interface State {
  blocks: Block[];
  selection: Selection;
}

/** One undo group and the selection around it. */
interface Step {
  before: State;
  after: State;
  /** The typed Markdown of an input rule, or the rule's change. */
  rule?: 'typed' | 'change';
  typing?: boolean;
  /** Enter moved an item's text in front of its children. */
  splitsItem?: boolean;
}

export interface Row {
  block: Block;
  parent: Block | undefined;
  /** The list the block is in: its parent's children or the root. */
  siblings: Block[];
  index: number;
  depth: number;
}

const segmenter = new Intl.Segmenter();

/** Where the characters a person sees as one start, and the end. */
export function boundaries(text: string) {
  return [...segmenter.segment(text)].map((segment) => segment.index).concat(text.length);
}

function previousBoundary(text: string, at: number) {
  return boundaries(text).filter((boundary) => boundary < at).pop() ?? 0;
}

function nextBoundary(text: string, at: number) {
  return boundaries(text).find((boundary) => boundary > at) ?? text.length;
}

const isSpace = (char: string | undefined) => char !== undefined && /\s/u.test(char);

/** The prefix a block's line starts with. */
export function prefix(block: Shape) {
  return block.kind === 'heading' ? `${'#'.repeat(block.level)} ` : '';
}

export class Model {
  blocks: Block[];
  selection: Selection;
  undone: Step[] = [];
  redone: Step[] = [];
  /** The last change was typing, so more typing joins its undo group. */
  typing = false;
  nextId = 0;

  /** Undo took back the Markdown of an input rule after more than the
   *  rule's own undo, and the core leaves part of it. */
  undidTypedLate = false;

  /** Undo or redo brought back a paragraph whose text reads as a
   *  heading. Its buffer then spells the `#` with an escape, which stays
   *  through edits until the caret leaves, and the model has no buffer. */
  escapedHeading = false;

  /** Undo took back typing that an undone Enter had moved and brought
   *  back, after an edit since. Yrs's `follow_redone` finds only the first
   *  part of a restored item that was split, and the core keeps the rest. */
  undidSplitRedone = false;
  /** How many steps were left when undo took back an Enter that split an
   *  item, and whether the blocks changed since. */
  restoredSplit: number | undefined;
  editedSinceSplit = false;

  constructor(blocks: Shape[]) {
    const number = (block: Shape): Block => ({
      ...block,
      id: this.nextId++,
      children: block.children.map(number)
    });
    this.blocks = blocks.map(number);
    this.selection = this.caretAt(this.blocks[0].id, 0);
  }

  /** A copy to try a command on. */
  copy(): Model {
    return Object.assign(Object.create(Model.prototype), structuredClone({ ...this }));
  }

  rows(): Row[] {
    const rows: Row[] = [];
    const walk = (siblings: Block[], parent: Block | undefined, depth: number) => {
      siblings.forEach((block, index) => {
        rows.push({ block, parent, siblings, index, depth });
        walk(block.children, block, depth + (block.kind === 'list_item' ? 1 : 0));
      });
    };
    walk(this.blocks, undefined, 0);
    return rows;
  }

  find(id: number) {
    const rows = this.rows();
    const at = rows.findIndex((row) => row.block.id === id);
    if (at < 0) throw new Error(`the model has no block ${id}`);
    return { rows, at, row: rows[at] };
  }

  /** The children of `parent`, or the root's. */
  listOf(parent: Block | undefined) {
    return parent ? parent.children : this.blocks;
  }

  detach(id: number) {
    const { row } = this.find(id);
    row.siblings.splice(row.index, 1);
    return row.block;
  }

  move(id: number, parent: Block | undefined, index: number) {
    const block = this.detach(id);
    this.listOf(parent).splice(index, 0, block);
  }

  newBlock(kind: Kind, text: string): Block {
    return { id: this.nextId++, kind, level: 0, text, children: [] };
  }

  /** A block that goes and leaves its children in its place. */
  removeKeepingChildren(row: Row) {
    row.block.children.forEach((child, offset) => row.siblings.splice(row.index + 1 + offset, 0, child));
    row.block.children = [];
    row.siblings.splice(row.index, 1);
  }

  turnInto(row: Row, kind: Kind) {
    row.block.kind = kind;
    row.block.level = 0;
    // A paragraph holds no children, so they move out behind it.
    if (kind !== 'list_item') {
      row.siblings.splice(row.index + 1, 0, ...row.block.children);
      row.block.children = [];
    }
    this.selection = this.caretAt(row.block.id, 0);
  }

  caretAt(id: number, offset: number): Selection {
    return { anchor: { id, offset }, head: { id, offset } };
  }

  hasRange() {
    const { anchor, head } = this.selection;
    return anchor.id !== head.id || anchor.offset !== head.offset;
  }

  /** The ends of the selection in reading order, with their rows. */
  ordered() {
    const { anchor, head } = this.selection;
    const rows = this.rows();
    const at = (pos: Pos) => rows.findIndex((row) => row.block.id === pos.id);
    const [start, end] =
      at(anchor) < at(head) || (at(anchor) === at(head) && anchor.offset <= head.offset)
        ? [anchor, head]
        : [head, anchor];
    return { rows, start, end, first: at(start), last: at(end) };
  }

  caret() {
    return this.find(this.selection.head.id);
  }

  snapshot(): State {
    return structuredClone({ blocks: this.blocks, selection: this.selection });
  }

  /** Run one change. Typing that follows typing joins its undo group,
   *  anything else is a group of its own. */
  change(typing: boolean, run: () => void) {
    const before = this.snapshot();
    run();
    const after = this.snapshot();
    const last = this.undone[this.undone.length - 1];
    if (JSON.stringify(before.blocks) !== JSON.stringify(after.blocks)) {
      if (typing && this.typing && last) last.after = after;
      else this.undone.push({ before, after, typing });
      this.redone = [];
      this.editedSinceSplit = this.restoredSplit !== undefined;
    }
    this.typing = typing;
  }

  endTyping() {
    this.typing = false;
  }

  undo() {
    this.endTyping();
    const step = popChange(this.undone);
    if (!step) return;
    if (step.rule === 'typed' && this.redone[this.redone.length - 1]?.rule !== 'change') this.undidTypedLate = true;
    const beforeSplit = this.restoredSplit !== undefined && this.undone.length < this.restoredSplit;
    if (step.typing && beforeSplit && this.editedSinceSplit) this.undidSplitRedone = true;
    if (step.splitsItem) [this.restoredSplit, this.editedSinceSplit] = [this.undone.length, false];
    this.restore(step.before);
    this.redone.push(step);
  }

  redo() {
    this.endTyping();
    const step = popChange(this.redone);
    if (!step) return;
    this.restore(step.after);
    this.undone.push(step);
  }

  restore(state: State) {
    ({ blocks: this.blocks, selection: this.selection } = structuredClone(state));
    const readsAsHeading = (row: Row) => row.block.kind === 'paragraph' && /^#{1,6}( |$)/.test(row.block.text);
    if (this.rows().some(readsAsHeading)) this.escapedHeading = true;
  }

  select(selection: Selection) {
    this.endTyping();
    this.selection = selection;
  }

  /** An arrow key: a range collapses to the end it points at, a caret
   *  moves one character and over the edge into the next block. */
  arrow(forward: boolean) {
    this.endTyping();
    if (this.hasRange()) {
      const { start, end } = this.ordered();
      const to = forward ? end : start;
      this.selection = this.caretAt(to.id, to.offset);
      return;
    }
    const { rows, at, row } = this.caret();
    const { offset } = this.selection.head;
    const text = row.block.text;
    if (forward && offset < text.length) this.selection = this.caretAt(row.block.id, nextBoundary(text, offset));
    else if (!forward && offset > 0) this.selection = this.caretAt(row.block.id, previousBoundary(text, offset));
    else if (forward && rows[at + 1]) this.selection = this.caretAt(rows[at + 1].block.id, 0);
    else if (!forward && rows[at - 1]) {
      const previous = rows[at - 1].block;
      this.selection = this.caretAt(previous.id, previous.text.length);
    }
  }

  type(text: string) {
    const across = this.selection.anchor.id !== this.selection.head.id;
    if (across) this.deleteSelection();
    const { row } = this.caret();
    const { anchor, head } = this.selection;
    const [from, to] = [anchor.offset, head.offset].sort((a, b) => a - b);
    const startsWord = (from === 0 || isSpace(row.block.text[from - 1])) && !isSpace(text[0]);
    if (startsWord) this.endTyping();
    this.change(true, () => {
      row.block.text = row.block.text.slice(0, from) + text + row.block.text.slice(to);
      this.selection = this.caretAt(row.block.id, from + text.length);
    });
    if (text.endsWith(' ')) this.inputRule();
  }

  /** Markdown typed at the start of a paragraph changes the block. */
  inputRule() {
    const { row } = this.caret();
    const block = row.block;
    const typed = block.text.slice(0, this.selection.head.offset);
    if (block.kind !== 'paragraph') return;
    const heading = /^(#{1,6}) $/.exec(typed);
    const bullet = /^[-*+] $/.test(typed);
    if (!heading && !bullet) return;
    this.change(false, () => {
      block.text = block.text.slice(typed.length);
      this.turnInto(row, heading ? 'heading' : 'list_item');
      if (heading) block.level = heading[1].length;
    });
    const [marker, rule] = this.undone.slice(-2);
    [marker.rule, rule.rule] = ['typed', 'change'];
  }

  backspace() {
    if (this.hasRange()) return this.deleteSelection();
    const { row } = this.caret();
    const { offset } = this.selection.head;
    if (offset > 0) {
      return this.change(true, () => {
        const from = previousBoundary(row.block.text, offset);
        row.block.text = row.block.text.slice(0, from) + row.block.text.slice(offset);
        this.selection = this.caretAt(row.block.id, from);
      });
    }
    this.change(false, () => this.backspaceAtStart());
  }

  backspaceAtStart() {
    const { rows, at, row } = this.caret();
    const block = row.block;
    if (block.kind === 'heading') return this.turnInto(row, 'paragraph');
    if (block.kind === 'list_item') {
      return row.parent?.kind === 'list_item' ? this.outdentRow(row) : this.turnInto(row, 'paragraph');
    }
    const previous = rows[at - 1];
    if (!previous) {
      // An empty block that opens the document goes.
      const next = rows[at + 1];
      if (block.text === '' && block.children.length === 0 && next) {
        row.siblings.splice(row.index, 1);
        this.selection = this.caretAt(next.block.id, 0);
      }
      return;
    }
    const seam = previous.block.text.length;
    previous.block.text += block.text;
    this.removeKeepingChildren(row);
    this.selection = this.caretAt(previous.block.id, seam);
  }

  delete() {
    if (this.hasRange()) return this.deleteSelection();
    const { row } = this.caret();
    const { offset } = this.selection.head;
    if (offset < row.block.text.length) {
      return this.change(true, () => {
        const to = nextBoundary(row.block.text, offset);
        row.block.text = row.block.text.slice(0, offset) + row.block.text.slice(to);
      });
    }
    this.change(false, () => {
      const { rows, at } = this.caret();
      const next = rows[at + 1];
      if (!next) return;
      this.removeKeepingChildren(next);
      row.block.text += next.block.text;
    });
  }

  /** Whether deleting the selection takes the whole document: no text
   *  lies outside it, and the blocks in front of it hold it. */
  takesAll() {
    const { rows, start, end, first, last } = this.ordered();
    const ancestors: Block[] = [];
    for (let row: Row | undefined = rows[first]; row; row = rows.find((other) => other.block === row!.parent)) {
      ancestors.push(row.block);
    }
    const covered = rows.slice(0, first).every((row) => ancestors.includes(row.block) && row.block.text === '');
    return covered && last === rows.length - 1 && start.offset === 0 && end.offset >= rows[last].block.text.length;
  }

  deleteSelection() {
    if (!this.hasRange()) return;
    this.change(false, () => {
      const { rows, start, end, first, last } = this.ordered();
      const oneBlock = first === last;
      const whole = this.takesAll();
      const inBuffer = () => {
        const block = rows[first].block;
        block.text = block.text.slice(0, start.offset) + block.text.slice(end.offset);
        this.selection = this.caretAt(block.id, start.offset);
      };
      if (oneBlock && (this.blocks.length > 1 || this.blocks[0].kind === 'paragraph')) return inBuffer();
      if (oneBlock && (!whole || rows[last].block.text === '')) return inBuffer();
      if (whole) {
        const paragraph = this.newBlock('paragraph', '');
        this.blocks = [paragraph];
        this.selection = this.caretAt(paragraph.id, 0);
        return;
      }
      const home = rows[first];
      const gone = rows.slice(first + 1, last + 1).map((row) => row.block);
      const orphans = rows.slice(last + 1).filter((row) => row.parent && gone.includes(row.parent));
      orphans.forEach((orphan, offset) => this.move(orphan.block.id, home.parent, home.index + 1 + offset));
      for (const block of gone.reverse()) {
        const found = this.rows().find((row) => row.block === block);
        if (found) found.siblings.splice(found.index, 1);
      }
      home.block.text = home.block.text.slice(0, start.offset) + rows[last].block.text.slice(end.offset);
      this.selection = this.caretAt(home.block.id, start.offset);
    });
  }

  enter() {
    if (this.hasRange()) this.deleteSelection();
    let splits = false;
    this.change(false, () => {
      const { row } = this.caret();
      const block = row.block;
      const { offset } = this.selection.head;
      if (block.text === '' && block.children.length === 0 && block.kind === 'list_item') {
        return row.parent?.kind === 'list_item' ? this.outdentRow(row) : this.turnInto(row, 'paragraph');
      }
      const [head, tail] = [block.text.slice(0, offset), block.text.slice(offset)];
      const kind = block.kind === 'list_item' ? 'list_item' : 'paragraph';
      if (block.children.length === 0 || block.kind !== 'list_item') {
        block.text = head;
        const next = this.newBlock(kind, tail);
        row.siblings.splice(row.index + 1, 0, next);
        this.selection = this.caretAt(next.id, 0);
      } else if (tail === '') {
        // Behind an item with children, the new item is the first child.
        const next = this.newBlock(kind, '');
        block.children.unshift(next);
        this.selection = this.caretAt(next.id, 0);
      } else {
        // The children stay with the second half.
        row.siblings.splice(row.index, 0, this.newBlock(kind, head));
        block.text = tail;
        this.selection = this.caretAt(block.id, 0);
        splits = true;
      }
    });
    if (splits) this.undone[this.undone.length - 1].splitsItem = true;
  }

  /** The outermost blocks of the selection, when they are siblings. */
  selectedRoots() {
    const { rows, first, last } = this.ordered();
    const range = rows.slice(first, last + 1);
    const roots = range.filter((row) => !range.some((other) => other.block === row.parent));
    return roots.every((row) => row.parent === roots[0].parent) ? roots : [];
  }

  indent() {
    this.change(false, () => {
      const roots = this.selectedRoots();
      const first = roots[0];
      const previous = first && first.siblings[first.index - 1];
      if (!previous || previous.kind !== 'list_item') return;
      for (const root of roots) this.move(root.block.id, previous, previous.children.length);
    });
  }

  outdent() {
    this.change(false, () => {
      const selection = this.selection;
      const roots = this.selectedRoots();
      const last = roots[roots.length - 1];
      if (!last?.parent) return;
      const parent = this.find(last.parent.id).row;
      this.outdentRow(last);
      for (const root of roots.slice(0, -1).reverse()) {
        this.move(root.block.id, parent.parent, parent.index + 1);
      }
      this.selection = selection;
    });
  }

  /** Move an item out of its parent, to right behind it. The siblings
   *  below come along as its children. */
  outdentRow(row: Row) {
    const parent = this.find(row.parent!.id).row;
    const below = row.siblings.splice(row.index + 1);
    row.block.children.push(...below);
    this.move(row.block.id, parent.parent, parent.index + 1);
    this.selection = this.caretAt(row.block.id, 0);
  }

  /** The view's text: a line per block, a heading with its prefix. */
  text() {
    return this.rows()
      .map((row) => prefix(row.block) + row.block.text)
      .join('\n');
  }

  /** A place in the view's text. */
  place(pos: Pos) {
    let at = 0;
    for (const { block } of this.rows()) {
      if (block.id === pos.id) return at + prefix(block).length + pos.offset;
      at += prefix(block).length + block.text.length + 1;
    }
    throw new Error(`the model has no block ${pos.id}`);
  }

  /** What the view draws for each line. */
  lines() {
    return this.rows().map(({ block, depth }) => ({
      kind: block.kind,
      depth,
      level: block.kind === 'heading' ? block.level : undefined
    }));
  }
}

/** The last step that changes the blocks. Undo passes over and drops a
 *  group that took them back to where it started. */
function popChange(steps: Step[]) {
  let step = steps.pop();
  while (step && JSON.stringify(step.before.blocks) === JSON.stringify(step.after.blocks)) step = steps.pop();
  return step;
}

/** A document of the model as Markdown, to open the editor on. */
export function markdown(blocks: Shape[]) {
  const item = (block: Shape, depth: number): string[] => [
    `${'  '.repeat(depth)}- ${block.text}`,
    ...block.children.flatMap((child) => item(child, depth + 1))
  ];
  return blocks
    .map((block, index) => {
      const line = block.kind === 'list_item' ? item(block, 0).join('\n') : prefix(block) + block.text;
      if (index === 0) return line;
      // Items next to each other make one tight list.
      return (block.kind === 'list_item' && blocks[index - 1].kind === 'list_item' ? '\n' : '\n\n') + line;
    })
    .join('');
}
