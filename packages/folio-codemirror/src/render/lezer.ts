import { LanguageDescription } from '@codemirror/language';
import { languages } from '@codemirror/language-data';
import { classHighlighter, highlightTree } from '@lezer/highlight';
import type { HighlightSpan } from '../host';

const cache = new Map<string, HighlightSpan[]>();

/** The tokens of `code` as `tok-*` classes, from the language CodeMirror
 *  knows by the first word of `info`. Nothing for a language it does not
 *  know. */
export function highlight(info: string, code: string, ready: () => void): HighlightSpan[] | undefined {
  const name = info.trim().split(/\s/)[0];
  if (!name) return [];
  const description = LanguageDescription.matchLanguageName(languages, name, true);
  if (!description) return [];
  const support = description.support;
  if (!support) {
    void description.load().then(ready, () => {});
    return undefined;
  }
  const key = `${description.name}\n${code}`;
  let spans = cache.get(key);
  if (!spans) {
    spans = [];
    const tree = support.language.parser.parse(code);
    highlightTree(tree, classHighlighter, (from, to, className) => spans!.push({ from, to, className }));
    if (cache.size > 200) cache.clear();
    cache.set(key, spans);
  }
  return spans;
}

/** The languages CodeMirror knows, each by a name that works as the first
 *  word of an info string. */
export function languageNames(): { label: string; language: string }[] {
  return languages.flatMap((description) => {
    const language = [description.name, ...description.alias]
      .map((name) => name.toLowerCase())
      .find((name) => !/\s/.test(name));
    return language ? [{ label: description.name, language }] : [];
  });
}
