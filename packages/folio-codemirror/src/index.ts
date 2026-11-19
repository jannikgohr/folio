/**
 * Folio in CodeMirror 6.
 *
 * The core, compiled to Wasm as `folio-web`, owns the document and decides
 * every edit. CodeMirror shows the core's projection of the document as
 * text, takes input, moves the caret and applies what the core answers.
 * Nothing here changes the document on its own.
 */
import {
  Annotation,
  EditorState,
  Prec,
  type Extension,
  type Range,
  type TransactionSpec
} from '@codemirror/state';
import {
  Decoration,
  type DecorationSet,
  EditorView,
  ViewPlugin,
  type ViewUpdate,
  WidgetType,
  keymap
} from '@codemirror/view';

export interface CoreChange {
  from: number;
  to: number;
  insert: string;
}

/** Apply the changes in order, then select `anchor..head`. */
export interface CoreUpdate {
  changes: CoreChange[];
  anchor: number;
  head: number;
}

export interface CoreBlock {
  from: number;
  to: number;
  kind: string;
  depth: number;
  quotes: number;
  level?: number;
  number?: number;
  checked?: boolean;
  active: boolean;
}

export interface CoreDecoration {
  from: number;
  to: number;
  look: 'hidden' | 'replaced' | 'marker' | 'mark' | 'atom';
  value?: string;
}

export interface CoreView {
  blocks: CoreBlock[];
  decorations: CoreDecoration[];
}

/** What this package calls on `FolioEditor` from `folio-web`. */
export interface FolioCore {
  text(): string;
  input(
    from: number,
    to: number,
    insert: string,
    anchor: number,
    head: number
  ): CoreUpdate;
  select(anchor: number, head: number): CoreUpdate;
  command(name: string): CoreUpdate;
  paste(markdown: string): CoreUpdate;
  toggleTask(at: number): CoreUpdate;
  copy(): string;
  view(from: number, to: number): CoreView;
  holds(text: string): boolean;
}

/** Marks a transaction that carries the core's answer, so it is not sent
 *  back to the core. */
const fromCore = Annotation.define<boolean>();

/** The transactions that bring a view to what the core answered. */
function specsFor(update: CoreUpdate): TransactionSpec[] {
  const specs: TransactionSpec[] = update.changes.map((changes, index) => ({
    changes,
    sequential: index > 0
  }));
  specs.push({
    selection: { anchor: update.anchor, head: update.head },
    sequential: specs.length > 0,
    scrollIntoView: true
  });
  specs[0] = { ...specs[0], annotations: fromCore.of(true) };
  return specs;
}

/** Show what the core answered to a call made outside a transaction: a
 *  command, a paste or an update from another replica. */
export function applyAnswer(view: EditorView, update: CoreUpdate) {
  view.dispatch(...specsFor(update));
}

/** Hands every change and selection of the user to the core and appends
 *  what the core answers to the same transaction. */
function handOver(core: FolioCore) {
  return EditorState.transactionFilter.of((tr) => {
    if (tr.annotation(fromCore) || (!tr.docChanged && !tr.selection)) {
      return tr;
    }
    const selection = tr.newSelection.main;
    let update: CoreUpdate;
    try {
      if (tr.docChanged) {
        // Several changes in one transaction go to the core as the one
        // stretch that covers them.
        let [fromA, toA, fromB, toB] = [Infinity, -Infinity, Infinity, -Infinity];
        tr.changes.iterChangedRanges((fa, ta, fb, tb) => {
          [fromA, toA] = [Math.min(fromA, fa), Math.max(toA, ta)];
          [fromB, toB] = [Math.min(fromB, fb), Math.max(toB, tb)];
        });
        const insert = tr.newDoc.sliceString(fromB, toB);
        update = core.input(fromA, toA, insert, selection.anchor, selection.head);
      } else {
        update = core.select(selection.anchor, selection.head);
      }
    } catch (error) {
      console.error('[folio] the core refused a change; showing its text', error);
      return {
        changes: { from: 0, to: tr.startState.doc.length, insert: core.text() },
        annotations: fromCore.of(true)
      };
    }
    const specs: TransactionSpec[] = [tr];
    for (const changes of update.changes) {
      specs.push({ changes, sequential: true });
    }
    // Leave the selection alone when the core agrees with it, so a running
    // composition keeps its place.
    const moved =
      update.changes.length > 0 ||
      update.anchor !== selection.anchor ||
      update.head !== selection.head;
    if (moved) {
      specs.push({
        selection: { anchor: update.anchor, head: update.head },
        sequential: true
      });
    }
    return specs;
  });
}

