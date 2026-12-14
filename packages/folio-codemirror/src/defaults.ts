/**
 * Plain surfaces, drawn with the DOM into the editor. A host with its own
 * components replaces them. They are styled with `--folio-*` variables.
 */
import { EditorView } from '@codemirror/view';
import { icon } from './icons';
import type {
  Anchor,
  CompletionActions,
  CompletionState,
  FindActions,
  FindOptions,
  FindState,
  FolioSurfaces,
  LanguageActions,
  LanguageState,
  LinkActions,
  LinkState,
  Surface,
  TableMenuActions,
  TableMenuState,
  ToolbarActions,
  ToolbarState
} from './surface';

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string
): HTMLElementTagNameMap[K] {
  const made = document.createElement(tag);
  made.className = className;
  if (text !== undefined) made.textContent = text;
  return made;
}

/** A box that floats in the editor, next to an anchor. It goes on the side
 *  it prefers when it fits there, else on the side with more room, and it
 *  stays inside the window. A box taller than the room scrolls. */
class Floating {
  box: HTMLElement;
  constructor(className: string) {
    this.box = element('div', `cm-folio-floating ${className}`);
    // A press on a surface keeps the focus where it is.
    this.box.addEventListener('mousedown', (event) => {
      if (!(event.target instanceof HTMLInputElement)) event.preventDefault();
    });
  }
  show(view: EditorView, anchor: Anchor, above: boolean) {
    const gap = 6;
    const margin = 8;
    if (!this.box.isConnected) view.dom.appendChild(this.box);
    this.box.style.maxHeight = '';
    const frameWindow = view.dom.ownerDocument.defaultView!;
    const screen = { width: frameWindow.visualViewport?.width ?? frameWindow.innerWidth, height: frameWindow.visualViewport?.height ?? frameWindow.innerHeight };
    const frame = view.dom.getBoundingClientRect();
    const { offsetWidth: width, offsetHeight: height } = this.box;
    const room = { above: anchor.top - gap - margin, below: screen.height - anchor.bottom - gap - margin };
    const fits = height <= (above ? room.above : room.below);
    const up = fits ? above : room.above > room.below;
    const space = Math.max(up ? room.above : room.below, 80);
    if (height > space) this.box.style.maxHeight = `${space}px`;
    const shown = Math.min(height, space);
    const top = up ? anchor.top - gap - shown : anchor.bottom + gap;
    const left = Math.max(margin, Math.min(anchor.left, screen.width - width - margin));
    this.box.style.top = `${top - frame.top}px`;
    this.box.style.left = `${left - frame.left}px`;
  }
  hide() {
    this.box.remove();
  }
}

class CompletionMenu implements Surface<CompletionState, CompletionActions> {
  floating = new Floating('cm-folio-menu');
  update(state: CompletionState | null, actions: CompletionActions, view: EditorView) {
    if (!state) return this.floating.hide();
    const list = this.floating.box;
    list.replaceChildren();
    list.setAttribute('role', 'listbox');
    if (state.items.length === 0) {
      list.appendChild(element('div', 'cm-folio-menu-empty', 'Nothing found'));
    }
    state.items.forEach((item, index) => {
      const option = element('div', 'cm-folio-menu-item');
      option.setAttribute('role', 'option');
      option.setAttribute('aria-selected', String(index === state.highlight));
      const glyph = icon(item.icon);
      if (glyph) option.appendChild(glyph);
      const text = element('span', 'cm-folio-menu-text');
      text.appendChild(element('span', 'cm-folio-menu-label', item.label));
      if (item.detail) text.appendChild(element('span', 'cm-folio-menu-detail', item.detail));
      option.appendChild(text);
      option.addEventListener('mousemove', () => {
        if (index !== state.highlight) actions.highlight(index);
      });
      option.addEventListener('click', () => actions.pick(index));
      list.appendChild(option);
    });
    this.floating.show(view, state.anchor, false);
    list.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest' });
  }
  destroy() {
    this.floating.hide();
  }
}

class Toolbar implements Surface<ToolbarState, ToolbarActions> {
  floating = new Floating('cm-folio-toolbar');
  update(state: ToolbarState | null, actions: ToolbarActions, view: EditorView) {
    if (!state) return this.floating.hide();
    const bar = this.floating.box;
    bar.replaceChildren();
    bar.setAttribute('role', 'toolbar');
    for (const button of state.buttons) {
      const press = element('button', `cm-folio-tool cm-folio-tool-${button.mark}`, button.label);
      press.type = 'button';
      press.setAttribute('aria-pressed', String(button.active));
      press.addEventListener('click', () => actions.press(button.mark));
      bar.appendChild(press);
    }
    this.floating.show(view, state.anchor, true);
  }
  destroy() {
    this.floating.hide();
  }
}

