/**
 * The host's own toolbars. The core says what each button does and
 * whether it applies at the caret, and this hands that to the host's
 * `commands` surface after every change.
 */
import { EditorView, ViewPlugin, type ViewUpdate } from '@codemirror/view';
import { applyAnswer, type FolioCore, switched } from './core';
import { insertFiles } from './files';
import type { FolioHost } from './host';
import { redraw } from './looks';
import { openFind, openLink } from './menus';
import { type CommandsActions, type CommandsState, focused, type Surface } from './surface';

/** The keys of undo, redo and the marks, and the core commands they run.
 *  They work in a table cell's editor too. */
export const editKeys = [
  ['Mod-z', 'undo'],
  ['Mod-y', 'redo'],
  ['Mod-Shift-z', 'redo'],
  ['Mod-b', 'strong'],
  ['Mod-i', 'em'],
  ['Mod-e', 'code'],
  ['Mod-Shift-x', 'strike']
] as const;

/** The other keys Folio binds outside a menu, and the names `runCore`
 *  takes for what they do. With `hostKeys` Folio leaves these and
 *  `editKeys` to the host. */
export const fixedKeys = [
  ['Mod-Enter', 'exit'],
  ['Mod-Shift-Enter', 'open_above'],
  ['Mod-ArrowUp', 'move_up'],
  ['Mod-ArrowDown', 'move_down'],
  ['Mod-k', 'link'],
  ['Mod-f', 'find']
] as const;

/** Run a command or a toolbar button of the core by its name and show
 *  the answer, or open the link popover or the find bar. Answers whether
 *  the note or the selection changed, or the surface opened. */
export function runCore(view: EditorView, core: FolioCore, name: string): boolean {
  if (name === 'link') return openLink(view);
  if (name === 'find') return openFind(view);
  const version = core.version();
  const { anchor, head } = view.state.selection.main;
  const update = core.run(name);
  applyAnswer(view, update);
  return update.changes.length > 0 || core.version() !== version || update.anchor !== anchor || update.head !== head;
}

class Commands {
  shown = '';
  actions: CommandsActions;

  constructor(
    readonly view: EditorView,
    readonly core: FolioCore,
    readonly host: Required<FolioHost>,
    readonly takesFiles: boolean,
    readonly surface: Surface<CommandsState, CommandsActions>
  ) {
    this.actions = { run: (command) => this.run(command) };
    this.draw();
  }

  update(update: ViewUpdate) {
    // A bar that serves several editors takes the focused one's actions.
    if (update.focusChanged && focused(update.view)) this.shown = '';
    const asked = update.transactions.some((tr) => tr.effects.some((effect) => effect.is(redraw)));
    if (update.docChanged || update.selectionSet || switched(update) || asked || !this.shown) this.draw();
  }

  draw() {
    const tools = this.core.tools();
    const state = {
      ...tools,
      image: { enabled: this.takesFiles && tools.image.enabled, active: false }
    } as CommandsState;
    const shown = JSON.stringify(state);
    if (shown === this.shown) return;
    this.shown = shown;
    this.surface.update(state, this.actions, this.view);
  }

  run(command: string) {
    if (command === 'link') return void openLink(this.view);
    if (command === 'image') return this.pickImage();
    runCore(this.view, this.core, command);
    if (!focused(this.view)) this.view.focus();
  }

  pickImage() {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = 'image/*';
    input.multiple = true;
    input.addEventListener('change', () => {
      void insertFiles(this.view, this.core, this.host, Array.from(input.files ?? []));
    });
    input.click();
  }

  destroy() {
    this.surface.update(null, this.actions, this.view);
  }
}

export function commands(
  core: FolioCore,
  host: Required<FolioHost>,
  takesFiles: boolean,
  surface: Surface<CommandsState, CommandsActions> | undefined
) {
  if (!surface) return [];
  return ViewPlugin.define((view) => new Commands(view, core, host, takesFiles, surface));
}