function run(core: FolioCore, name: string) {
  return (view: EditorView) => {
    applyAnswer(view, core.command(name));
    return true;
  };
}

/** Keys with a meaning are core commands. Plain typing and caret movement
 *  stay with CodeMirror. */
function keys(core: FolioCore) {
  return Prec.high(
    keymap.of([
      { key: 'Enter', run: run(core, 'enter') },
      { key: 'Backspace', run: run(core, 'backspace') },
      { key: 'Delete', run: run(core, 'delete') },
      { key: 'Tab', run: run(core, 'indent') },
      { key: 'Shift-Tab', run: run(core, 'outdent') },
      { key: 'Mod-z', run: run(core, 'undo') },
      { key: 'Mod-y', run: run(core, 'redo') },
      { key: 'Mod-Shift-z', run: run(core, 'redo') },
      { key: 'Mod-b', run: run(core, 'strong') },
      { key: 'Mod-i', run: run(core, 'em') },
      { key: 'Mod-e', run: run(core, 'code') }
    ])
  );
}

/** The clipboard carries Markdown, read and written by the core. */
function clipboard(core: FolioCore) {
  return EditorView.domEventHandlers({
    copy(event) {
      event.clipboardData?.setData('text/plain', core.copy());
      event.preventDefault();
      return true;
    },
    cut(event, view) {
      event.clipboardData?.setData('text/plain', core.copy());
      event.preventDefault();
      applyAnswer(view, core.command('backspace'));
      return true;
    },
    paste(event, view) {
      const text = event.clipboardData?.getData('text/plain');
      if (!text) return false;
      event.preventDefault();
      applyAnswer(view, core.paste(text));
      return true;
    }
  });
}

/** What stands for a stretch the core replaced: an atom's label or a
 *  character reference's character. */
class Replaced extends WidgetType {
  constructor(
    readonly text: string,
    readonly atom: boolean
  ) {
    super();
  }
  eq(other: Replaced) {
    return other.text === this.text && other.atom === this.atom;
  }
  toDOM() {
    const span = document.createElement('span');
    span.textContent = this.text;
    if (this.atom) span.className = 'cm-folio-atom';
    return span;
  }
}

/** The bullet or number in front of a list item. */
class Bullet extends WidgetType {
  constructor(readonly label: string) {
    super();
  }
  eq(other: Bullet) {
    return other.label === this.label;
  }
  toDOM() {
    const span = document.createElement('span');
    span.className = 'cm-folio-bullet';
    span.textContent = this.label;
    return span;
  }
}

/** The box of a task. A click ticks it through the core. */
class TaskBox extends WidgetType {
  constructor(
    readonly checked: boolean,
    readonly at: number,
    readonly core: FolioCore
  ) {
    super();
  }
  eq(other: TaskBox) {
    return other.checked === this.checked && other.at === this.at;
  }
  toDOM(view: EditorView) {
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.className = 'cm-folio-task';
    box.checked = this.checked;
    box.addEventListener('mousedown', (event) => {
      event.preventDefault();
      applyAnswer(view, this.core.toggleTask(this.at));
    });
    return box;
  }
  ignoreEvent() {
    return true;
  }
}

const hidden = Decoration.replace({});
const marker = Decoration.mark({ class: 'cm-folio-marker' });

function lineDecoration(block: CoreBlock) {
  const classes = ['cm-folio-block', `cm-folio-${block.kind}`];
  if (block.level) classes.push(`cm-folio-h${block.level}`);
  if (block.active) classes.push('cm-folio-active');
  return Decoration.line({
    class: classes.join(' '),
    attributes: {
      style: `--folio-depth: ${block.depth}; --folio-quotes: ${block.quotes}`
    }
  });
}

/** The decorations of the visible part of the document, from the core's
 *  view model. */
