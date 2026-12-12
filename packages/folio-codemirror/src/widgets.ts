/**
 * The blocks drawn as widgets instead of as lines: a formula or a diagram
 * away from the caret stands in for its source and at the caret shows
 * under it, and a table is always a grid. CodeMirror takes block
 * decorations only from a state field.
 */
import { type EditorState, type Range, StateField } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView } from '@codemirror/view';
import type { FolioCore } from './core';
import type { FolioHost } from './host';
import { type CodeTools, Diagram, Fence, Formula, fenced } from './looks';
import { cellsOf, type TableContext, TableWidget } from './tables';

function blockWidgets(
  core: FolioCore,
  host: Required<FolioHost>,
  tables: TableContext,
  tools: CodeTools,
  state: EditorState
) {
  const ranges: Range<Decoration>[] = [];
  for (const widget of core.widgets()) {
    const { callout } = widget;
    if (widget.kind === 'table') {
      const cells = cellsOf(core, state, widget.from, widget.to);
      const table = new TableWidget(cells, widget.to - widget.from, tables, callout);
      ranges.push(Decoration.replace({ widget: table, block: true }).range(widget.from, widget.to));
      continue;
    }
    const source = state.doc.sliceString(widget.from, widget.to);
    const make = (preview: boolean) =>
      widget.kind === 'math'
        ? new Formula(source, true, host, preview, callout)
        : new Diagram(source, host, preview, callout);
    if (widget.active) {
      // Below the fence.
      ranges.push(Decoration.widget({ widget: make(true), block: true, side: 2 }).range(widget.to));
    } else {
      ranges.push(Decoration.replace({ widget: make(false), block: true }).range(widget.from, widget.to));
    }
  }
  fences(core, tools, state, ranges);
  return Decoration.set(ranges, true);
}

/** The fences of the code or math block at the caret. */
function fences(core: FolioCore, tools: CodeTools, state: EditorState, ranges: Range<Decoration>[]) {
  const { head } = state.selection.main;
  const block = core.view(head, head).blocks.find(fenced);
  if (!block) return;
  const [open, close] = block.kind === 'math' ? ['$$', '$$'] : ['```' + (block.info ?? ''), '```'];
  const language = block.info?.trim().split(/\s/)[0];
  const preview = block.kind === 'math' || language === 'mermaid';
  const { callout, depth, quotes } = block;
  const buttons = block.kind === 'code_block' ? tools(language ?? '') : undefined;
  const top = new Fence(open, false, depth, quotes, callout && { ...callout, last: false }, buttons);
  const bottom = new Fence(close, true, depth, quotes, callout && { ...callout, first: false, last: callout.last && !preview });
  ranges.push(Decoration.widget({ widget: top, block: true, side: -1 }).range(block.from));
  ranges.push(Decoration.widget({ widget: bottom, block: true, side: 1 }).range(block.to));
}

export function widgets(core: FolioCore, host: Required<FolioHost>, tables: TableContext, tools: CodeTools) {
  return StateField.define<DecorationSet>({
    create: (state) => blockWidgets(core, host, tables, tools, state),
    update(value, tr) {
      if (tr.docChanged || tr.selection) return blockWidgets(core, host, tables, tools, tr.state);
      return value;
    },
    provide: (field) => EditorView.decorations.from(field)
  });
}
