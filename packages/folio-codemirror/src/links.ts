/**
 * Following links. Ctrl or Cmd and a click opens a link or a wikilink
 * through the host. With `openLinksOnClick` a plain click does too, while
 * the link is drawn as one: away from the caret, its source hidden. Once
 * the caret is in it, by the keyboard or the link popover, its source
 * shows, and a plain click there places the caret to edit it. As a
 * function, it decides per link which plain clicks open.
 */
import { EditorSelection, Facet } from '@codemirror/state';
import { EditorView, type MouseSelectionStyle } from '@codemirror/view';
import type { CoreDecoration, FolioCore, FolioFeatures } from './core';
import type { FolioHost, LinkKind } from './host';

type OnClick = NonNullable<FolioFeatures['openLinksOnClick']>;

/** Whether a plain click opens a link, or which links it opens. */
export const linksOnClick = Facet.define<OnClick, OnClick>({ combine: (values) => values[0] ?? false });

/** The link or wikilink at `at` among the decorations of the core's view
 *  model, and whether it is drawn as a link, with its source hidden. */
export function linkAt(decorations: CoreDecoration[], at: number) {
  const over = (decoration: CoreDecoration) => decoration.from <= at && at < decoration.to;
  const find = (look: string, value: string) =>
    decorations.find((decoration) => decoration.look === look && decoration.value === value && over(decoration));
  const wikilink = find('atom', 'wikilink');
  const target = wikilink?.attrs?.target;
  if (wikilink && target !== undefined) {
    const drawn = decorations.some(
      ({ look, from, to }) => look === 'replaced' && from === wikilink.from && to === wikilink.to
    );
    return { kind: 'wikilink' as LinkKind, address: target, drawn };
  }
  // At the caret a link shows its source, which this spans.
  const source = find('span', 'link');
  const link = source
    ? decorations.find(
        ({ look, value, from, to }) => look === 'mark' && value === 'link' && source.from <= from && to <= source.to
      )
    : find('mark', 'link');
  const href = link?.attrs?.href;
  return href === undefined ? undefined : { kind: 'link' as LinkKind, address: href, drawn: !source };
}

/** How far a press may move and still be a click, in pixels. */
const dragThreshold = 5;

/** The link at `at`, a place in the core's text, if `event` is a press
 *  that follows it once it ends as a click. */
export function followable(core: FolioCore, onClick: OnClick, event: MouseEvent, at: number) {
  if (event.button !== 0 || event.detail > 1) return undefined;
  const mod = event.ctrlKey || event.metaKey;
  if (!mod && !(onClick && !event.shiftKey && !event.altKey)) return undefined;
  const link = linkAt(core.view(at, at).decorations, at);
  if (!link || mod) return link;
  if (!link.drawn) return undefined;
  return onClick === true || (onClick && onClick(link.address, link.kind)) ? link : undefined;
}

const moved = (from: MouseEvent, to: MouseEvent) =>
  Math.hypot(to.clientX - from.clientX, to.clientY - from.clientY) >= dragThreshold;

/** Run `click` once the press `down` on `part` ends on it without moving
 *  past a drag, and `drag` once it ends any other way. */
export function onRelease(down: MouseEvent, part: Element, click: () => void, drag: () => void = () => {}) {
  const release = (up: MouseEvent) => (!moved(down, up) && part.contains(up.target as Node) ? click() : drag());
  part.ownerDocument.addEventListener('mouseup', release, { once: true, capture: true });
}

/** The presses on links that CodeMirror selects for, see `followLinks`. */
const pressed = new WeakMap<EditorView, MouseEvent>();

/** A press that keeps the selection as it is until it moves past a drag,
 *  so a click on a link opens it without the caret showing its source,
 *  and a drag from it selects from `from`. */
function holdStill(view: EditorView, down: MouseEvent, from: number): MouseSelectionStyle {
  let start = view.state.selection;
  return {
    get(event) {
      if (!moved(down, event)) return start;
      const to = view.posAtCoords({ x: event.clientX, y: event.clientY }) ?? from;
      return EditorSelection.single(from, to);
    },
    update(update) {
      start = start.map(update.changes);
      from = update.changes.mapPos(from);
      return false;
    }
  };
}

/** What a press can land on that belongs to a link: its text, a
 *  wikilink's label or source, and the markers of its source. */
const linkParts = '.cm-folio-mark-link, .cm-folio-atom, .cm-folio-atom-wikilink, .cm-folio-marker';

/** Follow links in an editor whose text starts at `base` in the core's
 *  text. `onClick` reads whether a plain click opens them. */
export function followLinks(
  core: FolioCore,
  host: Required<FolioHost>,
  onClick: (view: EditorView) => OnClick,
  base: () => number = () => 0
) {
  return [
    EditorView.domEventHandlers({
      mousedown(event, view) {
        const part = (event.target as Element | null)?.closest?.(linkParts);
        if (!part || !view.contentDOM.contains(part)) return false;
        const link = followable(core, onClick(view), event, base() + view.posAtDOM(part));
        if (!link) return false;
        pressed.set(view, event);
        onRelease(event, part, () => host.openLink(link.address, link.kind));
        // CodeMirror goes on to select, through `holdStill`.
        return false;
      }
    }),
    EditorView.mouseSelectionStyle.of((view, event) => {
      if (pressed.get(view) !== event) return null;
      const from = view.posAtCoords({ x: event.clientX, y: event.clientY }) ?? view.state.selection.main.head;
      return holdStill(view, event, from);
    })
  ];
}
