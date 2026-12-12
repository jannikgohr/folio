# LanguageTool in the web view

The LanguageTool browser extension checks the CodeMirror editor even though CodeMirror sets `spellcheck="false"` on it. This page records how `folio-codemirror` keeps code, math and diagrams out of that check. None of it is documented by LanguageTool. It comes from reading the content script of extension 11.5.0, so an update can break it.

## What LanguageTool reads

For a CodeMirror 6 editor, LanguageTool swaps its usual DOM parser for one of its own. That parser does not skip `spellcheck="false"`, `<code>` or `contenteditable="false"` elements, which the usual one does. Inside the editor it skips only elements with the class `cm-placeholder`, and their children. `data-lt-active="false"` turns the extension off for the whole editor, prose included.

## What we do

- Code and math lines, inline code, inline math source and drawn formulas and diagrams carry `cm-placeholder`, through `uncheck` and `skipped` in `looks.ts`. So do the inline code and formulas that a table draws. They also keep `spellcheck="false"` for the browser's own checker.
- CodeMirror styles `.cm-placeholder` grey, `inline-block`, top-aligned and not selectable. The theme undoes that on each Folio element that carries the class. An element that starts carrying it needs a line there too. Those rules match `.cm-placeholder` through `:where()`, so they add no weight: they beat CodeMirror's rule only because Folio's theme loads after it, and Folio's own later rules, such as a render error's color, still win. A host theme loads later still, so one that greys `.cm-placeholder` greys Folio's code too, and should scope that rule to its own editors.
- The parser puts nothing where a skipped element was. A sentence ending in an inline formula then reads as "a line: ." and gets flagged, so each inline formula has a hidden `￼` next to it for LanguageTool to read instead.
- List bullets and numbers are skipped too. Read as text, "1." and the item ran together as "1.First", which LanguageTool flagged as a missing space between sentences.

Skipped inline code leaves two spaces, as in "strike,  and". LanguageTool 11.5.0 reports that but does not underline it.

## Checking a change

Run the demo and load the unpacked extension into Playwright's Chromium with `--load-extension`. It checks nothing until its privacy policy is accepted. In a throwaway profile, set `allowRemoteCheck: true` and `acceptedTermsOfServiceVersion` in `chrome.storage.local` from the extension's service worker. Wrapping `fetch` in that worker shows the exact text it sends to `/v2/check` and the rule behind each match. This sends the note to LanguageTool's servers.
