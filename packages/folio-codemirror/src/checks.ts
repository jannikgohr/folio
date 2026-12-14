/**
 * The host's text checkers. The core cuts the note into segments of
 * prose, keeps what the checkers found on the text it is about while the
 * user edits, and draws it as a decoration, in table cells too. Here the
 * checks are timed, aborted when a newer one replaces them, and a right
 * click opens the host's menu.
 */
import { type EditorView, ViewPlugin } from '@codemirror/view';
import { StateEffect } from '@codemirror/state';
import { applyAnswer, type FolioCore, reconfigured } from './core';
import type { CheckFinding, FolioHost } from './host';
import { redraw } from './looks';
import { cellPlaceAt } from './tables';

/** How long after the last change a check starts. */
export const checkDelay = 400;

const recheckAll = StateEffect.define<null>();

/** Check all of the note again, as when the languages or the dictionary
 *  changed. What is underlined stays until the new findings are in. */
export function recheck(view: EditorView) {
  view.dispatch({ effects: recheckAll.of(null) });
}

function checker(core: FolioCore, check: NonNullable<FolioHost['check']>) {
  return ViewPlugin.define((view) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let running: AbortController | undefined;
    let version = core.version();

    const start = () => {
      timer = undefined;
      running?.abort();
      running = undefined;
      const { run, segments } = core.checkSegments();
      if (segments.length === 0) return;
      const controller = new AbortController();
      running = controller;
      const take = (findings: CheckFinding[], done: boolean) => {
        if (controller.signal.aborted) return;
        if (done) running = undefined;
        if (core.setDiagnostics(run, findings, done)) {
          view.dispatch({ effects: [redraw.of(null), reconfigured.of(null)] });
        }
      };
      check(segments, controller.signal, (findings) => take(findings, false)).then(
        (findings) => take(findings, true),
        (error) => {
          if (!controller.signal.aborted) console.error('[folio] a check failed', error);
        }
      );
    };
    const schedule = (delay: number) => {
      clearTimeout(timer);
      timer = setTimeout(start, delay);
    };
    schedule(0);

    return {
      update(update) {
        const now = core.version();
        if (update.transactions.some((tr) => tr.effects.some((effect) => effect.is(recheckAll)))) {
          core.forgetChecked();
          schedule(0);
        } else if (now !== version) {
          schedule(checkDelay);
        }
        version = now;
      },
      destroy() {
        clearTimeout(timer);
        running?.abort();
      }
    };
  });
}

/** A right click on a finding opens the host's menu. It listens on the
 *  editor's DOM, since CodeMirror leaves the events inside a table to the
 *  table. */
function menu(core: FolioCore, open: NonNullable<FolioHost['diagnosticMenu']>) {
  return ViewPlugin.define((view) => {
    const contextmenu = (event: MouseEvent) => {
      const at = cellPlaceAt(view, event) ?? view.posAtCoords({ x: event.clientX, y: event.clientY });
      const found = at === null || at === undefined ? undefined : core.diagnosticAt(at);
      if (!found) return;
      event.preventDefault();
      event.stopPropagation();
      open(found, event, {
        word: found.word,
        apply(replacement) {
          applyAnswer(view, core.applyFix(found.from, found.to, replacement));
          view.focus();
        }
      });
    };
    view.dom.addEventListener('contextmenu', contextmenu);
    return { destroy: () => view.dom.removeEventListener('contextmenu', contextmenu) };
  });
}

/** Checking with the host's checkers, when it has any. */
export function checks(core: FolioCore, host: FolioHost) {
  return [host.check ? checker(core, host.check) : [], host.diagnosticMenu ? menu(core, host.diagnosticMenu) : []];
}
