import { mountAsync } from 'pele/lazy';

/** Mounted, pele reads the editor's font, wraps labels to fit the column
 *  and lays the diagram out again when the column resizes. */
export async function renderDiagram(source: string, element: HTMLElement, external: boolean) {
  const mounted = await mountAsync(element, source, { zoom: false, links: external, images: external });
  if (mounted.error !== undefined) {
    mounted.destroy();
    throw mounted.error;
  }
  return () => mounted.destroy();
}
