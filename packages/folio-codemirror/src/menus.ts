/**
 * The completion menu, the selection toolbar, the link popover and the
 * find bar. Each works out its state from the core after every change and
 * hands it to its surface. What a button does is a call into the core.
 */
import { type Extension, Facet, Prec, type Range } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, keymap } from '@codemirror/view';
import { applyAnswer, type CoreRange, type CoreTrigger, type CoreUpdate, type FolioCore, switched } from './core';
import type { FolioHost } from './host';
import { pickImages } from './files';
import { slashIcons } from './icons';
import { followLinks, linksOnClick } from './links';
import {
  type Anchor,
  anchorOf,
  type CompletionActions,
  type CompletionKind,
  type CompletionSurface,
  focused,
  type CompletionState,
  type FindActions,
  type FindOptions,
  type FindState,
  type FolioSurfaces,
  type LinkActions,
  type LinkState,
  type ToolbarActions
} from './surface';

interface Entry {
  label: string;
  detail?: string;
  icon?: string;
  run(): CoreUpdate;
  /** What the view does once the core ran it, such as asking for a
   *  picture. */
  after?(): void;
}

/** Show a surface once the layout can be read, which it cannot during an
 *  update. The text may change before then, so `range` gives the place
 *  at that time, or nothing when the surface no longer wants it. */
function measured(view: EditorView, range: () => CoreRange | undefined, show: (anchor: Anchor) => void) {
  view.requestMeasure({
    read: (view) => {
      const at = range();
      // A place that is not drawn has no coordinates. The editor stands in.
      return at && (anchorOf(view, at.from, at.to) ?? view.contentDOM.getBoundingClientRect());
    },
    write: (anchor) => anchor && show(anchor)
  });
}

class Completion {
  trigger: CoreTrigger | undefined;
  entries: Entry[] = [];
  highlight = 0;
  request = 0;
  actions: CompletionActions;
  /** The surface that shows the menu, if any. */
  shownOn: CompletionSurface | undefined;

  constructor(
    readonly view: EditorView,
    readonly core: FolioCore,
    readonly host: Required<FolioHost>,
    readonly surfaces: FolioSurfaces,
    readonly plain: CompletionSurface,
    readonly takesFiles: boolean
  ) {
    this.actions = {
      pick: (index) => this.pick(index),
      highlight: (index) => {
        this.highlight = index;
        this.draw();
      },
      dismiss: () => this.dismiss()
    };
    this.refresh();
  }

  get open() {
    return this.trigger !== undefined;
  }

  update(update: ViewUpdate) {
    if (update.docChanged || update.selectionSet || switched(update)) this.refresh();
    else if (update.focusChanged && !focused(update.view)) this.close();
    else if (update.geometryChanged && this.open) this.draw();
  }

  refresh() {
    const trigger = this.core.trigger();
    const same = trigger && this.trigger && trigger.kind === this.trigger.kind && trigger.query === this.trigger.query;
    this.trigger = trigger;
    if (!trigger) return this.close();
    if (same) return this.draw();
    this.highlight = 0;
    const request = ++this.request;
    const builtIn: Entry[] =
      trigger.kind === 'slash'
        ? this.core
            .slashItems(trigger.query)
            .filter((label) => label !== 'Image' || this.takesFiles)
            .map((label) => ({
              label,
              icon: slashIcons[label],
              run: () => this.core.commitSlash(label),
              after: label === 'Image' ? () => pickImages(this.view, this.core, this.host) : undefined
            }))
        : [];
    const offered = this.host.complete(trigger.kind, trigger.query);
    const take = (items: Awaited<typeof offered>) => {
      if (request !== this.request) return;
      this.entries = [
        ...builtIn,
        ...items.map((item) => ({
          label: item.label,
          detail: item.detail,
          icon: item.icon,
          run: () => this.core.commitTrigger(item.markdown)
        }))
      ];
      this.draw();
    };
    if (Array.isArray(offered)) take(offered);
    else {
      this.entries = builtIn;
      this.draw();
      void offered.then(take, (error) => console.error('[folio] completion failed', error));
    }
  }

  draw() {
    const trigger = this.trigger;
    if (!trigger) return;
    const entries = this.entries;
    // A change of the text finds the trigger anew.
    const at = () => (this.trigger === trigger ? { from: trigger.from, to: trigger.from } : undefined);
    measured(this.view, at, (anchor) => {
      const state: CompletionState = {
        kind: trigger.kind,
        query: trigger.query,
        items: entries.map(({ label, detail, icon }) => ({ label, detail, icon })),
        highlight: this.highlight,
        anchor
      };
      const surface = this.surfaceOf(trigger.kind);
      if (surface !== this.shownOn) this.shownOn?.update(null, this.actions, this.view);
      this.shownOn = surface;
      surface.update(state, this.actions, this.view);
    });
  }

