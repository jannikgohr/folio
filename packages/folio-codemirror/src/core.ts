/**
 * The core, compiled to Wasm as `folio-web`, and how its answers reach a
 * CodeMirror view. The core owns the document and decides every edit.
 * CodeMirror shows the core's projection of the document as text, takes
 * input, moves the caret and applies what the core answers. Nothing here
 * changes the document on its own.
 */
import { Annotation, EditorState, StateEffect, type TransactionSpec } from '@codemirror/state';
import type { EditorView, ViewUpdate } from '@codemirror/view';
import type { CheckFinding, CheckSegment, FoundDiagnostic, LinkKind } from './host';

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
  /** The info string of a code block, which starts with its language. */
  info?: string;
  /** Where a table cell is in its table: row 0 is the head. */
  row?: number;
  column?: number;
  /** The alignment of a cell's column. */
  align?: 'l' | 'c' | 'r' | '-';
  active: boolean;
  /** How many quote markers, `>`, each of its lines shows: one for each
   *  of `quoted` while it has the caret. */
  markers: number;
  /** The callout the block is in: a quote whose first line starts with
   *  `[!type]`. */
  callout?: CoreCallout;
  /** The quotes that hold the block, outermost first. */
  quoted?: CoreQuote[];
}

/** A quote that holds a block, and where in the quote the block is. */
export interface CoreQuote {
  /** How many list items hold the quote. */
  depth: number;
  /** The quote is a callout. */
  callout: boolean;
  first: boolean;
  last: boolean;
}

/** A place a dragged block can go, as a block there would stand. */
export interface CoreDropPlace {
  depth: number;
  /** Only `depth` and `callout` of each quote count. */
  quoted?: CoreQuote[];
  /** A drop there moves the block. It does not where the block is
   *  already. */
  moves: boolean;
}

export interface CoreCallout {
  /** The type, in lower case. */
  kind: string;
  tone: 'info' | 'accent' | 'success' | 'warning' | 'danger' | 'neutral';
  /** The block is the callout's first, whose first line is the title. */
  first: boolean;
  last: boolean;
  /** How many list items and quotes hold the callout's quote, counting
   *  the quote itself. */
  depth: number;
  quotes: number;
}

export interface CoreDecoration {
  from: number;
  to: number;
  look:
    | 'hidden'
    | 'replaced'
    | 'marker'
    | 'span'
    | 'mark'
    | 'atom'
    | 'icon'
    | 'title'
    | 'default-title'
    | 'diagnostic';
  /** The replacement text, the mark's name for `span` and `mark`, the
   *  atom's kind, a finding's kind, a callout's
   *  icon by its Lucide name or the title a callout without one shows. */
  value?: string;
  /** An atom's attributes, such as an image's `src` or a formula's
   *  `source`. */
  attrs?: Record<string, string>;
}

export interface CoreView {
  blocks: CoreBlock[];
  decorations: CoreDecoration[];
}

/** A block drawn as a picture or a grid instead of as lines. */
export interface CoreWidget {
  from: number;
  to: number;
  kind: 'math' | 'diagram' | 'table';
  active: boolean;
  /** The callout it is in. */
  callout?: CoreCallout;
  /** How many list items hold it. */
  depth: number;
  /** The quotes that hold it, outermost first. */
  quoted?: CoreQuote[];
}

/** A heading, for an outline. */
export interface CoreHeading {
  level: number;
  /** The text as it reads, without Markdown, with an atom as the text it
   *  shows, such as a wikilink's title. */
  text: string;
  /** Where its line starts in the view's text. */
  from: number;
}

/** The trigger of a menu at the caret, and the stretch a picked item
 *  replaces. */
export interface CoreTrigger {
  kind: 'wikilink' | 'mention' | 'slash';
  query: string;
  from: number;
  to: number;
}

export interface CoreRange {
  from: number;
  to: number;
}

export interface CoreFindOptions {
  caseSensitive?: boolean;
  wholeWord?: boolean;
  regex?: boolean;
  preserveCase?: boolean;
}

/** The segments of one check, see `checks.ts`. */
export interface CoreCheckRun {
  run: number;
  segments: CheckSegment[];
}

