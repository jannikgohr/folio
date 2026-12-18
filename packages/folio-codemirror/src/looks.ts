/**
 * What the document looks like: the core's view model turned into
 * CodeMirror decorations. Lines and marks come from a view plugin for the
 * visible part. Blocks drawn as pictures come from a state field, since
 * CodeMirror takes block decorations only from there.
 */
import { Facet, type Range, StateEffect, type Text } from '@codemirror/state';
import {
  Decoration,
  type DecorationSet,
  EditorView,
  type LayerMarker,
  layer,
  ViewPlugin,
  type ViewUpdate,
  WidgetType
} from '@codemirror/view';
import {
  applyAnswer,
  type CoreBlock,
  type CoreCallout,
  type CoreDecoration,
  type CoreQuote,
  type CoreWidget,
  type FolioCore,
  switched
} from './core';
import type { Drawn, FolioHost, LinkLook, LookedLink } from './host';
import { icon } from './icons';

/** Draw again, after something the decorations depend on arrived, such as
 *  a language for highlighting. */
export const redraw = StateEffect.define<null>();

function requestRedraw(view: EditorView) {
  queueMicrotask(() => view.dispatch({ effects: redraw.of(null) }));
}

/** What the host's `linkLook` is asked about a decoration: a link by its
 *  text, a wikilink or a mention. `text` reads the text at a range. */
function linkOf(decoration: CoreDecoration, text: (from: number, to: number) => string): LookedLink | undefined {
  const attrs = decoration.attrs ?? {};
  if (decoration.look === 'mark' && decoration.value === 'link' && attrs.href !== undefined) {
    return { kind: 'link', address: attrs.href, label: text(decoration.from, decoration.to) };
  }
  if (decoration.look !== 'atom') return undefined;
  if (decoration.value === 'wikilink' && attrs.target !== undefined) {
    return { kind: 'wikilink', address: attrs.target, label: attrs.label ?? attrs.target };
  }
  if (decoration.value === 'mention' && attrs.user !== undefined) {
    return { kind: 'mention', address: attrs.user, label: `@${attrs.user}` };
  }
  return undefined;
}

/** Asks the host how links look, once for each link in one draw. */
export function linkLooks(host: Required<FolioHost>) {
  const answers = new Map<string, LinkLook | undefined>();
  return (decoration: CoreDecoration, text: (from: number, to: number) => string) => {
    const link = linkOf(decoration, text);
    if (!link) return undefined;
    const key = JSON.stringify([link.kind, link.address, link.label]);
    if (!answers.has(key)) answers.set(key, host.linkLook(link));
    return answers.get(key);
  };
}

/** The attributes of a link's look, its title among them. */
function lookAttributes(look: LinkLook) {
  return look.title === undefined ? { ...look.attributes } : { ...look.attributes, title: look.title };
}

export function styleLink(element: HTMLElement, look: LinkLook | undefined) {
  if (!look) return;
  if (look.class) element.classList.add(...look.class.split(/\s+/).filter(Boolean));
  for (const [name, value] of Object.entries(lookAttributes(look))) element.setAttribute(name, value);
}

/** A copy of what the host draws after a link. */
export function drawnAfter(after: HTMLElement) {
  const element = after.cloneNode(true) as HTMLElement;
  element.setAttribute('contenteditable', 'false');
  return element;
}

function sameLook(a: LinkLook | undefined, b: LinkLook | undefined) {
  if (!a || !b) return a === b;
  const after = a.after && b.after ? a.after.isEqualNode(b.after) : a.after === b.after;
  return after && a.class === b.class && JSON.stringify(lookAttributes(a)) === JSON.stringify(lookAttributes(b));
}

class After extends WidgetType {
  constructor(readonly element: HTMLElement) {
    super();
  }
  eq(other: After) {
    return other.element.isEqualNode(this.element);
  }
  toDOM() {
    return drawnAfter(this.element);
  }
}

/** What stands for a stretch the core replaced: an atom's label or a
 *  character reference's character. */
class Replaced extends WidgetType {
  constructor(
    readonly text: string,
    readonly atom: boolean,
    readonly look?: LinkLook
  ) {
    super();
  }
  eq(other: Replaced) {
    return other.text === this.text && other.atom === this.atom && sameLook(other.look, this.look);
  }
  toDOM() {
    const span = document.createElement('span');
    span.textContent = this.text;
    if (this.atom) span.className = 'cm-folio-atom';
    styleLink(span, this.look);
    return span;
  }
  /** A press on an atom reaches the editor, which may follow it as a
   *  link. */
  ignoreEvent(event: Event) {
    return !(this.atom && event.type === 'mousedown');
  }
}

/** The picture being dragged, with the editor it is in. Its range means
 *  something only in that editor, and only for the drag that carries its
 *  token as data of `pictureType`. */
export let draggedPicture: { view: EditorView; from: number; to: number; token: string } | undefined;

export const pictureType = 'application/x-folio-picture';

export function dropPicture() {
  draggedPicture = undefined;
}

/** A picture, or a placeholder while its URL is on its way. */
export function drawPicture(url: string | undefined, alt: string): HTMLElement {
  if (url === undefined) {
    const loading = document.createElement('span');
    loading.className = 'cm-folio-image-loading';
    loading.setAttribute('role', 'img');
    loading.setAttribute('aria-label', alt);
    return loading;
  }
  const image = document.createElement('img');
  image.className = 'cm-folio-image';
  image.src = url;
  image.alt = alt;
  return image;
}

/** The picture of an image, away from the caret. It can be dragged to
 *  another place. `length` is how long its source is in the text. */
