/**
 * The blocks drawn as widgets instead of as lines: a formula or a diagram
 * away from the caret stands in for its source and at the caret shows
 * under it, and a table is always a grid. CodeMirror takes block
 * decorations only from a state field.
 */
import { type EditorState, type Range, StateField } from '@codemirror/state';
import { Decoration, type DecorationSet, EditorView } from '@codemirror/view';
import { type FolioCore, reconfigured } from './core';
import type { FolioHost } from './host';
import { Diagram, diagramExternal, Formula, inner, quotedOf, spellchecked } from './looks';
import { cellsOf, holdPresses, redrawTables, type TableContext, TableWidget } from './tables';

function blockWidgets(
  core: FolioCore,
  host: Required<FolioHost>,
  tables: TableContext,
  state: EditorState
) {
  const ranges: Range<Decoration>[] = [];
  let index = 0;
  for (const widget of core.widgets()) {
    const { callout } = widget;
    const quoted = quotedOf(widget);
    if (widget.kind === 'table') {
      const cells = cellsOf(core, state, widget.from, widget.to);
      const table = new TableWidget(
        cells,
        widget.to - widget.from,
        tables,
        index++,
        state.readOnly,
        callout,
        state.facet(spellchecked),
        quoted
      );
      ranges.push(Decoration.replace({ widget: table, block: true }).range(widget.from, widget.to));
      continue;
    }
    const { from, to } = inner(state.doc, widget);
    const source = state.doc.sliceString(from, to);
    const make = (preview: boolean) =>
      widget.kind === 'math'
        ? new Formula(source, true, host, preview, callout, quoted)
        : new Diagram(source, host, state.facet(diagramExternal), preview, callout, quoted);
    if (widget.active) {
      // Below the closing fence.
      ranges.push(Decoration.widget({ widget: make(true), block: true, side: 2 }).range(widget.to));
    } else {
      ranges.push(Decoration.replace({ widget: make(false), block: true }).range(widget.from, widget.to));
    }
  }
  return Decoration.set(ranges, true);
}

export function widgets(core: FolioCore, host: Required<FolioHost>, tables: TableContext) {
  const field = StateField.define<DecorationSet>({
    create: (state) => blockWidgets(core, host, tables, state),
    update(value, tr) {
      const switched = tr.state.readOnly !== tr.startState.readOnly;
      const asked = tr.effects.some((effect) => effect.is(reconfigured));
      if (tr.docChanged || tr.selection || switched || asked) return blockWidgets(core, host, tables, tr.state);
      return value;
    },
    provide: (field) => EditorView.decorations.from(field)
  });
  return [field, redrawTables, holdPresses];
}
