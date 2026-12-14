/**
 * Menus, toolbars and bars as surfaces. The editor works out what a
 * surface shows and what its buttons do. A surface only draws: the
 * package has plain defaults, and a host such as mindstream-notes hands in
 * its own to draw them with its components.
 */
import type { EditorView } from '@codemirror/view';

/** Where a surface stands: a rectangle in the coordinates of the window,
 *  such as the caret or the selection. */
export interface Anchor {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Draws one kind of surface. `update` gets `null` when the surface
 *  closes. */
export interface Surface<State, Actions> {
  update(state: State | null, actions: Actions, view: EditorView): void;
  destroy?(): void;
}

export type CompletionKind = 'wikilink' | 'mention' | 'slash';

/** An item a host offers for `[[`, `@` or `/`. Picking it puts its
 *  Markdown in the place of the trigger. */
export interface CompletionItem {
  label: string;
  /** A second line, such as a note's folder. */
  detail?: string;
  /** The name of a Lucide icon to show in front of the label. */
  icon?: string;
  markdown: string;
}

export interface CompletionState {
  kind: CompletionKind;
  query: string;
  items: { label: string; detail?: string; icon?: string }[];
  /** The item Enter picks. */
  highlight: number;
  anchor: Anchor;
}

export interface CompletionActions {
  pick(index: number): void;
  highlight(index: number): void;
  dismiss(): void;
}

/** Draws the completion menu. With `kinds` it draws only those, and
 *  Folio's own menu draws the rest. */
export interface CompletionSurface extends Surface<CompletionState, CompletionActions> {
  kinds?: readonly CompletionKind[];
}

export interface ToolbarButton {
  /** The mark it toggles: `strong`, `em`, `strike`, `code` or `link`. */
  mark: string;
  label: string;
  /** All of the selection has the mark. */
  active: boolean;
}

export interface ToolbarState {
  buttons: ToolbarButton[];
  anchor: Anchor;
}

export interface ToolbarActions {
  /** Toggle a mark, or open the link popover for `link`. */
  press(mark: string): void;
}

export interface LinkState {
  /** The address the link has now, empty for a new link. */
  href: string;
  /** There is a link already, so it can be taken away. */
  existing: boolean;
  anchor: Anchor;
}

export interface LinkActions {
  apply(href: string): void;
  remove(): void;
  cancel(): void;
}

export interface FindOptions {
  caseSensitive: boolean;
  wholeWord: boolean;
  regex: boolean;
  preserveCase: boolean;
}

export interface FindState {
  query: string;
  replacement: string;
  options: FindOptions;
  matches: number;
  /** The index of the current match, if any. */
  current?: number;
  /** The note can't be changed, so there is nothing to replace. */
  readOnly: boolean;
}

export interface FindActions {
  search(query: string): void;
  setReplacement(replacement: string): void;
  setOptions(options: Partial<FindOptions>): void;
  step(forward: boolean): void;
  replace(): void;
  replaceAll(): void;
  close(): void;
}

export interface TableMenuState {
  axis: 'row' | 'column';
  /** `icon` is the name of a Lucide icon. */
  items: { action: string; label: string; icon?: string }[];
  anchor: Anchor;
}

export interface TableMenuActions {
  run(action: string): void;
  close(): void;
}

export interface LanguageState {
  /** The language the code block has now, empty for plain text. */
  language: string;
  /** What the picker offers: a name to show and the language it gives the
   *  block, empty for plain text. */
  languages: { label: string; language: string }[];
  anchor: Anchor;
}

export interface LanguageActions {
  /** Give the block this language, or plain text for an empty one. */
  apply(language: string): void;
  close(): void;
}

/** A button of the host's own toolbar. A mark's button has the mark's
 *  name, `link` opens the link popover and `image` asks for a picture
 *  file for the host's `storeFile`. */
export type FolioCommand =
  | 'undo'
  | 'redo'
  | 'strong'
  | 'em'
  | 'strike'
  | 'code'
  | 'link'
  | 'paragraph'
  | 'heading_1'
  | 'heading_2'
  | 'heading_3'
  | 'heading_4'
  | 'heading_5'
  | 'heading_6'
  | 'bullet_list'
  | 'numbered_list'
  | 'task_list'
  | 'code_block'
  | 'math_block'
  | 'diagram'
  | 'table'
  | 'image';

/** Whether a button applies at the caret, and whether what it stands for
 *  is there: the mark, the kind of block, the link. */
export interface CommandState {
  enabled: boolean;
  active: boolean;
}

export type CommandsState = Record<FolioCommand, CommandState>;

export interface CommandsActions {
  /** Press a button. One that turns the block into a kind it has turns
   *  it back into a paragraph. One that puts a block in takes the place
   *  of an empty paragraph or follows the block. */
  run(command: FolioCommand): void;
}

/** The surfaces of an editor. A host replaces any of them. */
export interface FolioSurfaces {
  completion: CompletionSurface;
  toolbar: Surface<ToolbarState, ToolbarActions>;
  link: Surface<LinkState, LinkActions>;
  find: Surface<FindState, FindActions>;
  tableMenu: Surface<TableMenuState, TableMenuActions>;
  language: Surface<LanguageState, LanguageActions>;
  /** The host's own toolbars, such as a bar above the note or above the
   *  keyboard. The package draws none, and works out their state only for
   *  a host that passes this. */
  commands?: Surface<CommandsState, CommandsActions>;
}

/** An editor inside the main one, such as the editor of a table cell, and
 *  where its text starts in the main editor's text. */
export interface SubView {
  view: EditorView;
  base(): number;
}

/** The editor inside each main editor that has the caret, if any. */
export const subViews = new WeakMap<EditorView, SubView>();

/** Whether the main editor or the editor inside it has the focus. */
export function focused(view: EditorView) {
  return view.hasFocus || (subViews.get(view)?.view.hasFocus ?? false);
}

export function anchorOf(main: EditorView, from: number, to = from): Anchor | null {
  // A place in the editor inside is measured there.
  let view = main;
  const sub = subViews.get(main);
  if (sub) {
    const base = sub.base();
    const length = sub.view.state.doc.length;
    if (from >= base && to <= base + length) [view, from, to] = [sub.view, from - base, to - base];
  }
  const start = view.coordsAtPos(from, 1);
  const end = to === from ? start : view.coordsAtPos(to, -1);
  if (!start || !end) return null;
  return {
    left: Math.min(start.left, end.left),
    right: Math.max(start.right, end.right),
    top: Math.min(start.top, end.top),
    bottom: Math.max(start.bottom, end.bottom)
  };
}
