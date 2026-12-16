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

  it('draw a Mermaid diagram with pele that fits its column', async () => {
    const element = document.createElement('div');
    Object.defineProperty(element, 'clientWidth', { value: 300 });
    document.body.append(element);
    const stop = await renderDiagram(
      'sequenceDiagram\n  participant a as station : WeatherStation\n  participant b as display : CurrentConditionsDisplay\n  a->>b: update(temperature=20.0, humidity=65.0, pressure=1013.2)',
      element,
      false
    );
    const width = Number(element.querySelector('svg')!.getAttribute('width'));
    expect(width).toBeGreaterThan(0);
    expect(width).toBeLessThanOrEqual(300);
    stop();
  });

  it('draw the links and images of a diagram only when asked', async () => {
    const source =
      'flowchart LR\n  a@{ img: "https://example.com/cat.png", label: "cat" }\n  b --> a\n  click b href "https://example.com"';
    const drawn = async (external: boolean) => {
      const element = document.createElement('div');
      document.body.append(element);
      const stop = await renderDiagram(source, element, external);
      const found = [element.querySelectorAll('a').length, element.querySelectorAll('image, img').length];
      stop();
      element.remove();
      return found;
    };
    expect(await drawn(false)).toEqual([0, 0]);
    expect(await drawn(true)).toEqual([1, 1]);
  });
});