class LinkPopover implements Surface<LinkState, LinkActions> {
  floating = new Floating('cm-folio-link');
  input = element('input', 'cm-folio-input');
  open = false;
  update(state: LinkState | null, actions: LinkActions, view: EditorView) {
    if (!state) {
      this.open = false;
      return this.floating.hide();
    }
    const box = this.floating.box;
    box.replaceChildren();
    this.input.placeholder = 'https://';
    this.input.setAttribute('aria-label', 'Link address');
    if (!this.open) this.input.value = state.href;
    this.input.onkeydown = (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        actions.apply(this.input.value);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        actions.cancel();
      } else if (event.key === 'Delete' && state.existing && this.input.value === '') {
        event.preventDefault();
        actions.remove();
      }
    };
    box.appendChild(this.input);
    const apply = element('button', 'cm-folio-tool', 'Apply');
    apply.type = 'button';
    apply.addEventListener('click', () => actions.apply(this.input.value));
    box.appendChild(apply);
    if (state.existing) {
      const remove = element('button', 'cm-folio-tool', 'Remove');
      remove.type = 'button';
      remove.addEventListener('click', () => actions.remove());
      box.appendChild(remove);
    }
    this.floating.show(view, state.anchor, false);
    if (!this.open) {
      this.open = true;
      this.input.focus();
      this.input.select();
    }
  }
  destroy() {
    this.floating.hide();
  }
}

const optionLabels: [keyof FindOptions, string, string][] = [
  ['caseSensitive', 'Aa', 'Match case'],
  ['wholeWord', 'W', 'Whole word'],
  ['regex', '.*', 'Regular expression'],
  ['preserveCase', 'AB', 'Keep the case when replacing']
];

class FindBar implements Surface<FindState, FindActions> {
  bar = element('div', 'cm-folio-find');
  query = element('input', 'cm-folio-input');
  replacement = element('input', 'cm-folio-input');
  replaceRow = element('div', 'cm-folio-find-row');
  count = element('span', 'cm-folio-find-count');
  options = element('span', 'cm-folio-find-options');
  open = false;
  actions?: FindActions;

  constructor() {
    this.query.placeholder = 'Find';
    this.query.setAttribute('aria-label', 'Find');
    this.replacement.placeholder = 'Replace';
    this.replacement.setAttribute('aria-label', 'Replace');
    this.query.addEventListener('input', () => this.actions?.search(this.query.value));
    this.replacement.addEventListener('input', () => this.actions?.setReplacement(this.replacement.value));
    this.query.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        this.actions?.step(!event.shiftKey);
      } else if (event.key === 'Tab' && !event.shiftKey && !this.replaceRow.hidden) {
        event.preventDefault();
        this.replacement.focus();
      }
    });
    this.replacement.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        if (event.ctrlKey || event.metaKey) this.actions?.replaceAll();
        else this.actions?.replace();
      } else if (event.key === 'Tab' && event.shiftKey) {
        event.preventDefault();
        this.query.focus();
      }
    });
    this.bar.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        this.actions?.close();
      }
    });
    const button = (label: string, title: string, run: () => void) => {
      const press = element('button', 'cm-folio-tool', label);
      press.type = 'button';
      press.title = title;
      press.addEventListener('click', run);
      return press;
    };
    const find = element('div', 'cm-folio-find-row');
    find.append(
      this.query,
      this.count,
      this.options,
      button('↑', 'Previous match', () => this.actions?.step(false)),
      button('↓', 'Next match', () => this.actions?.step(true)),
      button('×', 'Close', () => this.actions?.close())
    );
    this.replaceRow.append(
      this.replacement,
      button('Replace', 'Replace this match', () => this.actions?.replace()),
      button('All', 'Replace every match', () => this.actions?.replaceAll())
    );
    this.bar.setAttribute('role', 'search');
    this.bar.append(find, this.replaceRow);
  }

  update(state: FindState | null, actions: FindActions, view: EditorView) {
    this.actions = actions;
    if (!state) {
      this.open = false;
      this.bar.remove();
      return;
    }
    if (!this.bar.isConnected) view.dom.appendChild(this.bar);
    if (this.query.value !== state.query) this.query.value = state.query;
    if (this.replacement.value !== state.replacement) this.replacement.value = state.replacement;
    this.replaceRow.hidden = state.readOnly;
    this.count.textContent =
      state.query === '' ? '' : `${state.current === undefined ? 0 : state.current + 1} of ${state.matches}`;
    this.options.replaceChildren(
      ...optionLabels.map(([key, label, title]) => {
        const press = element('button', 'cm-folio-tool', label);
        press.type = 'button';
        press.title = title;
        press.setAttribute('aria-pressed', String(state.options[key]));
        press.addEventListener('click', () => actions.setOptions({ [key]: !state.options[key] }));
        return press;
      })
    );
    if (!this.open) {
      this.open = true;
      this.query.focus();
      this.query.select();
    }
  }
  destroy() {
    this.bar.remove();
  }
}