export class Picture extends WidgetType {
  constructor(
    /** Nothing while the URL is on its way. */
    readonly url: string | undefined,
    readonly alt: string,
    readonly length: number
  ) {
    super();
  }
  eq(other: Picture) {
    return other.url === this.url && other.alt === this.alt && other.length === this.length;
  }
  toDOM(view: EditorView) {
    const image = drawPicture(this.url, this.alt);
    image.draggable = true;
    image.addEventListener('dragstart', (event) => {
      const from = view.posAtDOM(image);
      const token = Math.random().toString(36).slice(2);
      draggedPicture = { view, from, to: from + this.length, token };
      event.dataTransfer?.setData(pictureType, token);
      event.dataTransfer?.setData('text/plain', '');
    });
    // The image may be gone from the editor by now, so it ends the drag
    // itself.
    image.addEventListener('dragend', () => {
      if (draggedPicture?.view === view) dropPicture();
    });
    // A click puts the caret behind the image, which shows its source.
    image.addEventListener('click', (event) => clickAt(view, event, view.posAtDOM(image) + this.length));
    return image;
  }
  /** The picture takes its own presses, so the browser can drag it. */
  ignoreEvent(event: Event) {
    return event.type === 'mousedown' || event.type === 'dragstart' || event.type === 'click';
  }
}

/** A formula, in a line or as a block. A block shows under its source
 *  while the caret is in it. */
export class Formula extends WidgetType {
  constructor(
    readonly source: string,
    readonly display: boolean,
    readonly host: Required<FolioHost>,
    readonly preview = false,
    readonly callout?: CoreCallout,
    readonly quoted?: Quoted
  ) {
    super();
  }
  eq(other: Formula) {
    return (
      other.source === this.source &&
      other.display === this.display &&
      other.preview === this.preview &&
      sameCallout(other.callout, this.callout) &&
      sameQuoted(other.quoted, this.quoted)
    );
  }
  toDOM(view: EditorView) {
    const element = document.createElement(this.display ? 'div' : 'span');
    element.className = this.display ? 'cm-folio-math-block' : 'cm-folio-formula';
    uncheck(element);
    if (this.preview) element.classList.add('cm-folio-preview');
    if (this.source.trim()) void this.host.renderMath(this.source, this.display, element);
    else element.textContent = this.display ? 'Empty formula' : '';
    if (this.display && !this.preview) enter(view, element);
    paintCallout(element, this.callout);
    paintQuoted(element, this.quoted);
    if (this.display) return element;
    // LanguageTool reads nothing in place of the skipped formula, and a
    // sentence that ends in one then reads as "a line: ." to it.
    const stand = document.createElement('span');
    stand.className = 'cm-folio-stand-in';
    stand.ariaHidden = 'true';
    stand.textContent = '\uFFFC';
    const wrap = document.createElement('span');
    wrap.append(element, stand);
    return wrap;
  }
  get estimatedHeight() {
    return this.display ? 48 : -1;
  }
  ignoreEvent() {
    return this.display;
  }
}

const drawn = new WeakMap<HTMLElement, Promise<Drawn>>();

/** The `diagramExternal` feature. */
export const diagramExternal = Facet.define<boolean, boolean>({ combine: (values) => values.some(Boolean) });

/** A Mermaid diagram. It shows under its source while the caret is in
 *  it. */
export class Diagram extends WidgetType {
  constructor(
    readonly source: string,
    readonly host: Required<FolioHost>,
    readonly external: boolean,
    readonly preview = false,
    readonly callout?: CoreCallout,
    readonly quoted?: Quoted
  ) {
    super();
  }
  eq(other: Diagram) {
    return (
      other.source === this.source &&
      other.external === this.external &&
      other.preview === this.preview &&
      sameCallout(other.callout, this.callout) &&
      sameQuoted(other.quoted, this.quoted)
    );
  }
  toDOM(view: EditorView) {
    const element = document.createElement('div');
    element.className = 'cm-folio-diagram';
    uncheck(element);
    if (this.preview) element.classList.add('cm-folio-preview');
    if (this.source.trim()) drawn.set(element, Promise.resolve(this.host.renderDiagram(this.source, element, this.external)));
    else element.textContent = 'Empty diagram';
    if (!this.preview) enter(view, element);
    paintCallout(element, this.callout);
    paintQuoted(element, this.quoted);
    return element;
  }
  destroy(dom: HTMLElement) {
    void drawn.get(dom)?.then((stop) => stop?.());
  }
  get estimatedHeight() {
    return 160;
  }
  ignoreEvent() {
    return true;
  }
}

/** A click on a picture that stands for a block puts the caret into the
 *  block, which shows its source then. */
function enter(view: EditorView, element: HTMLElement) {
  element.addEventListener('mousedown', (event) => {
    event.preventDefault();
    clickAt(view, event, view.posAtDOM(element));
  });
}

/** Put the caret at `at`, or with Shift move only the head there. */
function clickAt(view: EditorView, event: MouseEvent, at: number) {
  const anchor = event.shiftKey ? view.state.selection.main.anchor : at;
  view.dispatch({ selection: { anchor, head: at } });
  view.focus();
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
    // LanguageTool would read "1." and the item as "1.First".
    span.className = `cm-folio-bullet ${skipped}`;
    span.textContent = this.label;
    return span;
  }
}

/** The box of a task. A click ticks it through the core. */
class TaskBox extends WidgetType {
  constructor(
    readonly checked: boolean,
    readonly at: number,
    readonly core: FolioCore,
    readonly readOnly: boolean
  ) {
    super();
  }
  eq(other: TaskBox) {
    return other.checked === this.checked && other.at === this.at && other.readOnly === this.readOnly;
  }
  toDOM(view: EditorView) {
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.className = 'cm-folio-task';
    box.checked = this.checked;
    box.disabled = this.readOnly;
    box.addEventListener('mousedown', (event) => {
      event.preventDefault();
      if (!this.readOnly) applyAnswer(view, this.core.toggleTask(this.at), false);
    });
    return box;
  }
  ignoreEvent() {
    return true;
  }
}

