import { renderAsync } from 'pele/lazy';

export async function renderDiagram(source: string, element: HTMLElement) {
  const { svg } = await renderAsync(source, { responsive: true });
  element.innerHTML = svg;
}
