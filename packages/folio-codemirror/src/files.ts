/**
 * Files and drags: a pasted or dropped picture goes to the host and comes
 * back as an image, a picture or selected text dragged in the editor moves
 * as one step, and text dropped from elsewhere is pasted as Markdown.
 */
import { EditorView } from '@codemirror/view';
import { applyAnswer, type FolioCore } from './core';
import type { FolioHost } from './host';
import { movingText } from './looks';

/** Keep the files with the host and put an image for each at the caret. */
async function insertFiles(view: EditorView, core: FolioCore, host: Required<FolioHost>, files: File[]) {
  for (const file of files) {
    const src = await host.storeFile(file);
    if (src !== undefined && view.dom.isConnected) applyAnswer(view, core.insertImage(src, ''));
  }
}

function imagesOf(data: DataTransfer | null): File[] {
  return Array.from(data?.files ?? []).filter((file) => file.type.startsWith('image/'));
}

export function files(core: FolioCore, host: Required<FolioHost>) {
  let dragged: { from: number; to: number } | undefined;
  return EditorView.domEventHandlers({
    paste(event, view) {
      const images = imagesOf(event.clipboardData);
      if (images.length === 0) return false;
      event.preventDefault();
      void insertFiles(view, core, host, images);
      return true;
    },
    dragstart(_event, view) {
      const { from, to } = view.state.selection.main;
      dragged = from === to ? undefined : { from, to };
      return false;
    },
    dragend() {
      dragged = undefined;
    },
    drop(event, view) {
      const at = view.posAtCoords({ x: event.clientX, y: event.clientY });
      if (at === null) return false;
      event.preventDefault();
      const picture = event.dataTransfer?.getData(movingText);
      const move: { from: number; to: number } | undefined = picture ? JSON.parse(picture) : dragged;
      dragged = undefined;
      if (move) {
        applyAnswer(view, core.moveText(move.from, move.to, at));
        view.focus();
        return true;
      }
      applyAnswer(view, core.select(at, at));
      const images = imagesOf(event.dataTransfer);
      if (images.length > 0) {
        void insertFiles(view, core, host, images);
        return true;
      }
      const text = event.dataTransfer?.getData('text/plain');
      if (text) applyAnswer(view, core.paste(text));
      view.focus();
      return true;
    }
  });
}
