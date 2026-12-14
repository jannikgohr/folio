/**
 * Icons for the items of the plain menus and for callouts, from Lucide.
 * The core and the menus' states name an icon by its Lucide name, so a
 * host can draw the same icon with its own Lucide package.
 */
import {
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  BetweenHorizontalEnd,
  BetweenHorizontalStart,
  BetweenVerticalEnd,
  BetweenVerticalStart,
  Bug,
  Check,
  ChevronDown,
  CircleCheck,
  CircleQuestionMark,
  ClipboardList,
  Copy,
  createElement,
  Flame,
  FoldHorizontal,
  GripHorizontal,
  GripVertical,
  Heading1,
  Heading2,
  Heading3,
  Heading4,
  Heading5,
  Heading6,
  type IconNode,
  Image,
  Info,
  List,
  ListOrdered,
  ListTodo,
  Maximize2,
  Pencil,
  Plus,
  Pilcrow,
  Quote,
  RemoveFormatting,
  SeparatorHorizontal,
  Sigma,
  SquareCode,
  Table,
  TextAlignCenter,
  TextAlignEnd,
  TextAlignStart,
  Trash,
  TriangleAlert,
  UnfoldHorizontal,
  Workflow,
  X,
  Zap
} from 'lucide';

const icons: Record<string, IconNode> = {
  'arrow-down': ArrowDown,
  'arrow-left': ArrowLeft,
  'arrow-right': ArrowRight,
  'arrow-up': ArrowUp,
  'between-horizontal-end': BetweenHorizontalEnd,
  'between-horizontal-start': BetweenHorizontalStart,
  'between-vertical-end': BetweenVerticalEnd,
  'between-vertical-start': BetweenVerticalStart,
  bug: Bug,
  check: Check,
  'chevron-down': ChevronDown,
  'circle-check': CircleCheck,
  'circle-question-mark': CircleQuestionMark,
  'clipboard-list': ClipboardList,
  copy: Copy,
  flame: Flame,
  'fold-horizontal': FoldHorizontal,
  'grip-horizontal': GripHorizontal,
  'grip-vertical': GripVertical,
  plus: Plus,
  'heading-1': Heading1,
  'heading-2': Heading2,
  'heading-3': Heading3,
  'heading-4': Heading4,
  'heading-5': Heading5,
  'heading-6': Heading6,
  image: Image,
  info: Info,
  list: List,
  'list-ordered': ListOrdered,
  'list-todo': ListTodo,
  'maximize-2': Maximize2,
  pencil: Pencil,
  pilcrow: Pilcrow,
  quote: Quote,
  'remove-formatting': RemoveFormatting,
  'separator-horizontal': SeparatorHorizontal,
  sigma: Sigma,
  'square-code': SquareCode,
  table: Table,
  'text-align-center': TextAlignCenter,
  'text-align-end': TextAlignEnd,
  'text-align-start': TextAlignStart,
  trash: Trash,
  'triangle-alert': TriangleAlert,
  'unfold-horizontal': UnfoldHorizontal,
  workflow: Workflow,
  x: X,
  zap: Zap
};

/** The icon of a built-in slash command, by its label. */
export const slashIcons: Record<string, string> = {
  Text: 'pilcrow',
  'Heading 1': 'heading-1',
  'Heading 2': 'heading-2',
  'Heading 3': 'heading-3',
  'Heading 4': 'heading-4',
  'Heading 5': 'heading-5',
  'Heading 6': 'heading-6',
  'Bullet list': 'list',
  'Numbered list': 'list-ordered',
  'Task list': 'list-todo',
  Quote: 'quote',
  'Code block': 'square-code',
  'Math block': 'sigma',
  'Mermaid diagram': 'workflow',
  Image: 'image',
  Divider: 'separator-horizontal',
  Table: 'table'
};

/** The icon of a table action, by its name. */
export const tableIcons: Record<string, string> = {
  InsertRowAbove: 'between-horizontal-start',
  InsertRowBelow: 'between-horizontal-end',
  MoveRowUp: 'arrow-up',
  MoveRowDown: 'arrow-down',
  DeleteRow: 'trash',
  InsertColumnLeft: 'between-vertical-start',
  InsertColumnRight: 'between-vertical-end',
  MoveColumnLeft: 'arrow-left',
  MoveColumnRight: 'arrow-right',
  AlignLeft: 'text-align-start',
  AlignCenter: 'text-align-center',
  AlignRight: 'text-align-end',
  AlignNone: 'remove-formatting',
  DeleteColumn: 'trash',
  DeleteTable: 'trash'
};

/** An icon as an SVG element, or nothing for a name it does not know. */
export function icon(name: string | undefined): SVGElement | undefined {
  const node = name ? icons[name] : undefined;
  if (!node) return undefined;
  const svg = createElement(node, { width: 16, height: 16, 'aria-hidden': 'true' });
  svg.classList.add('cm-folio-icon');
  return svg;
}