/** Draw a block widget as part of the callout around it, or of none. */
export function paintCallout(element: HTMLElement, callout: CoreCallout | undefined) {
  element.classList.toggle('cm-folio-callout', callout !== undefined);
  element.classList.toggle('cm-folio-callout-first', callout?.first === true);
  element.classList.toggle('cm-folio-callout-last', callout?.last === true);
  if (callout) {
    element.dataset.callout = callout.kind;
    element.dataset.calloutTone = callout.tone;
  } else {
    delete element.dataset.callout;
    delete element.dataset.calloutTone;
  }
}

/** How far a block widget in a quote that draws a bar is indented, as
 *  CSS. */
export type Quoted = string;

/** What indents a widget: the quotes around it, unless the only one is
 *  the callout's, which keeps the widget at the box's edge. */
export function quotedOf(widget: CoreWidget): Quoted | undefined {
  const quoted = widget.quoted ?? [];
  return quoted.length > (widget.callout ? 1 : 0) ? indentCss(indentAt(widget.depth, quoted)) : undefined;
}

/** Indent a block widget past the bars of the quotes around it. */
export function paintQuoted(element: HTMLElement, quoted: Quoted | undefined) {
  element.classList.toggle('cm-folio-quoted', quoted !== undefined);
  if (quoted) element.style.setProperty('--folio-indent', quoted);
  else element.style.removeProperty('--folio-indent');
}

export function sameQuoted(a: Quoted | undefined, b: Quoted | undefined) {
  return a === b;
}

/** What stands in front of quote `level` of `quoted`, or with no level in
 *  front of the text inside them all: list items, plain quotes and
 *  callouts, each of which indents by its own amount. A block's text and
 *  the bars and boxes over it all count with this. */
export function indentAt(depth: number, quoted: CoreQuote[] = [], level = quoted.length) {
  const outer = quoted.slice(0, level);
  const callouts = outer.filter((quote) => quote.callout).length;
  return { depth: quoted[level]?.depth ?? depth, quotes: outer.length - callouts, callouts };
}

export function indentCss({ depth, quotes, callouts }: ReturnType<typeof indentAt>) {
  return `calc(${depth} * 1.5em + ${quotes} * ${quoteIndent} + ${callouts} * ${calloutIndent})`;
}