  surfaceOf(kind: CompletionKind) {
    const { kinds } = this.surfaces.completion;
    return !kinds || kinds.includes(kind) ? this.surfaces.completion : this.plain;
  }

  step(down: boolean) {
    const count = this.entries.length;
    if (count === 0) return;
    this.highlight = (this.highlight + (down ? 1 : count - 1)) % count;
    this.draw();
  }

  pick(index: number) {
    const entry = this.entries[index];
    if (!entry) return false;
    this.close();
    applyAnswer(this.view, entry.run());
    this.view.focus();
    entry.after?.();
    return true;
  }

  dismiss() {
    this.core.dismissTrigger();
    this.close();
  }

  close() {
    this.trigger = undefined;
    this.entries = [];
    this.request++;
    this.surfaces.completion.update(null, this.actions, this.view);
    if (this.shownOn === this.plain && this.plain !== this.surfaces.completion) this.plain.update(null, this.actions, this.view);
    this.shownOn = undefined;
  }

  destroy() {
    this.close();
  }
}

class Selection {
  dragging = false;
  linkOpen = false;
  toolbarShown = false;
  /** Counts the toolbar's draws, so only the latest one shows it. */
  toolbarRequest = 0;
  toolbarActions: ToolbarActions;
  linkActions: LinkActions;

  constructor(
    readonly view: EditorView,
    readonly core: FolioCore,
    readonly surfaces: FolioSurfaces,
    readonly showToolbar: boolean
  ) {
    this.toolbarActions = {
      press: (mark) => {
        if (mark === 'link') return this.openLink();
        applyAnswer(this.view, this.core.command(mark));
      }
    };
    this.linkActions = {
      apply: (href) => {
        const trimmed = href.trim();
        if (trimmed) applyAnswer(this.view, this.core.setLink(trimmed));
        else if (this.core.linkHref() !== undefined) applyAnswer(this.view, this.core.setLink(undefined));
        this.closeLink();
      },
      remove: () => {
        applyAnswer(this.view, this.core.setLink(undefined));
        this.closeLink();
      },
      cancel: () => this.closeLink()
    };
  }

  update(update: ViewUpdate) {
    if (this.linkOpen && update.focusChanged && update.view.hasFocus) this.closeLink();
    if (this.linkOpen && update.state.readOnly) {
      // Not `closeLink`, which focuses the view in the middle of an update.
      this.linkOpen = false;
      this.surfaces.link.update(null, this.linkActions, this.view);
    }
    if (update.docChanged || update.selectionSet || update.focusChanged || update.geometryChanged || switched(update)) {
      this.drawToolbar();
    }
  }

  drawToolbar() {
    const { from, to } = this.view.state.selection.main;
    const hidden = !this.showToolbar || from === to || this.dragging || this.linkOpen || !focused(this.view);
    const buttons = hidden ? [] : this.core.toolbar();
    if (buttons.length === 0) {
      this.toolbarRequest++;
      if (this.toolbarShown) this.surfaces.toolbar.update(null, this.toolbarActions, this.view);
      this.toolbarShown = false;
      return;
    }
    const request = ++this.toolbarRequest;
    const at = () => (request === this.toolbarRequest ? this.view.state.selection.main : undefined);
    measured(this.view, at, (anchor) => {
      this.toolbarShown = true;
      this.surfaces.toolbar.update({ buttons, anchor }, this.toolbarActions, this.view);
    });
  }

  openLink() {
    const { from, to } = this.view.state.selection.main;
    const href = this.core.linkHref();
    if (this.view.state.readOnly || (from === to && href === undefined)) return false;
    this.linkOpen = true;
    this.drawToolbar();
    const at = () => (this.linkOpen ? this.view.state.selection.main : undefined);
    measured(this.view, at, (anchor) => {
      const state: LinkState = { href: href ?? '', existing: href !== undefined, anchor };
      this.surfaces.link.update(state, this.linkActions, this.view);
    });
    return true;
  }

  closeLink() {
    if (!this.linkOpen) return;
    this.linkOpen = false;
    this.surfaces.link.update(null, this.linkActions, this.view);
    this.view.focus();
  }