class TableMenu implements Surface<TableMenuState, TableMenuActions> {
  floating = new Floating('cm-folio-menu');
  update(state: TableMenuState | null, actions: TableMenuActions, view: EditorView) {
    if (!state) return this.floating.hide();
    const list = this.floating.box;
    list.replaceChildren();
    list.setAttribute('role', 'menu');
    for (const item of state.items) {
      const entry = element('div', 'cm-folio-menu-item');
      const glyph = icon(item.icon);
      if (glyph) entry.appendChild(glyph);
      entry.appendChild(element('span', 'cm-folio-menu-label', item.label));
      entry.setAttribute('role', 'menuitem');
      entry.addEventListener('click', () => actions.run(item.action));
      list.appendChild(entry);
    }
    this.floating.show(view, state.anchor, false);
  }
  destroy() {
    this.floating.hide();
  }
}

/** The languages that match a query: an exact match first, then those
 *  that start with it, then those that hold it. */
function matching(languages: LanguageState['languages'], query: string) {
  const wanted = query.trim().toLowerCase();
  const rank = ({ label, language }: LanguageState['languages'][number]) => {
    const names = [label.toLowerCase(), language];
    if (names.includes(wanted)) return 0;
    if (names.some((name) => name.startsWith(wanted))) return 1;
    return names.some((name) => name.includes(wanted)) ? 2 : 3;
  };
  return languages
    .map((item) => ({ item, rank: rank(item) }))
    .filter(({ rank }) => rank < 3)
    .sort((a, b) => a.rank - b.rank)
    .map(({ item }) => item);
}

/** A field for the language with the matching ones under it. Enter takes
 *  the highlighted one, or what is typed when none matches. */
class LanguagePicker implements Surface<LanguageState, LanguageActions> {
  floating = new Floating('cm-folio-language');
  input = element('input', 'cm-folio-input');
  list = element('div', 'cm-folio-language-list');
  state?: LanguageState;
  actions?: LanguageActions;
  shown: LanguageState['languages'] = [];
  highlight = 0;

  constructor() {
    this.input.placeholder = 'Language';
    this.input.setAttribute('aria-label', 'Language');
    this.list.setAttribute('role', 'listbox');
    this.floating.box.append(this.input, this.list);
    this.input.addEventListener('input', () => {
      this.highlight = 0;
      this.draw();
    });
    this.input.addEventListener('keydown', (event) => {
      const count = this.shown.length;
      if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && count > 0) {
        event.preventDefault();
        this.highlight = (this.highlight + (event.key === 'ArrowDown' ? 1 : count - 1)) % count;
        this.draw();
      } else if (event.key === 'Enter') {
        event.preventDefault();
        this.actions?.apply(this.shown[this.highlight]?.language ?? this.input.value);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        this.actions?.close();
      }
    });
    // Where the focus went is known once it got there.
    this.input.addEventListener('blur', () =>
      setTimeout(() => {
        if (this.state && document.activeElement !== this.input) this.actions?.close();
      })
    );
  }

  update(state: LanguageState | null, actions: LanguageActions, view: EditorView) {
    this.actions = actions;
    const opening = !this.state;
    this.state = state ?? undefined;
    if (!state) return this.floating.hide();
    if (opening) {
      this.input.value = state.language;
      this.highlight = 0;
    }
    this.draw();
    this.floating.show(view, state.anchor, false);
    if (opening) {
      this.input.focus();
      this.input.select();
    }
  }

  draw() {
    if (!this.state) return;
    // The field holds the block's language when it opens, which shows them
    // all with that one first.
    const query = this.input.value === this.state.language ? '' : this.input.value;
    this.shown = matching(this.state.languages, query);
    if (query === '') {
      const current = this.shown.findIndex((item) => item.language === this.state!.language);
      if (current > 0) this.shown.unshift(...this.shown.splice(current, 1));
    }
    this.list.replaceChildren(
      ...this.shown.map((item, index) => {
        const option = element('div', 'cm-folio-menu-item', item.label);
        option.setAttribute('role', 'option');
        option.setAttribute('aria-selected', String(index === this.highlight));
        option.addEventListener('mousemove', () => {
          if (index === this.highlight) return;
          this.highlight = index;
          this.draw();
        });
        option.addEventListener('click', () => this.actions?.apply(item.language));
        return option;
      })
    );
    this.list.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest' });
  }

  destroy() {
    this.floating.hide();
  }
}