export function sameCallout(a: CoreCallout | undefined, b: CoreCallout | undefined) {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** Puts the caret behind the type of the callout `span` heads, which shows
 *  its marker. */
function editType(view: EditorView, span: HTMLElement, event: MouseEvent) {
  if (event.button !== 0) return;
  event.preventDefault();
  const line = view.state.doc.lineAt(view.posAtDOM(span));
  clickAt(view, event, line.from + line.text.indexOf(']', line.text.indexOf('[!')));
}

/** The icon that stands for a callout's `[!type]` away from the caret. */
class CalloutIcon extends WidgetType {
  constructor(readonly name: string) {
    super();
  }
  eq(other: CalloutIcon) {
    return other.name === this.name;
  }
  toDOM(view: EditorView) {
    const span = document.createElement('span');
    span.className = 'cm-folio-callout-icon';
    const svg = icon(this.name);
    if (svg) span.append(svg);
    span.addEventListener('mousedown', (event) => editType(view, span, event));
    return span;
  }
  ignoreEvent(event: Event) {
    return event.type === 'mousedown';
  }
}

/** The title a callout without one gets from its type, away from the
 *  caret. A click puts the caret behind the marker to write one. */
class CalloutTitle extends WidgetType {
  constructor(readonly title: string) {
    super();
  }
  eq(other: CalloutTitle) {
    return other.title === this.title;
  }
  toDOM(view: EditorView) {
    const span = document.createElement('span');
    span.className = 'cm-folio-callout-title cm-folio-callout-default-title';
    span.textContent = this.title;
    span.addEventListener('mousedown', (event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      clickAt(view, event, view.posAtDOM(span));
    });
    return span;
  }
  ignoreEvent(event: Event) {
    return event.type === 'mousedown';
  }
}

const calloutTitle = Decoration.mark({ class: 'cm-folio-callout-title' });

/** Marks whose text is code or a formula, which no spellchecker should
 *  check. */
export const unchecked = new Set(['cm-folio-mark-code', 'cm-folio-atom-math']);

/** LanguageTool reads a CodeMirror editor with its own parser, which
 *  ignores `spellcheck` and skips only `.cm-placeholder`. The theme undoes
 *  CodeMirror's placeholder look on the elements that carry it here.
 *  docs/languagetool.md has the rest. */
const skipped = 'cm-placeholder';

export function uncheck(element: HTMLElement) {
  element.classList.add(skipped);
  element.setAttribute('spellcheck', 'false');
}

/** Whether the browser's own spellcheck runs on prose. Code, math and
 *  markers, which show the address of a link, turn it off for themselves
 *  either way. */
export const spellchecked = Facet.define<boolean, boolean>({ combine: (values) => values.some(Boolean) });

export const spellcheck = EditorView.contentAttributes.compute(
  [spellchecked],
  (state): Record<string, string> => (state.facet(spellchecked) ? { spellcheck: 'true' } : {})
);

const hidden = Decoration.replace({});
const marker = Decoration.mark({ class: 'cm-folio-marker', attributes: { spellcheck: 'false' } });
const findings = new Map<string, Decoration>();

/** The underline of a finding of the host's checkers, by its kind. */
function finding(kind: string) {
  let decoration = findings.get(kind);
  if (!decoration) {
    decoration = Decoration.mark({
      class: `cm-folio-diagnostic cm-folio-diagnostic-${kind}`,
      attributes: { 'data-diagnostic-kind': kind }
    });
    findings.set(kind, decoration);
  }
  return decoration;
}
const codeSpan = Decoration.mark({ class: 'cm-folio-code-span' });

/** Puts `replacement` over `from..to`. A plugin may not replace a line
 *  break, which a soft break inside an atom puts there, so the text on the
 *  lines after the first is only hidden. */
function replace(view: EditorView, replacement: Decoration, from: number, to: number, ranges: Range<Decoration>[]) {
  const { doc } = view.state;
  let line = doc.lineAt(from);
  ranges.push(replacement.range(from, Math.min(to, line.to)));
  while (line.to < to) {
    line = doc.line(line.number + 1);
    const end = Math.min(to, line.to);
    if (end > line.from) ranges.push(hidden.range(line.from, end));
  }
}

/** The dollars around the source of a formula in a line, shown pale like
 *  other markers. Away from the caret a picture covers them. */
function mathMarkers(view: EditorView, from: number, to: number, ranges: Range<Decoration>[]) {
  const source = view.state.sliceDoc(from, to);
  const open = /^\$*/.exec(source)![0].length;
  const close = /\$*$/.exec(source)![0].length;
  if (open === 0 || close === 0 || open + close >= source.length) return;
  ranges.push(marker.range(from, from + open), marker.range(to - close, to));
}

/** Where the text of a code or math block lies: between its fences while
 *  it has the caret, else all of its lines. */
export function inner(doc: Text, block: { from: number; to: number; active: boolean }) {
  if (!block.active) return { from: block.from, to: block.to };
  const from = Math.min(doc.lineAt(block.from).to + 1, block.to);
  return { from, to: Math.max(from, doc.lineAt(block.to).from - 1) };
}

function lineDecoration(block: CoreBlock, edge: string) {
  const classes = ['cm-folio-block', `cm-folio-${block.kind}`];
  if (block.level) classes.push(`cm-folio-h${block.level}`);
  if (block.active) classes.push('cm-folio-active');
  if (edge) classes.push(edge);
  const attributes: Record<string, string> = {
    style: `--folio-indent: ${indentCss(indentAt(block.depth, block.quoted))}`
  };
  const { callout } = block;
  if (callout) {
    classes.push('cm-folio-callout');
    if (callout.first && edge.includes('cm-folio-first')) classes.push('cm-folio-callout-first');
    if (callout.last && edge.includes('cm-folio-last')) classes.push('cm-folio-callout-last');
    attributes['data-callout'] = callout.kind;
    attributes['data-callout-tone'] = callout.tone;
    attributes.style += `; --folio-callout-x: ${indentCss(indentAt(block.depth, block.quoted, callout.quotes - 1))}`;
  }
  if (block.kind === 'code_block' || block.kind === 'math') {
    if (edge.includes('cm-folio-first')) classes.push('cm-folio-box-top');
    if (edge.includes('cm-folio-last')) classes.push('cm-folio-box-bottom');
    classes.push(skipped);
    attributes.spellcheck = 'false';
  }
  return Decoration.line({ class: classes.join(' '), attributes });
}

/** The lines of a block, each with its line decoration. A block of
 *  several lines, such as code, marks its first and last. */
function lines(view: EditorView, block: CoreBlock, ranges: Range<Decoration>[]) {
  const first = view.state.doc.lineAt(block.from);
  const last = view.state.doc.lineAt(block.to);
  for (let number = first.number; number <= last.number; number++) {
    const edge = [number === first.number && 'cm-folio-first', number === last.number && 'cm-folio-last']
      .filter(Boolean)
      .join(' ');
    ranges.push(lineDecoration(block, edge).range(view.state.doc.line(number).from));
  }
}

/** Makes the buttons in the corner of a code block, by its language. */
export type CodeTools = (language: string, readOnly: boolean) => WidgetType;

function highlight(
  view: EditorView,
  block: CoreBlock,
  host: Required<FolioHost>,
  ranges: Range<Decoration>[]
) {
  if (block.kind !== 'code_block' || !block.info) return;
  const { from, to } = inner(view.state.doc, block);
  const code = view.state.doc.sliceString(from, to);
  const spans = host.highlight(block.info, code, () => requestRedraw(view));
  for (const span of spans ?? []) {
    if (span.to > span.from && span.to <= code.length) {
      ranges.push(Decoration.mark({ class: span.className }).range(from + span.from, from + span.to));
    }
  }
}

/** What stands for an atom away from the caret. */
function atomWidget(atom: CoreDecoration, label: string, host: Required<FolioHost>, look: LinkLook | undefined) {
  const attrs = atom.attrs ?? {};
  if (atom.value === 'math' && attrs.source !== undefined) {
    return new Formula(attrs.source, false, host);
  }
  if (atom.value === 'image' && attrs.src !== undefined) {
    const url = host.imageUrl(attrs.src);
    if (url) return new Picture(typeof url === 'string' ? url : undefined, attrs.alt ?? '', atom.to - atom.from);
  }
  return new Replaced(label, true, look);
}

/** The core's view model of `from..to` in an editor whose text starts at
 *  `base` in the core's text, as a table cell's does. */
function viewAt(core: FolioCore, from: number, to: number, base: number) {
  const model = core.view(from + base, to + base);
  if (base === 0) return model;
  // The table around a cell draws the callout the cell is in.
  return {
    blocks: model.blocks.map((block) => ({
      ...block,
      from: block.from - base,
      to: block.to - base,
      callout: undefined,
      quoted: undefined
    })),
    decorations: model.decorations.map((decoration) => ({
      ...decoration,
      from: decoration.from - base,
      to: decoration.to - base
    }))
  };
}

/** The decorations of the visible part of the document, from the core's
 *  view model. */
function decorations(
  core: FolioCore,
  host: Required<FolioHost>,
  view: EditorView,
  base: number,
  tools: CodeTools | undefined,
  bars: QuotedLine[]
): DecorationSet {
  const ranges: Range<Decoration>[] = [];
  const seen = new Set<number>();
  const linkLook = linkLooks(host);
  const text = (from: number, to: number) => view.state.sliceDoc(from, to);
  for (const { from, to } of view.visibleRanges) {
    const { blocks, decorations } = viewAt(core, from, to, base);
    for (const block of blocks) {
      if (seen.has(block.from)) continue;
      seen.add(block.from);
      lines(view, block, ranges);
      const levels = (block.quoted ?? []).flatMap(({ callout, first, last }, level) => {
        const box = level === (block.callout?.quotes ?? 0) - 1;
        // A callout around the nearest one draws its box from its own
        // lines.
        if (callout && !box) return [];
        const x = indentCss(indentAt(block.depth, block.quoted, level));
        return [{ level, x, first, last, tone: box ? block.callout?.tone : undefined }];
      });
      // Each quote's `>` stands in its indentation, between its bar and
      // where the next one starts, so the text stays where it is.
      const signs = (block.quoted ?? []).slice(0, block.markers).map((_, level) => ({
        x: indentCss(indentAt(block.depth, block.quoted, level)),
        end: indentCss(indentAt(block.depth, block.quoted, level + 1))
      }));
      if (levels.length > 0) bars.push({ from: block.from, to: block.to, levels, signs });
      highlight(view, block, host, ranges);
      if (tools && block.kind === 'code_block') {
        const widget = tools(block.info?.trim().split(/\s/)[0] ?? '', view.state.readOnly);
        ranges.push(Decoration.widget({ widget, side: -1 }).range(block.from));
      }
      if (block.checked !== undefined) {
        const box = new TaskBox(block.checked, block.from, core, view.state.readOnly);
        ranges.push(Decoration.widget({ widget: box, side: -1 }).range(block.from));
      } else if (block.kind === 'list_item') {
        const label = block.number === undefined ? '•' : `${block.number}.`;
        ranges.push(Decoration.widget({ widget: new Bullet(label), side: -1 }).range(block.from));
      }
    }
    const atoms = new Map<string, CoreDecoration>();
    for (const decoration of decorations) {
      if (decoration.look === 'atom') atoms.set(`${decoration.from}:${decoration.to}`, decoration);
    }
    for (const decoration of decorations) {
      if (decoration.from < from - 1 && decoration.to < from) continue;
      switch (decoration.look) {
        case 'hidden':
          if (decoration.to > decoration.from) {
            replace(view, hidden, decoration.from, decoration.to, ranges);
          }
          break;
        case 'replaced': {
          const atom = atoms.get(`${decoration.from}:${decoration.to}`);
          const widget = atom
            ? atomWidget(atom, decoration.value ?? '', host, linkLook(atom, text))
            : new Replaced(decoration.value ?? '', false);
          replace(view, Decoration.replace({ widget }), decoration.from, decoration.to, ranges);
          break;
        }
        case 'marker':
          ranges.push(marker.range(decoration.from, decoration.to));
          break;
        case 'diagnostic':
          ranges.push(finding(decoration.value ?? '').range(decoration.from, decoration.to));
          break;
        // Code at the caret draws its backticks inside its chip.
        case 'span':
          if (decoration.value === 'code') ranges.push(codeSpan.range(decoration.from, decoration.to));
          break;
        case 'icon': {
          const widget = new CalloutIcon(decoration.value ?? '');
          replace(view, Decoration.replace({ widget }), decoration.from, decoration.to, ranges);
          break;
        }
        case 'title':
          if (decoration.to > decoration.from) ranges.push(calloutTitle.range(decoration.from, decoration.to));
          break;
        case 'default-title': {
          const widget = new CalloutTitle(decoration.value ?? '');
          ranges.push(Decoration.widget({ widget, side: 1 }).range(decoration.from));
          break;
        }
        case 'mark':
        case 'atom': {
          const link = linkLook(decoration, text);
          if (decoration.to > decoration.from) {
            const look = `cm-folio-${decoration.look}-${decoration.value}`;
            const spec = unchecked.has(look)
              ? { class: `${look} ${skipped}`, attributes: { spellcheck: 'false' } }
              : link
                ? { class: link.class ? `${look} ${link.class}` : look, attributes: lookAttributes(link) }
                : { class: look };
            ranges.push(Decoration.mark(spec).range(decoration.from, decoration.to));
          }
          if (link?.after) {
            ranges.push(Decoration.widget({ widget: new After(link.after), side: 1 }).range(decoration.to));
          }
          if (decoration.look === 'atom' && decoration.value === 'math') {
            mathMarkers(view, decoration.from, decoration.to, ranges);
          }
          break;
        }
      }
    }
  }
  return Decoration.set(ranges, true);
}

/** How lines and text look. `base` is where the editor's text starts in
 *  the core's text: 0 for the document, the start of a cell for a cell's
 *  editor, which holds no code blocks and so no `tools`. */
export function looks(
  core: FolioCore,
  host: Required<FolioHost>,
  base: () => number = () => 0,
  tools?: CodeTools
) {
  const plugin = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      bars: QuotedLine[] = [];
      constructor(view: EditorView) {
        this.decorations = decorations(core, host, view, base(), tools, this.bars);
      }
      update(update: ViewUpdate) {
        const asked = update.transactions.some((tr) => tr.effects.some((effect) => effect.is(redraw)));
        if (update.docChanged || update.selectionSet || update.viewportChanged || asked || switched(update)) {
          this.bars = [];
          this.decorations = decorations(core, host, update.view, base(), tools, this.bars);
        }
      }
    },
    { decorations: (plugin) => plugin.decorations }
  );
  const bars = layer({
    above: false,
    class: 'cm-folio-quote-bars',
    update: (update) =>
      update.docChanged ||
      update.selectionSet ||
      update.viewportChanged ||
      update.geometryChanged ||
      switched(update),
    markers: (view) => quoteBars(view, view.plugin(plugin)?.bars ?? [])
  });
  return [plugin, bars];
}

