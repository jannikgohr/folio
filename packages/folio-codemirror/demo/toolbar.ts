// A toolbar of the demo's own, drawn from the editor's `commands`
// surface: a bar above the note, or above the keyboard on a touch screen.
import {
  Bold,
  Code,
  createElement,
  Heading1,
  Heading2,
  Heading3,
  type IconNode,
  ImagePlus,
  Italic,
  Link,
  List,
  ListOrdered,
  ListTodo,
  Pilcrow,
  Redo2,
  Sigma,
  SquareCode,
  Strikethrough,
  Table,
  Undo2,
  Workflow
} from 'lucide';
import type { EditorView } from '@codemirror/view';
import type { CommandsActions, CommandsState, FolioCommand, Surface } from '../src/index';

const groups: [FolioCommand, string, IconNode][][] = [
  [
    ['undo', 'Undo', Undo2],
    ['redo', 'Redo', Redo2]
  ],
  [
    ['strong', 'Bold', Bold],
    ['em', 'Italic', Italic],
    ['strike', 'Strikethrough', Strikethrough],
    ['code', 'Code', Code],
    ['link', 'Link', Link]
  ],
  [
    ['paragraph', 'Text', Pilcrow],
    ['heading_1', 'Heading 1', Heading1],
    ['heading_2', 'Heading 2', Heading2],
    ['heading_3', 'Heading 3', Heading3]
  ],
  [
    ['bullet_list', 'Bullet list', List],
    ['numbered_list', 'Numbered list', ListOrdered],
    ['task_list', 'Task list', ListTodo]
  ],
  [
    ['code_block', 'Code block', SquareCode],
    ['math_block', 'Math block', Sigma],
    ['diagram', 'Diagram', Workflow],
    ['table', 'Table', Table],
    ['image', 'Picture', ImagePlus]
  ]
];

/** One bar for several editors: it follows the one with the focus. */
export function toolbar(bar: HTMLElement): Surface<CommandsState, CommandsActions> {
  let actions: CommandsActions | undefined;
  let owner: EditorView | undefined;
  const buttons = new Map<FolioCommand, HTMLButtonElement>();
  bar.setAttribute('role', 'toolbar');
  bar.setAttribute('aria-label', 'Formatting');
  for (const group of groups) {
    const row = document.createElement('div');
    row.className = 'group';
    for (const [command, label, node] of group) {
      const button = document.createElement('button');
      button.type = 'button';
      button.title = label;
      button.setAttribute('aria-label', label);
      button.append(createElement(node, { width: 18, height: 18, 'aria-hidden': 'true' }));
      // The editor keeps the focus, and a phone its keyboard.
      button.addEventListener('mousedown', (event) => event.preventDefault());
      button.addEventListener('click', () => actions?.run(command));
      buttons.set(command, button);
      row.append(button);
    }
    bar.append(row);
  }
  return {
    update(state, next, view) {
      if (owner && view !== owner && !view.hasFocus) return;
      owner = view;
      actions = next;
      bar.hidden = state === null;
      if (!state) return;
      for (const [command, button] of buttons) {
        button.disabled = !state[command].enabled;
        button.setAttribute('aria-pressed', String(state[command].active));
      }
    }
  };
}

/** Keep a bar at the bottom of the screen above the soft keyboard. */
export function aboveKeyboard(bar: HTMLElement) {
  const viewport = window.visualViewport;
  if (!viewport) return;
  const place = () => {
    const keyboard = window.innerHeight - viewport.height - viewport.offsetTop;
    bar.style.bottom = `${Math.max(0, keyboard)}px`;
  };
  viewport.addEventListener('resize', place);
  viewport.addEventListener('scroll', place);
  place();
}