function decorations(core: FolioCore, view: EditorView): DecorationSet {
  const ranges: Range<Decoration>[] = [];
  const seen = new Set<number>();
  for (const { from, to } of view.visibleRanges) {
    const { blocks, decorations } = core.view(from, to);
    for (const block of blocks) {
      if (seen.has(block.from)) continue;
      seen.add(block.from);
      const line = lineDecoration(block);
      for (let at = block.from; at <= block.to; ) {
        const docLine = view.state.doc.lineAt(at);
        ranges.push(line.range(docLine.from));
        at = docLine.to + 1;
      }
      if (block.checked !== undefined) {
        const box = new TaskBox(block.checked, block.from, core);
        ranges.push(Decoration.widget({ widget: box, side: -1 }).range(block.from));
      } else if (block.kind === 'list_item') {
        const label = block.number === undefined ? '•' : `${block.number}.`;
        ranges.push(
          Decoration.widget({ widget: new Bullet(label), side: -1 }).range(block.from)
        );
      }
    }
    for (const decoration of decorations) {
      if (decoration.from < from - 1 && decoration.to < from) continue;
      switch (decoration.look) {
        case 'hidden':
          if (decoration.to > decoration.from) {
            ranges.push(hidden.range(decoration.from, decoration.to));
          }
          break;
        case 'replaced':
          ranges.push(
            Decoration.replace({
              widget: new Replaced(decoration.value ?? '', true)
            }).range(decoration.from, decoration.to)
          );
          break;
        case 'marker':
          ranges.push(marker.range(decoration.from, decoration.to));
          break;
        case 'mark':
        case 'atom':
          if (decoration.to > decoration.from) {
            ranges.push(
              Decoration.mark({
                class: `cm-folio-${decoration.look}-${decoration.value}`
              }).range(decoration.from, decoration.to)
            );
          }
          break;
      }
    }
  }
  return Decoration.set(ranges, true);
}

function looks(core: FolioCore) {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = decorations(core, view);
      }
      update(update: ViewUpdate) {
        if (update.docChanged || update.selectionSet || update.viewportChanged) {
          this.decorations = decorations(core, update.view);
        }
      }
    },
    { decorations: (plugin) => plugin.decorations }
  );
}

const theme = EditorView.baseTheme({
  '.cm-folio-marker': { opacity: '0.45' },
  '.cm-folio-mark-strong': { fontWeight: '700' },
  '.cm-folio-mark-em': { fontStyle: 'italic' },
  '.cm-folio-mark-strike': { textDecoration: 'line-through' },
  '.cm-folio-mark-code': {
    fontFamily: 'ui-monospace, monospace',
    fontSize: '0.9em'
  },
  '.cm-folio-mark-link, .cm-folio-atom': {
    color: 'var(--folio-link, #2563eb)',
    textDecoration: 'underline'
  },
  '.cm-folio-heading': { fontWeight: '700' },
  '.cm-folio-h1': { fontSize: '1.9em' },
  '.cm-folio-h2': { fontSize: '1.55em' },
  '.cm-folio-h3': { fontSize: '1.3em' },
  '.cm-folio-h4': { fontSize: '1.12em' },
  '.cm-folio-block': {
    paddingLeft: 'calc(var(--folio-depth) * 1.5em + var(--folio-quotes) * 1em)'
  },
  '.cm-folio-list_item': {
    paddingLeft: 'calc(var(--folio-depth) * 1.5em + var(--folio-quotes) * 1em + 1.5em)'
  },
  '.cm-folio-bullet, .cm-folio-task': {
    display: 'inline-block',
    width: '1.5em',
    marginLeft: '-1.5em',
    marginTop: '0',
    marginBottom: '0'
  },
  '.cm-folio-code_block': {
    fontFamily: 'ui-monospace, monospace',
    background: 'var(--folio-code-background, rgba(127, 127, 127, 0.1))'
  }
});

export interface FolioOptions {
  /** After every change, check that the view holds the core's text. For
   *  development and tests: it reads the whole document. */
  check?: boolean;
}

/** The extensions that make a CodeMirror editor show and edit `core`. */
export function folio(core: FolioCore, options: FolioOptions = {}): Extension {
  return [
    handOver(core),
    keys(core),
    clipboard(core),
    looks(core),
    EditorView.lineWrapping,
    theme,
    options.check
      ? EditorView.updateListener.of((update) => {
          if (update.docChanged && !core.holds(update.state.doc.toString())) {
            console.error('[folio] the view no longer holds the core text');
          }
        })
      : []
  ];
}

/** A CodeMirror state for `core`, with its text and these extensions. */
export function folioState(
  core: FolioCore,
  options: FolioOptions = {},
  extensions: Extension = []
): EditorState {
  return EditorState.create({
    doc: core.text(),
    extensions: [folio(core, options), extensions]
  });
}