/** A line in a quote, with each quote over it that draws a bar, or a box
 *  in the callout's `tone`: `level` counts the quotes around the quote,
 *  and `x` is where it starts, in CSS. `signs` are the quotes whose `>`
 *  its lines show at the caret, from `x` to where the next level starts. */
type QuotedLine = {
  from: number;
  to: number;
  levels: { level: number; x: string; first: boolean; last: boolean; tone?: string }[];
  signs: { x: string; end: string }[];
};

/** One quote's bar or callout box over its lines, from where it starts to
 *  where it ends. `left` and `width` are where the lines stand, and `font`
 *  their font size, which the `em` of `x` follow. */
class QuoteMark implements LayerMarker {
  constructor(
    readonly left: number,
    readonly width: number,
    readonly top: number,
    readonly height: number,
    readonly font: string,
    readonly x: string,
    readonly first: boolean,
    readonly last: boolean,
    readonly tone: string | undefined
  ) {}
  eq(other: QuoteMark) {
    return (
      other.left === this.left &&
      other.width === this.width &&
      other.top === this.top &&
      other.height === this.height &&
      other.font === this.font &&
      other.x === this.x &&
      other.first === this.first &&
      other.last === this.last &&
      other.tone === this.tone
    );
  }
  draw() {
    const element = document.createElement('div');
    this.update(element);
    return element;
  }
  update(element: HTMLElement) {
    const box = this.tone !== undefined;
    element.className = box ? 'cm-folio-callout-box cm-folio-callout' : 'cm-folio-quote-bar';
    element.classList.toggle('cm-folio-quote-first', this.first);
    element.classList.toggle('cm-folio-quote-last', this.last);
    if (box) element.dataset.calloutTone = this.tone;
    else delete element.dataset.calloutTone;
    const inset = box ? '0.3em' : barInset;
    const ends = Number(this.first) + Number(this.last);
    element.style.fontSize = this.font;
    element.style.left = `calc(${this.left}px + ${this.x})`;
    element.style.width = box ? `calc(${this.width}px - ${this.x})` : '';
    element.style.top = this.first ? `calc(${this.top}px + ${inset})` : `${this.top}px`;
    element.style.height = `calc(${this.height}px - ${ends} * ${inset})`;
    return true;
  }
}

