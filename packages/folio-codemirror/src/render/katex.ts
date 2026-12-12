import katex from 'katex';
import 'katex/dist/katex.min.css';

export function renderMath(source: string, display: boolean, element: HTMLElement) {
  katex.render(source, element, { displayMode: display, throwOnError: false });
}
