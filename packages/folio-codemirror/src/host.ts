/**
 * What the editor asks its host for. Every member is optional: without
 * one the editor falls back to a plain default, so a test or a demo runs
 * with an empty host.
 */

import type { TableLayout } from './sizing';
import type { CompletionItem, CompletionKind } from './surface';

/** A stretch of code and the classes that color it. */
export interface HighlightSpan {
  from: number;
  to: number;
  className: string;
}

export type DiagnosticKind = 'spelling' | 'grammar' | 'style';

/** The prose of one block for a checker, with one U+FFFC for each run of
 *  what is not prose: code, atoms, links to unchecked addresses. `from`
 *  and `to` place it among the segments of one check, one unit apart, and
 *  are no places in the note. */
export interface CheckSegment {
  from: number;
  to: number;
  text: string;
}

/** A finding, placed like the segments it was found in. */
export interface CheckFinding {
  from: number;
  to: number;
  kind: DiagnosticKind;
  message: string;
  /** Texts to put in its place, the best first. */
  replacements: string[];
  /** The checker that found it. */
  source: string;
}

/** A finding where it is now: `from` and `to` are places in the view's
 *  text. */
export interface FoundDiagnostic extends CheckFinding {
  /** The text it is about, without Markdown markers. */
  word: string;
}

export interface DiagnosticMenuContext {
  word: string;
  /** Put `replacement` in place of the finding, in one undo step. Nothing
   *  while read-only, or once the finding moved or is gone. */
  apply(replacement: string): void;
}

/** A link, wikilink or mention, as the editor asks the host how it
 *  looks. */
export interface LookedLink {
  kind: 'link' | 'wikilink' | 'mention';
  /** A link's `href`, a wikilink's target or a mention's user name. */
  address: string;
  /** The text it shows. */
  label: string;
}

/** How a link looks, on top of the editor's own look. */
export interface LinkLook {
  /** Classes, separated by spaces. */
  class?: string;
  /** Attributes, such as `data-*`. */
  attributes?: Record<string, string>;
  /** Its tooltip. */
  title?: string;
  /** Drawn right after it, such as an icon. The editor draws a copy, so
   *  listeners on it are lost. It isn't editable and takes no place in
   *  the text. */
  after?: HTMLElement;
}

/** What a followed link is: a link with an `href` or a wikilink by its
 *  target. */
export type LinkKind = 'link' | 'wikilink';

/** What `imageUrl` answers: a URL, nothing, or a promise of either. */
export type ImageUrl = string | undefined | Promise<string | undefined>;

/** What drawing a diagram answers: nothing, or a function to stop it. */
export type Drawn = void | (() => void);