  destroy() {
    this.surfaces.toolbar.update(null, this.toolbarActions, this.view);
    this.surfaces.link.update(null, this.linkActions, this.view);
  }
}

const matchMark = Decoration.mark({ class: 'cm-folio-match' });
const currentMark = Decoration.mark({ class: 'cm-folio-match cm-folio-match-current' });

class Find {
  isOpen = false;
  query = '';
  replacement = '';
  options: FindOptions = { caseSensitive: false, wholeWord: false, regex: false, preserveCase: false };
  matches: CoreRange[] = [];
  current: number | undefined;
  decorations: DecorationSet = Decoration.none;
  actions: FindActions;

  constructor(
    readonly view: EditorView,
    readonly core: FolioCore,
    readonly surfaces: FolioSurfaces
  ) {
    this.actions = {
      search: (query) => {
        this.query = query;
        this.search(true);
        this.view.dispatch({});
      },
      setReplacement: (replacement) => {
        this.replacement = replacement;
      },
      setOptions: (options) => {
        this.options = { ...this.options, ...options };
        this.search(true);
        this.view.dispatch({});
      },
      step: (forward) => this.step(forward),
      replace: () => this.replace(),
      replaceAll: () => {
        if (!this.query) return;
        applyAnswer(this.view, this.core.replaceAll(this.query, this.replacement, this.options));
      },
      close: () => this.close()
    };
  }

  open(query?: string) {
    this.isOpen = true;
    if (query !== undefined) this.query = query;
    this.search(true);
    this.view.dispatch({});
  }

  /** Look again. The current match is the selected one, or the first at
   *  or behind the caret when `fromCaret`. */
  search(fromCaret: boolean) {
    this.matches = this.query ? this.core.find(this.query, this.options) : [];
    const { from, to } = this.view.state.selection.main;
    const selected = this.matches.findIndex((found) => found.from === from && found.to === to);
    if (selected >= 0) this.current = selected;
    else if (fromCaret || this.current === undefined) {
      const behind = this.matches.findIndex((found) => found.from >= from);
      this.current = this.matches.length === 0 ? undefined : behind >= 0 ? behind : 0;
    } else {
      this.current = this.matches.length === 0 ? undefined : Math.min(this.current, this.matches.length - 1);
    }
    this.decorate();
    this.draw();
  }

  decorate() {
    const ranges: Range<Decoration>[] = this.matches
      .filter((found) => found.to > found.from)
      .map((found, index) => (index === this.current ? currentMark : matchMark).range(found.from, found.to));
    this.decorations = Decoration.set(ranges, true);
  }

  draw() {
    const state: FindState | null = this.isOpen
      ? {
          query: this.query,
          replacement: this.replacement,
          options: this.options,
          matches: this.matches.length,
          current: this.current,
          readOnly: this.view.state.readOnly
        }
      : null;
    this.surfaces.find.update(state, this.actions, this.view);
  }

  update(update: ViewUpdate) {
    if (this.isOpen && switched(update)) this.draw();
    if (this.isOpen && update.docChanged) this.search(false);
    else if (this.isOpen && update.selectionSet) {
      const { from, to } = update.state.selection.main;
      const selected = this.matches.findIndex((found) => found.from === from && found.to === to);
      if (selected >= 0 && selected !== this.current) {
        this.current = selected;
        this.decorate();
        this.draw();
      }
    }
  }

  step(forward: boolean) {
    const count = this.matches.length;
    if (count === 0) return;
    const { from } = this.view.state.selection.main;
    const selected =
      this.current !== undefined &&
      this.matches[this.current].from === from &&
      this.matches[this.current].to === this.view.state.selection.main.to;
    let next: number;
    if (selected) next = (this.current! + (forward ? 1 : count - 1)) % count;
    else if (forward) next = this.current ?? 0;
    else next = ((this.current ?? 0) + count - 1) % count;
    // The selection's update makes the match the current one and redraws.
    applyAnswer(this.view, this.core.selectMatch(this.query, this.options, next));
  }

  replace() {
    const current = this.current;
    if (!this.query || current === undefined) return;
    const { from, to } = this.view.state.selection.main;
    const found = this.matches[current];
    // The first press selects the match, so it is seen before it changes.
    if (found.from !== from || found.to !== to) return this.step(true);
    applyAnswer(this.view, this.core.replaceMatch(this.query, this.replacement, this.options, current));
    this.search(true);
    if (this.current !== undefined) this.step(true);
  }

