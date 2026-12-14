/**
 * The host's picture URLs, asked once per source for the life of a view,
 * so drawing again shows a picture at once instead of a placeholder.
 */
import { Facet } from '@codemirror/state';
import { type EditorView, ViewPlugin } from '@codemirror/view';
import type { ImageUrl } from './host';
import { redraw } from './looks';

export class Pictures {
  known = new Map<string, ImageUrl>();
  /** What a source showed before `forget`, until its new URL comes. */
  stale = new Map<string, string>();
  views = new Set<EditorView>();

  constructor(readonly ask: (src: string) => ImageUrl) {}

  /** The URL of `src`, or a promise of it while it is on its way. */
  url(src: string): ImageUrl {
    if (!this.known.has(src)) this.load(src);
    const url = this.known.get(src);
    return typeof url === 'object' ? (this.stale.get(src) ?? url) : url;
  }

  load(src: string) {
    const url = this.ask(src);
    this.known.set(src, url);
    if (typeof url !== 'object') return void this.stale.delete(src);
    url.then(
      (value) => this.settle(src, url, value),
      (error) => {
        console.error('[folio] imageUrl failed', error);
        this.settle(src, url, undefined);
      }
    );
  }

  settle(src: string, url: ImageUrl, value: string | undefined) {
    if (this.known.get(src) !== url) return;
    this.known.set(src, value);
    this.stale.delete(src);
    for (const view of this.views) view.dispatch({ effects: redraw.of(null) });
  }

  forget() {
    for (const [src, url] of this.known) if (typeof url === 'string') this.stale.set(src, url);
    this.known.clear();
  }
}

const picturesOf = Facet.define<Pictures, Pictures | undefined>({ combine: (all) => all[0] });

/** Draws the views of `pictures` again when a URL comes. */
export function pictures(pictures: Pictures) {
  return [
    picturesOf.of(pictures),
    ViewPlugin.define((view) => {
      pictures.views.add(view);
      return { destroy: () => pictures.views.delete(view) };
    })
  ];
}

/** Ask the host again for everything it draws: picture URLs and the
 *  looks of links. */
export function redrawView(view: EditorView) {
  view.state.facet(picturesOf)?.forget();
  view.dispatch({ effects: redraw.of(null) });
}