/** A quote's `>` in front of a line at the caret, pale like the other
 *  markers. It stands in the layer, not the text, so the caret skips it. */
class QuoteSign implements LayerMarker {
  constructor(
    readonly left: number,
    readonly top: number,
    readonly height: number,
    readonly font: string,
    readonly x: string,
    readonly end: string
  ) {}
  eq(other: QuoteSign) {
    return (
      other.left === this.left &&
      other.top === this.top &&
      other.height === this.height &&
      other.font === this.font &&
      other.x === this.x &&
      other.end === this.end
    );
  }
  draw() {
    const element = document.createElement('div');
    element.className = 'cm-folio-quote-sign cm-folio-marker';
    element.textContent = '>';
    this.update(element);
    return element;
  }
  update(element: HTMLElement) {
    element.style.fontSize = this.font;
    element.style.left = `calc(${this.left}px + (${this.x} + ${barWidth} + ${this.end}) / 2)`;
    element.style.top = `${this.top}px`;
    element.style.height = element.style.lineHeight = `${this.height}px`;
    return true;
  }
}

/** The `>` of each quote in front of every line of a block at the caret,
 *  centered on the line's first row of text. */
function quoteSigns(view: EditorView, lines: QuotedLine[], left: number, font: string) {
  const scroller = view.scrollDOM.getBoundingClientRect();
  const { doc } = view.state;
  const signs: QuoteSign[] = [];
  for (const line of lines) {
    if (line.signs.length === 0) continue;
    for (let number = doc.lineAt(line.from).number; number <= doc.lineAt(line.to).number; number++) {
      const coords = view.coordsAtPos(doc.line(number).from, 1);
      if (!coords) continue;
      const top = coords.top - scroller.top + view.scrollDOM.scrollTop;
      for (const { x, end } of line.signs) {
        signs.push(new QuoteSign(left, top, coords.bottom - coords.top, font, x, end));
      }
    }
  }
  return signs;
}

/** The bars and callout boxes of the quotes over the visible lines. A
 *  quote's lines join in one, so it reads as one over wrapped lines and
 *  widgets. */
function quoteBars(view: EditorView, lines: QuotedLine[]) {
  if (lines.length === 0) return [];
  const scroller = view.scrollDOM.getBoundingClientRect();
  const content = view.contentDOM.getBoundingClientRect();
  const style = getComputedStyle(view.contentDOM);
  const left = content.left + parseFloat(style.paddingLeft) - scroller.left + view.scrollDOM.scrollLeft;
  const width = view.contentDOM.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  const top = view.documentTop - scroller.top + view.scrollDOM.scrollTop;
  const markers: { level: number; mark: QuoteMark }[] = [];
  type Run = { top: number; bottom: number; x: string; first: boolean; tone?: string };
  const open = new Map<number, Run>();
  const close = (level: number, last: boolean) => {
    const run = open.get(level);
    if (!run) return;
    open.delete(level);
    const { x, first, tone } = run;
    const mark = new QuoteMark(left, width, top + run.top, run.bottom - run.top, style.fontSize, x, first, last, tone);
    markers.push({ level, mark });
  };
  const length = view.state.doc.length;
  for (const line of lines) {
    const start = view.lineBlockAt(line.from).top;
    // The next line's top, below a widget the line shows under it.
    const end = line.to < length ? view.lineBlockAt(line.to + 1).top : view.lineBlockAt(line.to).bottom;
    for (const { level, x, first, last, tone } of line.levels) {
      if (first) close(level, false);
      const run = open.get(level) ?? { top: start, bottom: end, x, first, tone };
      run.bottom = Math.max(run.bottom, end);
      open.set(level, run);
      if (last) close(level, true);
    }
  }
  for (const level of [...open.keys()]) close(level, false);
  // Inner quotes draw over the callout box around them, and the signs over
  // them all.
  const sorted: LayerMarker[] = markers.sort((a, b) => a.level - b.level).map(({ mark }) => mark);
  return sorted.concat(quoteSigns(view, lines, left, style.fontSize));
}

