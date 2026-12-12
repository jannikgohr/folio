import { describe, expect, it } from 'vitest';
import { highlight } from './lezer';
import { renderDiagram } from './pele';

describe('the default renderers', () => {
  it('highlight a language once it has loaded', async () => {
    let ready: () => void = () => {};
    const loaded = new Promise<void>((resolve) => (ready = resolve));
    expect(highlight('rust', 'fn main() {}', ready)).toBeUndefined();
    await loaded;
    const spans = highlight('rust', 'fn main() {}', ready)!;
    expect(spans.find((span) => span.className.includes('tok-keyword'))).toMatchObject({ from: 0, to: 2 });
    expect(highlight('no-such-language', 'x', ready)).toEqual([]);
  });

  it('draw a Mermaid diagram with pele', async () => {
    const element = document.createElement('div');
    await renderDiagram('flowchart LR\n  A --> B', element);
    expect(element.querySelector('svg')).not.toBeNull();
  });
});
