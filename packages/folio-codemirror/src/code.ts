/**
 * The tools of a code block: a button that names its language and opens
 * the language picker, and one that copies its code.
 */
import { EditorView, ViewPlugin, type ViewUpdate, WidgetType } from '@codemirror/view';
import { applyAnswer, type FolioCore } from './core';
import { icon } from './icons';
import { inner } from './looks';
import type { Anchor, FolioSurfaces, LanguageActions, LanguageState } from './surface';

let named: Promise<LanguageState['languages']> | undefined;

/** Plain text and Mermaid, then the languages CodeMirror knows. */
function languages() {
  named ??= import('./render/lezer').then(({ languageNames }) => [
    { label: 'Plain text', language: '' },
    { label: 'Mermaid', language: 'mermaid' },
    ...languageNames()
  ]);
  return named;
}

/** The code block that starts at `at`. */
function blockAt(core: FolioCore, at: number) {
  return core.view(at, at).blocks.find((block) => block.kind === 'code_block' && block.from === at);
}

/** Opens the language picker for one code block at a time and gives the
 *  block what the user picks. */
class Picker {
  at: number | undefined;
  actions: LanguageActions;

  constructor(
    readonly view: EditorView,
    readonly core: FolioCore,
    readonly surfaces: FolioSurfaces
  ) {
    this.actions = {
      apply: (language) => {
        const block = this.at === undefined ? undefined : blockAt(core, this.at);
        if (block) {
          // Words behind the language stay. Without a language they would
          // be read as one.
          const rest = (block.info ?? '').trim().replace(/^\S*/, '');
          const info = language.trim() && `${language.trim()}${rest}`;
          applyAnswer(this.view, core.setCodeInfo(block.from, info));
        }
        this.close();
      },
      close: () => this.close()
    };
  }

  update(update: ViewUpdate) {
    if (this.at === undefined) return;
    if (update.focusChanged && update.view.hasFocus) this.close();
    else if (update.docChanged) this.at = update.changes.mapPos(this.at);
  }

  async open(at: number, language: string, anchor: Anchor) {
    this.at = at;
    const offered = await languages();
    if (this.at !== at) return;
    this.surfaces.language.update({ language, languages: offered, anchor }, this.actions, this.view);
  }

  close() {
    if (this.at === undefined) return;
    this.at = undefined;
    this.surfaces.language.update(null, this.actions, this.view);
    // A picker that had the focus took it along. Focus that went elsewhere
    // stays there.
    const { activeElement, body } = this.view.dom.ownerDocument;
    if (!activeElement || activeElement === body) this.view.focus();
  }

  destroy() {
    this.surfaces.language.update(null, this.actions, this.view);
  }
}

function button(className: string, title: string) {
  const made = document.createElement('button');
  made.type = 'button';
  made.className = `cm-folio-code-tool ${className}`;
  made.title = title;
  // The caret stays where it is.
  made.addEventListener('mousedown', (event) => {
    event.preventDefault();
    event.stopPropagation();
  });
  return made;
}

/** The language of a code block the user can't change. */
function label() {
  const made = document.createElement('span');
  made.className = 'cm-folio-code-label cm-folio-code-language';
  return made;
}

/** The buttons in the corner of a code block. */
class Tools extends WidgetType {
  constructor(
    readonly language: string,
    readonly readOnly: boolean,
    readonly core: FolioCore,
    readonly picker: ViewPlugin<Picker>
  ) {
    super();
  }
  eq(other: Tools) {
    return other.language === this.language && other.readOnly === this.readOnly;
  }
  toDOM(view: EditorView) {
    const tools = document.createElement('span');
    tools.className = 'cm-folio-code-tools';
    const language = this.readOnly ? label() : button('cm-folio-code-language', 'Language');
    language.append(this.language || 'Plain text');
    if (!this.readOnly) {
      language.append(icon('chevron-down')!);
      language.addEventListener('click', () => {
        const rect = language.getBoundingClientRect();
        const anchor = { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
        void view.plugin(this.picker)?.open(view.posAtDOM(tools), this.language, anchor);
      });
    }
    const copy = button('cm-folio-code-copy', 'Copy code');
    copy.setAttribute('aria-label', copy.title);
    copy.append(icon('copy')!);
    copy.addEventListener('click', async () => {
      const block = blockAt(this.core, view.posAtDOM(tools));
      if (!block) return;
      const { from, to } = inner(view.state.doc, block);
      await navigator.clipboard.writeText(view.state.sliceDoc(from, to));
      copy.replaceChildren(icon('check')!);
      setTimeout(() => copy.replaceChildren(icon('copy')!), 1500);
    });
    tools.append(language, copy);
    return tools;
  }
}

/** The picker of an editor, and the tools a code block with a language
 *  shows. */
export function codeTools(core: FolioCore, surfaces: FolioSurfaces) {
  const picker = ViewPlugin.define((view) => new Picker(view, core, surfaces));
  return {
    picker,
    tools: (language: string, readOnly: boolean) => new Tools(language, readOnly, core, picker)
  };
}

export const codeTheme = EditorView.baseTheme({
  '.cm-folio-code-tools': {
    position: 'absolute',
    top: '0.45em',
    right: '0.4em',
    display: 'flex',
    gap: '2px',
    fontSize: '0.8em',
    lineHeight: '1.5',
    opacity: '0.55',
    userSelect: 'none'
  },
  '.cm-folio-code-tools:hover, .cm-folio-code-tools:focus-within': { opacity: '1' },
  '.cm-folio-code-tool': {
    display: 'inline-flex',
    alignItems: 'center',
    gap: '2px',
    font: 'inherit',
    border: 'none',
    background: 'transparent',
    color: 'inherit',
    padding: '1px 5px',
    borderRadius: '4px',
    cursor: 'pointer'
  },
  '.cm-folio-code-label': { display: 'inline-flex', alignItems: 'center', padding: '1px 5px' },
  '.cm-folio-code-tool:hover': { background: 'var(--folio-highlight, rgba(37, 99, 235, 0.12))' },
  '.cm-folio-code-tool .cm-folio-icon': { width: '1.1em', height: '1.1em' }
});
