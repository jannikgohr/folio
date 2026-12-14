/**
 * Block handles: the block under the pointer shows a handle on its left,
 * an add button and a grip. The add button puts a paragraph below the
 * block and opens the slash menu there. A drag on the grip moves the block, with what is below it, in front of or behind
 * another block, and how far right the pointer is says how deep: into
 * the list item or quote above, or out of them. A click selects the
 * block's text. The core decides where a block may go and moves it.
 */
import { BlockType, EditorView, ViewPlugin } from '@codemirror/view';
import { applyAnswer, type CoreRange, type FolioCore } from './core';
import { icon } from './icons';
import { indentAt, indentCss } from './looks';

/** The place a block drawn as a widget marks for its handle, if any. */
function anchorOf(view: EditorView, from: number) {
  for (const child of Array.from(view.contentDOM.children)) {
    const place = child.querySelector('.cm-folio-handle-place');
    if (place && view.posAtDOM(child) === from) return place;
  }
  return undefined;
}

/** Where the lines start, inside the padding of the content. */
function textLeft(view: EditorView) {
  const padding = parseFloat(getComputedStyle(view.contentDOM).paddingLeft) || 0;
  return view.contentDOM.getBoundingClientRect().left + padding;
}

/** The place whose text would start nearest to the pointer. */
export function nearestPlace(lefts: number[], x: number) {
  let best = 0;
  lefts.forEach((left, index) => {
    if (Math.abs(left - x) < Math.abs(lefts[best] - x)) best = index;
  });
  return best;
}

interface Target {
  at: number;
  after: boolean;
  place: number;
  /** Where the text of the block would start, in the window. */
  left: number;
}

interface Drag {
  block: CoreRange;
  startY: number;
  moved: boolean;
  target?: Target;
}

function button(name: string, className: string) {
  const element = document.createElement('div');
  element.className = className;
  const svg = icon(name);
  if (svg) element.appendChild(svg);
  return element;
}

class Handles {
  handle = document.createElement('div');
  grip = button('grip-vertical', 'cm-folio-handle-grip');
  line = document.createElement('div');
  /** Measures how far a place indents, in the font of the text. */
  probe = document.createElement('div');
  block: CoreRange | undefined;
  drag: Drag | undefined;

  constructor(
    readonly view: EditorView,
    readonly core: FolioCore,
    add: boolean
  ) {
    this.handle.className = 'cm-folio-handle';
    this.handle.setAttribute('aria-hidden', 'true');
    if (add) {
      const plus = button('plus', 'cm-folio-handle-add');
      // The editor keeps the focus, and the menu opens in it.
      plus.addEventListener('mousedown', (event) => event.preventDefault());
      plus.addEventListener('click', () => this.add());
      this.handle.appendChild(plus);
    }
    this.handle.appendChild(this.grip);
    // The handle stays in place while hidden, so that it fades in.
    view.dom.appendChild(this.handle);
    this.line.className = 'cm-folio-drop-line';
    this.probe.className = 'cm-folio-drop-probe';
    this.grip.addEventListener('pointerdown', (event) => this.start(event));
    this.grip.addEventListener('pointermove', (event) => this.move(event));
    this.grip.addEventListener('pointerup', (event) => this.end(event));
    this.grip.addEventListener('pointercancel', () => this.cancel());
    view.dom.addEventListener('mousemove', this.onMove);
    view.dom.addEventListener('mouseleave', this.onLeave);
  }

  onMove = (event: MouseEvent) => this.hover(event);
  onLeave = () => this.leave();

  /** The block whose lines are at a height of the window. */
  blockAt(y: number): CoreRange | undefined {
    const content = this.view.contentDOM.getBoundingClientRect();
    if (y < content.top || y > content.bottom) return undefined;
    const at = this.view.posAtCoords({ x: content.left + content.width / 2, y }, false);
    return this.core.handle(at);
  }

