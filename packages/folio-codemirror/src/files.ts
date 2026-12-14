/**
 * Files and drags: a pasted or dropped file goes to the host and comes
 * back as an image or a link, a picture or selected text dragged in the editor moves
 * as one step, and text dropped from elsewhere is pasted as Markdown.
 */
import { Facet } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { applyAnswer, type FolioCore } from './core';
import type { FolioHost } from './host';
import { draggedPicture, dropPicture, pictureType } from './looks';

const pictureName = /\.(apng|avif|bmp|gif|ico|jpe?g|png|svg|webp)$/i;

/** A picture by its type, or by its name where a native drag left the
 *  type empty. */
function isPicture(file: File) {
  return file.type ? file.type.startsWith('image/') : pictureName.test(file.name);
}

/** Keep the files with the host and put an image for each picture and a
 *  link for any other file where the caret was when they came, even if it
 *  moved while the host kept them. When the host turns all of them down,
 *  paste `text` at the caret instead, as a spreadsheet hands over a
 *  picture of its cells along with their text. */
export async function insertFiles(
  view: EditorView,
  core: FolioCore,
  host: Required<FolioHost>,
  files: File[],
  text = ''
) {
  let place = core.presence();
  let kept = false;
  for (const file of files) {
    if (view.state.readOnly) return;
    const src = await host.storeFile(file);
    if (src === undefined || !view.dom.isConnected) continue;
    kept = true;
    const selection = place && core.remoteSelection(place);
    // The place went with its block, so there is nowhere to put it.
    if (place && !selection) return;
    if (selection) applyAnswer(view, core.select(selection.anchor, selection.head));
    applyAnswer(view, isPicture(file) ? core.insertImage(src, '') : core.insertLink(src, file.name || src));
    place = core.presence();
  }
  if (!kept && text && !view.state.readOnly && view.dom.isConnected) applyAnswer(view, core.paste(text));
}

/** Ask the user for pictures and put them in like `insertFiles`. */
export function pickImages(view: EditorView, core: FolioCore, host: Required<FolioHost>) {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = 'image/*';
  input.multiple = true;
  input.addEventListener('change', () => void insertFiles(view, core, host, Array.from(input.files ?? [])));
  input.click();
}

/** The host, when it has `storeFile`. */
export const fileKeeper = Facet.define<Required<FolioHost>, Required<FolioHost> | undefined>({
  combine: (hosts) => hosts[0]
});

/** Ask for pictures like the toolbar's `image`. Answers whether the picker
 *  opened, which it does not without `storeFile` or while read-only. */
export function askForImages(view: EditorView, core: FolioCore) {
  const host = view.state.facet(fileKeeper);
  if (!host || view.state.readOnly) return false;
  pickImages(view, core, host);
  return true;
}

function filesOf(data: DataTransfer | null): File[] {
  return Array.from(data?.files ?? []);
}

export function files(core: FolioCore, host: Required<FolioHost>) {
  let dragged: { from: number; to: number } | undefined;
  return EditorView.domEventHandlers({
    paste(event, view) {
      const given = filesOf(event.clipboardData);
      if (given.length === 0) return false;
      event.preventDefault();
      void insertFiles(view, core, host, given, event.clipboardData?.getData('text/plain'));
      return true;
    },
    dragstart(_event, view) {
      const { from, to } = view.state.selection.main;
      dragged = from === to ? undefined : { from, to };
      return false;
    },
    dragend() {
      dragged = undefined;
      dropPicture();
    },
    drop(event, view) {
      const at = view.posAtCoords({ x: event.clientX, y: event.clientY });
      if (at === null) return false;
      event.preventDefault();
      const token = event.dataTransfer?.getData(pictureType);
      const picture = draggedPicture?.view === view && token === draggedPicture.token ? draggedPicture : undefined;
      const move = picture ?? dragged;
      dragged = undefined;
      dropPicture();
      if (move) {
        applyAnswer(view, core.moveText(move.from, move.to, at));
        view.focus();
        return true;
      }
      applyAnswer(view, core.select(at, at));
      const given = filesOf(event.dataTransfer);
      if (given.length > 0) {
        void insertFiles(view, core, host, given);
        return true;
      }
      const text = event.dataTransfer?.getData('text/plain');
      if (text) applyAnswer(view, core.paste(text));
      view.focus();
      return true;
    }
  });
}