export interface FolioHost {
  /** What `[[` and `@` offer for a query, and the host's own items for
   *  `/`, which follow the built-in ones. */
  complete?(kind: CompletionKind, query: string): CompletionItem[] | Promise<CompletionItem[]>;
  /** Open a link or a wikilink the user followed: a link by its `href`,
   *  a wikilink by its target. By default a link opens in a new tab and a
   *  wikilink does nothing. */
  openLink?(address: string, kind: LinkKind): void;
  /** The URL that shows the picture of an image's `src`, or `undefined`
   *  to show the image as text. A promise shows a placeholder until it
   *  settles. The editor asks once per `src` until `Folio.redraw`. By
   *  default a `src` with a scheme or a leading slash is its own URL. */
  imageUrl?(src: string): ImageUrl;
  /** Keep a file the user pasted, dropped or picked, and say where it is:
   *  a picture's `src`, or the address of a link to any other file.
   *  `undefined` turns the file down. Without this the editor takes no
   *  files. */
  storeFile?(file: File): Promise<string | undefined>;
  /** The user's selection changed. `selection` is what peers hand to
   *  `setPeers` to show it, `undefined` without a selection. */
  presence?(selection: Uint8Array | undefined): void;
  /** The tokens of a code block's `code`. `info` is its info string,
   *  which starts with the language. While the language still loads,
   *  answer `undefined` and call `ready` once it is there. */
  highlight?(info: string, code: string, ready: () => void): HighlightSpan[] | undefined;
  /** Draw a formula in LaTeX into `element`. `display` is set for a math
   *  block, not for a formula in a line. */
  renderMath?(source: string, display: boolean, element: HTMLElement): void | Promise<void>;
  /** Draw a Mermaid diagram into `element`. It may answer a function that
   *  stops keeping the drawing up to date, called once the diagram leaves
   *  the view. `external` is the `diagramExternal` feature. */
  renderDiagram?(source: string, element: HTMLElement, external: boolean): Drawn | Promise<Drawn>;
  /** How the user laid out the table at `index`, counted from 0 among the
   *  note's tables, kept from an earlier time the note was open. */
  loadTable?(index: number): TableLayout | undefined;
  /** Keep how the user laid out the table at `index`, or forget it with
   *  `undefined`. */
  saveTable?(index: number, layout: TableLayout | undefined): void;
  /** Check the prose of the note. The editor hands over what changed, a
   *  moment after the user stops typing, and aborts a check that a newer
   *  one replaces. `onPartial` takes all that is found so far, while the
   *  promise answers with all of it. Without this nothing is checked. */
  check?(
    segments: CheckSegment[],
    signal: AbortSignal,
    onPartial: (findings: CheckFinding[]) => void
  ): Promise<CheckFinding[]>;
  /** Open a menu for the finding the user right-clicked. Without this the
   *  browser shows its own menu. */
  diagnosticMenu?(diagnostic: FoundDiagnostic, event: MouseEvent, context: DiagnosticMenuContext): void;
  /** How a link, a wikilink or a mention in view looks. The editor asks
   *  on every draw, as often as the caret moves, so answer from memory.
   *  When an answer changes, call `Folio.redraw` to ask again. */
  linkLook?(link: LookedLink): LinkLook | undefined;
}


/** The host with the package's defaults where it has nothing: KaTeX for
 *  math, pele for Mermaid and CodeMirror's language parsers for code.
 *  Each loads when a note first needs it. */
export function withDefaults(host: FolioHost): Required<FolioHost> {
  return {
    complete: host.complete ?? (() => []),
    openLink: host.openLink ?? ((address, kind) => kind === 'link' && void window.open(address, '_blank', 'noopener')),
    imageUrl: host.imageUrl ?? ownUrl,
    storeFile: host.storeFile ?? (async () => undefined),
    presence: host.presence ?? (() => {}),
    highlight: host.highlight ?? lezerHighlight,
    renderMath: host.renderMath ?? katexMath,
    renderDiagram: host.renderDiagram ?? peleDiagram,
    loadTable: host.loadTable ?? (() => undefined),
    saveTable: host.saveTable ?? (() => {}),
    // Checking and its menu are off without the host's, see `checks.ts`.
    check: host.check ?? (async () => []),
    diagnosticMenu: host.diagnosticMenu ?? (() => {}),
    linkLook: host.linkLook ?? (() => undefined)
  };
}

function ownUrl(src: string) {
  return /^([a-z][a-z0-9+.-]*:|\/)/i.test(src) ? src : undefined;
}

function showError(element: HTMLElement, error: unknown) {
  element.classList.add('cm-folio-render-error');
  element.textContent = error instanceof Error ? error.message : String(error);
}

type Katex = typeof import('./render/katex');
let katex: Katex | undefined;

/** Draws at once after the first formula, since a formula drawn a frame
 *  late shows its line at the wrong height for that frame. */
async function katexMath(source: string, display: boolean, element: HTMLElement) {
  try {
    katex ??= await import('./render/katex');
    katex.renderMath(source, display, element);
  } catch (error) {
    showError(element, error);
  }
}

async function peleDiagram(source: string, element: HTMLElement, external: boolean) {
  try {
    const { renderDiagram } = await import('./render/pele');
    return await renderDiagram(source, element, external);
  } catch (error) {
    showError(element, error);
  }
}

type Lezer = typeof import('./render/lezer');
let lezer: Lezer | undefined;
let lezerLoading: Promise<Lezer> | undefined;

function lezerHighlight(info: string, code: string, ready: () => void) {
  if (lezer) return lezer.highlight(info, code, ready);
  lezerLoading ??= import('./render/lezer').then((module) => (lezer = module));
  void lezerLoading.then(ready);
  return undefined;
}