  hover(event: MouseEvent) {
    if (this.drag || this.handle.contains(event.target as Node | null)) return;
    const block = this.blockAt(event.clientY);
    if (block?.from === this.block?.from && block?.to === this.block?.to) return;
    this.block = block;
    if (!block) return this.hide();
    const doc = this.view.state.doc;
    this.view.requestMeasure({
      read: (view) => {
        // The block's place is that of the text when the mouse moved.
        if (view.state.doc !== doc) return undefined;
        const start = view.coordsAtPos(block.from, 1) ?? view.coordsAtPos(block.from, -1);
        const frame = view.dom.getBoundingClientRect();
        const line = view.lineBlockAt(block.from);
        const anchor = line.type === BlockType.WidgetRange ? anchorOf(view, block.from) : undefined;
        if (anchor) {
          const place = anchor.getBoundingClientRect();
          const left = Math.min(textLeft(view), place.left);
          return { top: place.top - frame.top, height: place.height, left: left - frame.left };
        }
        // A block that reaches left of the text takes its handle with it.
        // The handle stands at a block's first line.
        const left = Math.min(textLeft(view), start?.left ?? Infinity);
        // A block drawn as a widget may answer where a place inside it is,
        // like a table its first cell, so its top is that of its box.
        const top = line.type === BlockType.WidgetRange ? view.documentTop + line.top : (start?.top ?? 0);
        const height = Math.min(start ? start.bottom - top : 0, line.height, view.defaultLineHeight);
        return start && { top: top - frame.top, height, left: left - frame.left };
      },
      write: (place) => {
        if (!place || this.block !== block) return;
        this.handle.classList.add('cm-folio-handle-shown');
        this.handle.style.top = `${place.top + place.height / 2}px`;
        this.handle.style.left = `${place.left}px`;
      }
    });
  }

  hide() {
    this.handle.classList.remove('cm-folio-handle-shown');
  }

  leave() {
    if (this.drag) return;
    this.block = undefined;
    this.hide();
  }

  add() {
    const block = this.block;
    if (!block) return;
    applyAnswer(this.view, this.core.addBelow(block.from));
    this.view.focus();
    this.block = undefined;
    this.hide();
  }

  start(event: PointerEvent) {
    if (!this.block || event.button !== 0) return;
    event.preventDefault();
    this.grip.setPointerCapture?.(event.pointerId);
    this.drag = { block: this.block, startY: event.clientY, moved: false };
  }

  move(event: PointerEvent) {
    const drag = this.drag;
    if (!drag) return;
    if (!drag.moved && Math.abs(event.clientY - drag.startY) < 4) return;
    drag.moved = true;
    this.handle.classList.add('cm-folio-dragging');
    drag.target = this.targetAt(drag.block, event.clientX, event.clientY);
    this.showLine(drag.target);
  }

  /** Where a dragged block would go: in the gap in front of or behind
   *  the block nearest to the pointer, at the depth whose text would start
   *  nearest to it. */
  targetAt(block: CoreRange, x: number, y: number): Target | undefined {
    const target = this.blockAt(y);
    if (!target) return undefined;
    const top = this.view.coordsAtPos(target.from, 1)?.top ?? y;
    const bottom = this.view.coordsAtPos(target.to, -1)?.bottom ?? y;
    const after = y > (top + bottom) / 2;
    const places = this.core.dropPlaces(block.from, target.from, after);
    if (places.length === 0) return undefined;
    const lefts = places.map((place) => this.textLeftAt(indentCss(indentAt(place.depth, place.quoted))));
    const place = nearestPlace(lefts, x);
    return places[place].moves ? { at: target.from, after, place, left: lefts[place] } : undefined;
  }

  /** Where text indented by `indent`, a CSS length, starts in the window. */
  textLeftAt(indent: string) {
    if (!this.probe.isConnected) this.view.dom.appendChild(this.probe);
    this.probe.style.fontSize = getComputedStyle(this.view.contentDOM).fontSize;
    this.probe.style.width = indent;
    return textLeft(this.view) + this.probe.getBoundingClientRect().width;
  }