  close() {
    if (!this.isOpen) return;
    this.isOpen = false;
    this.matches = [];
    this.current = undefined;
    this.decorations = Decoration.none;
    this.draw();
    this.view.dispatch({});
    this.view.focus();
  }

  destroy() {
    this.surfaces.find.update(null, this.actions, this.view);
  }
}

/** The surfaces' controllers of an editor. */
export function menus(
  core: FolioCore,
  host: Required<FolioHost>,
  surfaces: FolioSurfaces,
  plainCompletion: CompletionSurface,
  selectionToolbar: boolean,
  takesFiles: boolean
): Extension {
  const completion = ViewPlugin.define((view) => new Completion(view, core, host, surfaces, plainCompletion, takesFiles));
  const selection = ViewPlugin.define((view) => new Selection(view, core, surfaces, selectionToolbar), {
    eventHandlers: {
      mousedown() {
        this.dragging = true;
      }
    }
  });
  const find = ViewPlugin.define((view) => new Find(view, core, surfaces), {
    decorations: (plugin) => plugin.decorations
  });
  const finish = (view: EditorView) => {
    const plugin = view.plugin(selection);
    if (plugin?.dragging) {
      plugin.dragging = false;
      plugin.drawToolbar();
    }
  };
  const menuKey = (run: (plugin: Completion) => boolean | void) => (view: EditorView) => {
    const plugin = view.plugin(completion);
    if (!plugin?.open) return false;
    return run(plugin) !== false;
  };
  return [
    completion,
    selection,
    find,
    followLinks(core, host, (view) => view.state.facet(linksOnClick)),
    EditorView.domEventHandlers({
      mouseup: (_event, view) => void setTimeout(() => finish(view))
    }),
    Prec.highest(
      keymap.of([
        { key: 'ArrowDown', run: menuKey((plugin) => plugin.step(true)) },
        { key: 'ArrowUp', run: menuKey((plugin) => plugin.step(false)) },
        { key: 'Enter', run: menuKey((plugin) => plugin.pick(plugin.highlight)) },
        { key: 'Tab', run: menuKey((plugin) => plugin.pick(plugin.highlight)) },
        { key: 'Escape', run: menuKey((plugin) => plugin.dismiss()) }
      ])
    ),
    keymap.of([
      {
        key: 'Escape',
        run: (view) => {
          const plugin = view.plugin(find);
          if (!plugin?.isOpen) return false;
          plugin.close();
          return true;
        }
      }
    ]),
    controllers.of({ completion, find, selection })
  ];
}

/** Where commands find the controllers, so a host can run them from its
 *  own buttons. */
interface Controllers {
  completion: ViewPlugin<Completion>;
  find: ViewPlugin<Find>;
  selection: ViewPlugin<Selection>;
}

const controllers = Facet.define<Controllers, Controllers | undefined>({ combine: (values) => values[0] });

/** Run a key of the main editor's menus that came to an editor inside it,
 *  such as a table cell's. Returns whether it did something. */
export function passKey(view: EditorView, key: string): boolean {
  if (key === 'Mod-k') return openLink(view);
  if (key === 'Mod-f') return openFind(view);
  const plugins = view.state.facet(controllers);
  const completion = plugins && view.plugin(plugins.completion);
  if (!completion?.open) return false;
  if (key === 'ArrowDown' || key === 'ArrowUp') completion.step(key === 'ArrowDown');
  else if (key === 'Enter' || key === 'Tab') completion.pick(completion.highlight);
  else if (key === 'Escape') completion.dismiss();
  else return false;
  return true;
}

/** Open the link popover for the selection or the link at the caret. */
export function openLink(view: EditorView): boolean {
  const plugins = view.state.facet(controllers);
  return (plugins && view.plugin(plugins.selection)?.openLink()) ?? false;
}

/** Open the find bar, with the selected text as the query. */
export function openFind(view: EditorView): boolean {
  const plugins = view.state.facet(controllers);
  const find = plugins && view.plugin(plugins.find);
  if (!find) return false;
  const { from, to } = view.state.selection.main;
  const selected = view.state.sliceDoc(from, to);
  find.open(selected && !selected.includes('\n') ? selected : undefined);
  return true;
}

export const menuTheme = EditorView.baseTheme({
  '.cm-folio-match': { background: 'var(--folio-match, rgba(250, 204, 21, 0.35))' },
  '.cm-folio-match-current': { background: 'var(--folio-match-current, rgba(249, 115, 22, 0.45))' }
});