const quoteIndent = 'var(--folio-quote-indent, 1em)';
const calloutIndent = `var(--folio-callout-indent, ${quoteIndent})`;
const barInset = 'var(--folio-quote-bar-inset, 0.25em)';
const barWidth = 'var(--folio-quote-bar-width, 3px)';
/** How far list items and quotes indent a block, which `indentAt` sets. */
export const indent = 'var(--folio-indent, 0px)';
const boxed = '.cm-folio-code_block, .cm-folio-block.cm-folio-math';
const codeBorder = '1px solid var(--folio-code-border, var(--folio-border, rgba(127, 127, 127, 0.3)))';
const rule =
  'linear-gradient(var(--folio-rule, rgba(127, 127, 127, 0.35)), var(--folio-rule, rgba(127, 127, 127, 0.35)))';

export const theme = EditorView.baseTheme({
  // CodeMirror paints the caret black unless the editor is set as dark,
  // which a host that only sets its colors never does.
  '.cm-content': { caretColor: 'currentColor' },
  '.cm-folio-marker': { opacity: '0.45' },
  '.cm-folio-mark-strong': { fontWeight: '700' },
  '.cm-folio-mark-em': { fontStyle: 'italic' },
  '.cm-folio-mark-strike': { textDecoration: 'line-through' },
  '.cm-folio-diagnostic': {
    textDecorationLine: 'underline',
    textDecorationStyle: 'wavy',
    textDecorationSkipInk: 'none',
    textUnderlineOffset: '0.2em'
  },
  '.cm-folio-diagnostic-spelling': { textDecorationColor: 'var(--folio-diagnostic-spelling, #e5484d)' },
  '.cm-folio-diagnostic-grammar': { textDecorationColor: 'var(--folio-diagnostic-grammar, #3e63dd)' },
  '.cm-folio-diagnostic-style': {
    textDecorationStyle: 'dotted',
    textDecorationColor: 'var(--folio-diagnostic-style, #8d8d8d)'
  },
  '.cm-folio-mark-code, .cm-folio-code-span, .cm-folio-atom-math': {
    fontFamily: 'var(--folio-mono, ui-monospace, monospace)',
    fontSize: '0.9em',
    background: 'var(--folio-code-background, rgba(127, 127, 127, 0.12))',
    borderRadius: '3px'
  },
  '.cm-folio-code-span .cm-folio-mark-code': { fontSize: '1em', background: 'none', borderRadius: '0' },
  '.cm-folio-mark-link, .cm-folio-atom': {
    color: 'var(--folio-link, #2563eb)',
    textDecoration: 'underline'
  },
  '.cm-folio-heading': { fontWeight: '700' },
  '.cm-folio-h1': { fontSize: '1.9em' },
  '.cm-folio-h2': { fontSize: '1.55em' },
  '.cm-folio-h3': { fontSize: '1.3em' },
  '.cm-folio-h4': { fontSize: '1.12em' },
  '.cm-folio-block': { paddingLeft: indent },
  '.cm-folio-list_item': { paddingLeft: `calc(${indent} + 1.5em)` },
  // A quote's bar stands where its indentation starts. Over a stretch of
  // the quote that goes on out of view, it has no rounded end.
  '.cm-folio-quote-bar': {
    width: barWidth,
    borderRadius: 'var(--folio-quote-bar-radius, calc(var(--folio-quote-bar-width, 3px) / 2))',
    background: 'var(--folio-quote-bar-color, color-mix(in srgb, currentColor 30%, transparent))'
  },
  '.cm-folio-quote-sign': { transform: 'translateX(-50%) scale(0.8)', pointerEvents: 'none' },
  // A callout is a box over the lines of its quote, from where the quote's
  // indentation starts.
  '.cm-folio-callout-box': {
    background: 'color-mix(in srgb, var(--folio-callout-color) 10%, transparent)',
    borderLeft: '3px solid var(--folio-callout-color)',
    borderRadius: 'var(--folio-callout-radius, 0)'
  },
  '.cm-folio-quote-bar:not(.cm-folio-quote-first), .cm-folio-callout-box:not(.cm-folio-quote-first)': {
    borderTopLeftRadius: '0',
    borderTopRightRadius: '0'
  },
  '.cm-folio-quote-bar:not(.cm-folio-quote-last), .cm-folio-callout-box:not(.cm-folio-quote-last)': {
    borderBottomLeftRadius: '0',
    borderBottomRightRadius: '0'
  },
  '.cm-folio-math-block.cm-folio-quoted, .cm-folio-diagram.cm-folio-quoted': { paddingLeft: indent },
  '.cm-folio-bullet, .cm-folio-task': {
    display: 'inline-block',
    width: '1.5em',
    marginLeft: '-1.5em',
    marginTop: '0',
    marginBottom: '0'
  },
  // Code and math are a box over their lines. The box leaves a
  // gap above and below, so two blocks in a row stay apart. It is drawn
  // behind each line's text, over the line's own background, such as a
  // callout's.
  [boxed]: {
    fontFamily: 'var(--folio-mono, ui-monospace, monospace)',
    fontSize: '0.9em',
    paddingLeft: `calc(${indent} + 0.75em)`,
    paddingRight: '0.75em',
    position: 'relative',
    isolation: 'isolate'
  },
  [boxed.replace(/,|$/g, '::before$&')]: {
    content: '""',
    position: 'absolute',
    zIndex: '-1',
    pointerEvents: 'none',
    top: '0',
    bottom: '0',
    left: indent,
    right: '0',
    background: 'var(--folio-code-background, rgba(127, 127, 127, 0.1))',
    borderLeft: codeBorder,
    borderRight: codeBorder
  },
  '.cm-folio-box-top': { paddingTop: '0.7em' },
  '.cm-folio-box-top::before': {
    top: '0.3em',
    borderTop: codeBorder,
    borderTopLeftRadius: '6px',
    borderTopRightRadius: '6px'
  },
  '.cm-folio-box-bottom': { paddingBottom: '0.7em' },
  '.cm-folio-box-bottom::before': {
    bottom: '0.3em',
    borderBottom: codeBorder,
    borderBottomLeftRadius: '6px',
    borderBottomRightRadius: '6px'
  },
  '.cm-folio-callout': { '--folio-callout-color': 'var(--folio-callout-info, #2563eb)' },
  // A divider in a callout draws its rule in the box, from the text on.
  '.cm-folio-callout.cm-folio-divider': {
    backgroundSize: 'calc(100% - var(--folio-callout-x) - 1em) 1px',
    backgroundPosition: 'right center'
  },
  '.cm-folio-callout[data-callout-tone=accent]': {
    '--folio-callout-color': 'var(--folio-callout-accent, #7c3aed)'
  },
  '.cm-folio-callout[data-callout-tone=success]': {
    '--folio-callout-color': 'var(--folio-callout-success, #16a34a)'
  },
  '.cm-folio-callout[data-callout-tone=warning]': {
    '--folio-callout-color': 'var(--folio-callout-warning, #d97706)'
  },
  '.cm-folio-callout[data-callout-tone=danger]': {
    '--folio-callout-color': 'var(--folio-callout-danger, #dc2626)'
  },
  '.cm-folio-callout[data-callout-tone=neutral]': {
    '--folio-callout-color': 'var(--folio-callout-neutral, #6b7280)'
  },
  // The box leaves a gap of 0.3em above and below it, so two callouts in a
  // row stay apart.
  '.cm-folio-callout-first': { paddingTop: '0.7em' },
  '.cm-folio-callout-last': { paddingBottom: '0.7em' },
  '.cm-folio-callout-title': { color: 'var(--folio-callout-color)', fontWeight: '600' },
  '.cm-folio-callout-default-title': { marginLeft: '0.4em', userSelect: 'none' },
  '.cm-folio-callout-icon': {
    display: 'inline-block',
    width: '1em',
    height: '1em',
    verticalAlign: '-0.125em',
    color: 'var(--folio-callout-color)',
    cursor: 'text'
  },
  '.cm-folio-callout-icon svg': { display: 'block', width: '100%', height: '100%' },
  // A box that ends a callout keeps clear of the callout's end.
  '.cm-folio-box-bottom.cm-folio-callout-last': { paddingBottom: '1em' },
  '.cm-folio-box-bottom.cm-folio-callout-last::before': { bottom: '0.6em' },
  '.cm-folio-formula': { padding: '0 0.1em' },
  '.cm-folio-math-block, .cm-folio-diagram': {
    display: 'flex',
    justifyContent: 'center',
    padding: '0.5em 0',
    cursor: 'text',
    overflowX: 'auto'
  },
  '.cm-folio-diagram svg': { maxWidth: '100%', height: 'auto' },
  '.cm-line:where(.cm-placeholder), .cm-folio-bullet:where(.cm-placeholder), .cm-folio-mark-code:where(.cm-placeholder), .cm-folio-atom-math:where(.cm-placeholder), .cm-folio-formula:where(.cm-placeholder), .cm-folio-math-block:where(.cm-placeholder), .cm-folio-diagram:where(.cm-placeholder)':
    { color: 'inherit', verticalAlign: 'baseline', userSelect: 'auto' },
  '.cm-line:where(.cm-placeholder)': { display: 'block' },
  '.cm-folio-stand-in': { display: 'none' },
  '.cm-folio-mark-code:where(.cm-placeholder), .cm-folio-atom-math:where(.cm-placeholder), .cm-folio-formula:where(.cm-placeholder)': {
    display: 'inline'
  },
  // pele colors diagrams through these. Its surfaces and backgrounds are
  // the host's to set for a dark theme.
  '.cm-folio-diagram': { '--pele-fg': 'currentColor', '--pele-line': 'currentColor' },
  '.cm-folio-preview': { cursor: 'default' },
  '.cm-folio-render-error': {
    display: 'block',
    textAlign: 'left',
    color: 'var(--folio-error, #b91c1c)',
    fontFamily: 'var(--folio-mono, ui-monospace, monospace)',
    fontSize: '0.85em',
    whiteSpace: 'pre-wrap'
  },
  '.cm-folio-formula.cm-folio-render-error': { display: 'inline', whiteSpace: 'normal' },
  '.cm-folio-image': { maxWidth: '100%', verticalAlign: 'bottom' },
  '.cm-folio-image-loading': {
    display: 'inline-block',
    width: '1.5em',
    height: '1.5em',
    verticalAlign: 'bottom',
    borderRadius: '4px',
    background: 'var(--folio-image-loading, rgba(127, 127, 127, 0.2))'
  },
  '.cm-folio-divider': {
    backgroundImage: rule,
    backgroundSize: '100% 1px',
    backgroundPosition: 'center',
    backgroundRepeat: 'no-repeat'
  },
  // At the caret the line shows as `---` instead.
  '.cm-folio-divider.cm-folio-active': { '--folio-rule': 'transparent' },
  '.tok-keyword, .tok-operatorKeyword, .tok-modifier': { color: 'var(--folio-token-keyword, #7c3aed)' },
  '.tok-string, .tok-string2, .tok-regexp': { color: 'var(--folio-token-string, #15803d)' },
  '.tok-comment': { color: 'var(--folio-token-comment, #6b7280)', fontStyle: 'italic' },
  '.tok-number, .tok-bool, .tok-atom, .tok-literal': { color: 'var(--folio-token-number, #b45309)' },
  '.tok-typeName, .tok-className, .tok-namespace, .tok-macroName': {
    color: 'var(--folio-token-type, #0e7490)'
  },
  '.tok-variableName.tok-definition, .tok-propertyName.tok-definition, .tok-function': {
    color: 'var(--folio-token-name, #1d4ed8)'
  },
  '.tok-meta, .tok-processingInstruction': { color: 'var(--folio-token-comment, #6b7280)' },
  '.tok-heading': { fontWeight: '700' },
  '.tok-invalid': { color: 'var(--folio-error, #b91c1c)' }
});