  showLine(target: Target | undefined) {
    if (!target) return this.line.remove();
    const range = this.core.handle(target.at);
    if (!range) return this.line.remove();
    const frame = this.view.dom.getBoundingClientRect();
    const content = this.view.contentDOM.getBoundingClientRect();
    const left = target.left;
    const edge = target.after
      ? this.view.coordsAtPos(range.to, -1)?.bottom
      : this.view.coordsAtPos(range.from, 1)?.top;
    if (edge === undefined) return this.line.remove();
    if (!this.line.isConnected) this.view.dom.appendChild(this.line);
    this.line.style.top = `${edge - frame.top - 1}px`;
    this.line.style.left = `${left - frame.left}px`;
    this.line.style.width = `${content.right - left}px`;
  }

  end(event: PointerEvent) {
    const drag = this.drag;
    if (!drag) return;
    this.cancel();
    if (drag.moved) {
      const target = this.targetAt(drag.block, event.clientX, event.clientY);
      if (target) {
        applyAnswer(this.view, this.core.moveBlockInto(drag.block.from, target.at, target.after, target.place));
      }
    } else {
      applyAnswer(this.view, this.core.selectBlock(drag.block.from));
      this.view.focus();
    }
    this.block = undefined;
    this.hide();
  }

  cancel() {
    this.drag = undefined;
    this.handle.classList.remove('cm-folio-dragging');
    this.line.remove();
    this.probe.remove();
  }

  update() {
    if (!this.drag && this.block) {
      this.block = undefined;
      this.hide();
    }
  }

  destroy() {
    this.view.dom.removeEventListener('mousemove', this.onMove);
    this.view.dom.removeEventListener('mouseleave', this.onLeave);
    this.handle.remove();
    this.line.remove();
    this.probe.remove();
  }
}

/** `add: false` leaves out the add button. */
export function handles(core: FolioCore, { add = true } = {}) {
  return [
    ViewPlugin.define((view) => new Handles(view, core, add)),
    handleTheme
  ];
}

const size = 'var(--folio-handle-size, 32px)';

const handleTheme = EditorView.baseTheme({
  // The handle stands in the margin left of the text, with its right edge
  // at the text, so a host gives it about 66px there.
  '.cm-folio-handle': {
    position: 'absolute',
    zIndex: '10',
    display: 'flex',
    gap: '2px',
    transform: 'translate(-100%, -50%)',
    color: 'var(--folio-handle-color, rgba(127, 127, 127, 0.7))',
    userSelect: 'none',
    opacity: '0',
    pointerEvents: 'none',
    transition: 'opacity 0.2s'
  },
  '.cm-folio-handle.cm-folio-handle-shown': { opacity: '1', pointerEvents: 'auto' },
  '.cm-folio-handle-add, .cm-folio-handle-grip': {
    boxSizing: 'border-box',
    width: size,
    height: size,
    padding: '4px',
    borderRadius: '4px',
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center'
  },
  '.cm-folio-handle-add': { cursor: 'pointer' },
  '.cm-folio-handle-grip': { cursor: 'grab', touchAction: 'none' },
  '.cm-folio-handle-add svg, .cm-folio-handle-grip svg': { width: '100%', height: '100%' },
  '.cm-folio-handle-add:hover, .cm-folio-handle-grip:hover': {
    background: 'var(--folio-handle-hover, var(--folio-highlight, rgba(127, 127, 127, 0.12)))'
  },
  '.cm-folio-handle.cm-folio-dragging .cm-folio-handle-grip': { cursor: 'grabbing' },
  '.cm-folio-drop-line': {
    position: 'absolute',
    zIndex: '10',
    height: '2px',
    background: 'var(--folio-accent, #2563eb)',
    pointerEvents: 'none'
  },
  '.cm-folio-drop-probe': { position: 'absolute', visibility: 'hidden', height: '0', pointerEvents: 'none' }
});
