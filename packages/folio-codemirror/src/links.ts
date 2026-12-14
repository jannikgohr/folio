/**
 * Following links. Ctrl or Cmd and a click opens a link or a wikilink
 * through the host. With `openLinksOnClick` a plain click does too, while
 * the link is drawn as one: away from the caret, its source hidden. Once
 * the caret is in it, by the keyboard or the link popover, its source
 * shows, and a plain click there places the caret to edit it.
 */
import { Facet } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import type { CoreDecoration, FolioCore } from './core';
import type { FolioHost, LinkKind } from './host';

/** A plain click opens a link. */
export const linksOnClick = Facet.define<boolean, boolean>({ combine: (values) => values.some(Boolean) });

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

/** Open the link at `at`, a place in the core's text, if `event` is a
 *  click that follows it. Returns whether it did. */
export function follow(core: FolioCore, host: Required<FolioHost>, onClick: boolean, event: MouseEvent, at: number) {
  if (event.button !== 0) return false;
  const mod = event.ctrlKey || event.metaKey;
  if (!mod && !(onClick && !event.shiftKey && !event.altKey)) return false;
  const link = linkAt(core.view(at, at).decorations, at);
  if (!link || (!mod && !link.drawn)) return false;
  event.preventDefault();
  host.openLink(link.address, link.kind);
  return true;
}

/** What a press can land on that belongs to a link: its text, a
 *  wikilink's label or source, and the markers of its source. */
const linkParts = '.cm-folio-mark-link, .cm-folio-atom, .cm-folio-atom-wikilink, .cm-folio-marker';

/** Follow links in an editor whose text starts at `base` in the core's
 *  text. `onClick` reads whether a plain click opens them. */
export function followLinks(
  core: FolioCore,
  host: Required<FolioHost>,
  onClick: (view: EditorView) => boolean,
  base: () => number = () => 0
) {
  return EditorView.domEventHandlers({
    mousedown(event, view) {
      const part = (event.target as Element | null)?.closest?.(linkParts);
      if (!part || !view.contentDOM.contains(part)) return false;
      return follow(core, host, onClick(view), event, base() + view.posAtDOM(part));
    }
  });
}