/** A fresh set of the plain surfaces, for one editor. */
export function defaultSurfaces(): FolioSurfaces {
  return {
    completion: new CompletionMenu(),
    toolbar: new Toolbar(),
    link: new LinkPopover(),
    find: new FindBar(),
    tableMenu: new TableMenu(),
    language: new LanguagePicker()
  };
}

export const surfaceTheme = EditorView.baseTheme({
  '.cm-folio-floating': {
    position: 'absolute',
    zIndex: '20',
    background: 'var(--folio-surface, #fff)',
    color: 'var(--folio-surface-text, inherit)',
    border: '1px solid var(--folio-border, rgba(127, 127, 127, 0.3))',
    borderRadius: '6px',
    boxShadow: '0 4px 16px rgba(0, 0, 0, 0.12)',
    fontSize: '0.9rem'
  },
  '&dark .cm-folio-floating, &dark .cm-folio-find': { background: 'var(--folio-surface, #1f1f1f)' },
  '.cm-folio-menu': {
    minWidth: '12em',
    maxHeight: '18em',
    overflowY: 'auto',
    padding: '4px',
    boxSizing: 'border-box'
  },
  '.cm-folio-menu-item': {
    padding: '4px 8px',
    borderRadius: '4px',
    cursor: 'pointer',
    display: 'flex',
    alignItems: 'center',
    gap: '8px'
  },
  '.cm-folio-menu-text': { display: 'flex', flexDirection: 'column', minWidth: '0' },
  '.cm-folio-icon': { flex: 'none', opacity: '0.75' },
  '.cm-folio-menu-item[aria-selected="true"], .cm-folio-menu-item[role="menuitem"]:hover': {
    background: 'var(--folio-highlight, rgba(37, 99, 235, 0.12))'
  },
  '.cm-folio-language': {
    display: 'flex',
    flexDirection: 'column',
    gap: '4px',
    width: '14em',
    maxHeight: '20em',
    padding: '4px',
    boxSizing: 'border-box'
  },
  '.cm-folio-language .cm-folio-input': { flex: 'none' },
  '.cm-folio-language-list': { overflowY: 'auto', minHeight: '0' },
  '.cm-folio-menu-detail': { fontSize: '0.8em', opacity: '0.6' },
  '.cm-folio-menu-empty': { padding: '4px 8px', opacity: '0.6' },
  '.cm-folio-toolbar, .cm-folio-link': { display: 'flex', gap: '2px', padding: '3px' },
  '.cm-folio-tool': {
    font: 'inherit',
    border: 'none',
    background: 'transparent',
    color: 'inherit',
    padding: '2px 8px',
    borderRadius: '4px',
    cursor: 'pointer',
    minWidth: '2em'
  },
  '.cm-folio-tool:hover': { background: 'var(--folio-highlight, rgba(37, 99, 235, 0.12))' },
  '.cm-folio-tool[aria-pressed="true"]': {
    background: 'var(--folio-active, rgba(37, 99, 235, 0.22))'
  },
  '.cm-folio-tool-strong': { fontWeight: '700' },
  '.cm-folio-tool-em': { fontStyle: 'italic' },
  '.cm-folio-tool-strike': { textDecoration: 'line-through' },
  '.cm-folio-tool-code': { fontFamily: 'var(--folio-mono, ui-monospace, monospace)' },
  '.cm-folio-input': {
    font: 'inherit',
    padding: '3px 6px',
    border: '1px solid var(--folio-border, rgba(127, 127, 127, 0.3))',
    borderRadius: '4px',
    background: 'transparent',
    color: 'inherit',
    minWidth: '0',
    flex: '1'
  },
  '.cm-folio-find': {
    position: 'absolute',
    top: '6px',
    right: '6px',
    zIndex: '20',
    display: 'flex',
    flexDirection: 'column',
    gap: '4px',
    padding: '6px',
    width: 'min(28em, calc(100% - 12px))',
    boxSizing: 'border-box',
    background: 'var(--folio-surface, #fff)',
    border: '1px solid var(--folio-border, rgba(127, 127, 127, 0.3))',
    borderRadius: '6px',
    boxShadow: '0 4px 16px rgba(0, 0, 0, 0.12)',
    fontSize: '0.85rem'
  },
  '.cm-folio-find-row': { display: 'flex', gap: '2px', alignItems: 'center' },
  '.cm-folio-find-row[hidden]': { display: 'none' },
  '.cm-folio-find-count': { fontSize: '0.85em', opacity: '0.6', padding: '0 4px', whiteSpace: 'nowrap' },
  '.cm-folio-find-options': { display: 'flex' }
});