/** What this package calls on `FolioEditor` from `folio-web`. */
export interface FolioCore {
  text(): string;
  input(from: number, to: number, insert: string, anchor: number, head: number): CoreUpdate;
  select(anchor: number, head: number): CoreUpdate;
  command(name: string): CoreUpdate;
  paste(markdown: string): CoreUpdate;
  toggleTask(at: number): CoreUpdate;
  setCodeInfo(at: number, info: string): CoreUpdate;
  copy(): string;
  selection(): { anchor: number; head: number };
  view(from: number, to: number): CoreView;
  widgets(): CoreWidget[];
  headings(): CoreHeading[];
  holds(text: string): boolean;
  trigger(): CoreTrigger | undefined;
  slashItems(query: string): string[];
  commitTrigger(markdown: string): CoreUpdate;
  commitSlash(label: string): CoreUpdate;
  dismissTrigger(): void;
  toolbar(): { mark: string; label: string; active: boolean }[];
  tools(): Record<string, { enabled: boolean; active: boolean }>;
  runTool(name: string): CoreUpdate;
  run(name: string): CoreUpdate;
  linkHref(): string | undefined;
  setLink(href: string | undefined): CoreUpdate;
  find(query: string, options: CoreFindOptions): CoreRange[];
  selectMatch(query: string, options: CoreFindOptions, index: number): CoreUpdate;
  replaceMatch(query: string, replacement: string, options: CoreFindOptions, index: number): CoreUpdate;
  replaceAll(query: string, replacement: string, options: CoreFindOptions): CoreUpdate;
  handle(at: number): CoreRange | undefined;
  canMoveBlock(at: number, target: number, after: boolean): boolean;
  moveBlock(at: number, target: number, after: boolean): CoreUpdate;
  dropPlaces(at: number, target: number, after: boolean): CoreDropPlace[];
  moveBlockInto(at: number, target: number, after: boolean, place: number): CoreUpdate;
  selectBlock(at: number): CoreUpdate;
  addBelow(at: number): CoreUpdate;
  insertImage(src: string, alt: string): CoreUpdate;
  insertLink(href: string, text: string): CoreUpdate;
  presence(): Uint8Array | undefined;
  remoteSelection(bytes: Uint8Array): { anchor: number; head: number } | undefined;
  tableActions(axis: 'row' | 'column'): { action: string; label: string }[];
  tableRun(action: string): CoreUpdate;
  moveText(from: number, to: number, target: number): CoreUpdate;
  readOnly(): boolean;
  setReadOnly(on: boolean): void;
  configure(features: FolioFeatures): void;
  version(): number;
  checkSegments(): CoreCheckRun;
  setDiagnostics(run: number, findings: CheckFinding[], done: boolean): boolean;
  forgetChecked(): void;
  diagnosticAt(at: number): FoundDiagnostic | undefined;
  applyFix(from: number, to: number, replacement: string): CoreUpdate;
}

/** The host switched features, or the findings of its checkers changed.
 *  Unlike `redraw`, which code highlighting sends later and which may come
 *  after the core is freed, it is sent right away, so the widgets field
 *  may ask the core for it. */
export const reconfigured = StateEffect.define<null>();

/** The update turned read-only on or off. */
export function switched(update: ViewUpdate) {
  return update.state.readOnly !== update.startState.readOnly;
}


/** Features a host switches, at the start through `FolioOptions` and
 *  later through `configure`. Each is on unless set, but `spellcheck`,
 *  `openLinksOnClick` and `diagramExternal`. None of them change the note or its Markdown. */
export interface FolioFeatures {
  /** Draw formulas and offer the math block. Off, a formula shows its
   *  source. */
  math?: boolean;
  /** Draw Mermaid code blocks and offer the diagram. Off, they are code. */
  mermaid?: boolean;
  /** An opening bracket brings its closing one. */
  autoPair?: boolean;
  /** A quote that starts with `[!type]` is a callout. Off, it is a quote. */
  callouts?: boolean;
  /** The browser checks the spelling of prose, for a host without
   *  checkers of its own. */
  spellcheck?: boolean;
  /** A plain click opens a link or a wikilink drawn as one, as Ctrl or
   *  Cmd and a click always does. A function decides per link, asked on
   *  the press. See `links.ts`. */
  openLinksOnClick?: boolean | ((address: string, kind: LinkKind) => boolean);
  /** Diagrams draw their links and images. Off, since a shared note's
   *  diagram could then lead the user away or load from any host. */
  diagramExternal?: boolean;
}

/** Marks a transaction that carries the core's answer, so it is not sent
 *  back to the core. */
export const fromCore = Annotation.define<boolean>();

/** The transactions that bring a view to what the core answered. */
function specsFor(update: CoreUpdate, scroll: boolean): TransactionSpec[] {
  const specs: TransactionSpec[] = update.changes.map((changes, index) => ({
    changes,
    sequential: index > 0
  }));
  specs.push({
    selection: { anchor: update.anchor, head: update.head },
    sequential: specs.length > 0,
    scrollIntoView: scroll
  });
  specs[0] = { ...specs[0], annotations: fromCore.of(true) };
  return specs;
}

/** Show what the core answered to a call made outside a transaction: a
 *  command, a paste or an update from another replica. An update from
 *  another replica should not `scroll` to the caret. */
export function applyAnswer(view: EditorView, update: CoreUpdate, scroll = true) {
  view.dispatch(...specsFor(update, scroll));
}

/** Hands every change and selection of the user to the core and appends
 *  what the core answers to the same transaction. */
export function handOver(core: FolioCore) {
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
