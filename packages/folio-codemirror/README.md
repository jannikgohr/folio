# folio-codemirror

The Folio editor in CodeMirror 6. The core, built to Wasm from `crates/folio-web`, owns the note and decides every edit. This package shows the core's text in one CodeMirror view, hands it what the user does and applies the answer. No TypeScript here changes the document.

## Install

The package isn't on npm. Each tag `v<version>` attaches `folio-codemirror-<version>.tgz` to its GitHub Release, with the Wasm built in:

```sh
pnpm add https://github.com/jannikgohr/folio/releases/download/v0.1.0/folio-codemirror-0.1.0.tgz
```

It ships TypeScript source, not JavaScript: `exports` points at `src/index.ts`, so the host's bundler has to compile it. Vite does. The CodeMirror and Lezer packages under `peerDependencies` come from the host.

To release, set the version in `package.json` and in `[workspace.package]` of the root `Cargo.toml`, merge, and push the tag. The release fails when the tag and `package.json` disagree.

## Use

```ts
import { createFolio } from 'folio-codemirror';

const folio = await createFolio({
  parent: element,
  markdown: note,
  host,
  onChange(local) {
    if (local) save(folio.markdown());
  }
});
```

`createFolio` loads the Wasm on its first call. Vite finds the file through `import.meta.url`. Another bundler may need `loadFolio(url)` first.

What `createFolio` opens depends on whether the note syncs:

- A note that syncs passes its Yjs `state` and its `markdown`: `createFolio({ parent, state, markdown, mentions })`. A state that nothing ever wrote to, an empty one or that of an empty `Y.Doc`, is seeded from `markdown` the same way on every device, with ids hashed from it and the editor's own `mentions`, so two devices that seed the same note apart hold one copy once they merge. A note whose blocks were all deleted opens as it is. Later edits carry the editor's own random client id. Seeding reports no update and no change, so a provider's first sync carries it.
- A note that doesn't sync passes only `markdown`. It opens with random ids, so two devices that open it this way hold two copies once they merge.
- Without either, the editor is an empty replica that takes its content through `applyUpdate`.

`seedUpdate(markdown, { mentions })` gives the seed as bytes, for a host that writes the state outside an editor.

`folio.destroy()` closes the editor and frees the core, and a second call does nothing. After it, `markdown`, `encodeUpdate`, `stateVector` and `headings` throw, since an empty answer could overwrite the saved note. Every other method does nothing, and `run` answers false, so an update or a redraw that comes in late is dropped.

`folio.detach()` closes the editor the same way but keeps the core and hands it to the host, as a `FolioEditor`. The undo history lives only in the core, since yrs keeps what undo needs in memory and can't save it, so a host that unmounts a hidden note detaches it instead of destroying it. The `Folio` is then closed as after `destroy`, and a second `detach` answers `undefined`. `attachFolio(core, options)` puts a new view on the core later, with the undo and redo stacks as they were and the caret where the core left it; the scroll starts at the top. Its options apply as at `createFolio`: a feature left out takes its default, not what the last view had. `mentions` and `uncheckedLinks` stay as the core was made with, and `attachFolio` takes neither. A detached core is the host's: free it with `core.free()` when the note won't come back, and never after handing it to `attachFolio`, whose `destroy` frees it. While detached it takes updates through `core.applyUpdate`, which undo passes by. A view reports only what changed while it was attached: what the host gave a detached core, it holds already. Peers come again through `setPeers` or the awareness.

`folio.canUndo()` and `folio.canRedo()` answer whether there is a group of local changes to undo or redo, as the toolbar's buttons show it. The core answers the same for a detached note.

`folio(core, options)` and `folioState` give the same editor as CodeMirror extensions, for a host that builds its own `EditorView`.

`folio.replaceMarkdown(markdown)` makes the note hold new Markdown by the smallest change, for a restore from history, a recovered draft or a reset. Blocks that stay keep their identity, so what a peer is typing in one of them survives. Undo passes the replace by, and it works while read-only, like `applyUpdate`. An empty text leaves one empty paragraph, as an empty note opens with. It calls `onChange(true)`, so the host saves it and sends it to others. `folio.insertMarkdown(markdown)` inserts at the caret the way a paste does, in one undo step, and does nothing while read-only.

`folio.run(name)` runs a command by name and answers whether the note or the selection changed, so it answers false while read-only and when there is nothing to undo. It takes the names of the `commands` surface below and these: `enter`, `line_break` (a line break inside the block, Enter in a heading), `backspace`, `delete`, `indent`, `outdent`, `exit` (leave the block), `open_above` (a paragraph in front of the block, or in front of the quote on a quote's first line), `open_start` (the caret into the paragraph that opens the note, putting an empty one in front of the first block when that is something else, in one undo step; it focuses the editor, and while read-only it only puts the caret at the start), `move_up`, `move_down` (the block among its siblings), `select_all` and `find`. `link` opens the link popover and `find` the find bar, where the caret is, in a table cell too. `image` opens the picture picker, like the toolbar's button. They answer whether the surface or the picker opened. `find` opens while read-only too, and `image` needs `storeFile` and opens only while the note can be changed. A name the core doesn't know throws.

`hostKeys: true` leaves every key Folio binds outside a menu to the host, in the note and in a table cell, so the user's own bindings can run `folio.run`:

| Key | `folio.run` |
| --- | --- |
| Mod-Z | `undo` |
| Mod-Y, Mod-Shift-Z | `redo` |
| Mod-B, Mod-I, Mod-E, Mod-Shift-X | `strong`, `em`, `code`, `strike` |
| Mod-Enter, Mod-Shift-Enter | `exit`, `open_above` |
| Mod-ArrowUp, Mod-ArrowDown | `move_up`, `move_down` |
| Mod-K, Mod-F | `link`, `find` |

Folio keeps Enter, Shift-Enter, Backspace, Delete, Tab, Shift-Tab and the arrows, and Escape, Enter, Tab and the arrows in an open menu. A host binds its keys in a CodeMirror keymap in `extensions`, or on a listener outside the editor. Folio still calls `preventDefault` on them when nothing handled them first, so the browser's own undo, bold, line break, caret jump, find or address bar doesn't act behind the core or outside the note. A listener outside the editor sees them with `defaultPrevented` set and should not skip them for that. In a table cell only such a listener sees them, since the cell has an editor of its own.

`folio.headings()` lists the note's headings in order as `{ level, text, from }`, also those in quotes, callouts and list items, for an outline. `text` is plain, with a wikilink as its title, and `from` is where the heading's line starts. Read it again on `onChange`. `folio.reveal(from)` scrolls the line to the top of the view, puts the caret there, behind a heading's `#` marker, and focuses the editor.

`folio.focus('start')` and `folio.focus('end')` put the caret at either end of the note. A click in the space below the last block puts it at the end too. `placeholder` is text the note shows while it is one empty paragraph. Like CodeMirror's `placeholder`, it is drawn as `.cm-placeholder` and reaches screen readers as `aria-placeholder`.

`readOnly: true` opens a note the user can't change, such as one in the trash or a view-only share. `folio.setReadOnly(on)`, or `setReadOnly(view, on)` for a host's own view, switches it while the note is open, and `folio.readOnly()` tells which it is. The core refuses every local edit: typing, keys, paste, drops, commands, table cells and the find bar's replace. The user can still move the caret, select, copy and find, and `applyUpdate` still takes changes from others. Block handles, the selection toolbar, the link popover, the completion menu and the table buttons stay away, task boxes are disabled, a code block names its language without opening the picker, and the `commands` surface gets every button disabled. `FindState.readOnly` tells a host's find bar to hide its replace field.

## Host

Every member of `FolioHost` is optional.

| Member | What the editor asks | Without it |
| --- | --- | --- |
| `complete(kind, query)` | Items for `[[`, `@`, and the host's own `/` items | Only the built-in `/` items |
| `storeFile(file)` | Keep a pasted, dropped or picked file and give its address, or `undefined` to turn it down, see Files and pictures | Files are not taken, and neither `image` nor the slash menu's Image is offered |
| `imageUrl(src)` | The URL that shows an image, or a promise of it, see Files and pictures | A `src` with a scheme or a leading `/` is its own URL |
| `renderMath(source, display, element)` | Draw LaTeX | KaTeX, loaded with the first formula |
| `renderDiagram(source, element, external)` | Draw a `mermaid` block, optionally answering a function the editor calls when the diagram leaves the view. `external` is the `diagramExternal` feature | pele, loaded with the first diagram, fitted to the column |
| `highlight(info, code, ready)` | Tokens of a code block | CodeMirror's parsers from `@codemirror/language-data` |
| `openLink(address, kind)` | Follow a link or wikilink the user clicked, see below | A link in a new tab, a wikilink nowhere |
| `presence(selection)` | The user's selection changed, as bytes for peers | Nothing |
| `loadTable(index)` | How the user laid out the note's table at `index`, counted from 0, the last time the note was open | Tables start with the editor's sizing |
| `saveTable(index, layout)` | Keep a table's column widths and whether it fits the text width, or forget them with `undefined` | Layouts last as long as the editor |
| `check(segments, signal, onPartial)` | Check the prose of the note, see below | Nothing is checked |
| `diagnosticMenu(diagnostic, event, { word, apply })` | Open a menu for the finding the user right-clicked | The browser's menu |
| `linkLook(link)` | How a link, wikilink or mention looks, see below | Folio's own look |

## Files and pictures

Every file the user pastes or drops goes to `storeFile`, whatever its type. A file the host keeps goes in at the caret as a picture, `![](address)`, when its type starts with `image/`, or when the type is empty, as a native drag on Linux can leave it, and its name ends in a picture's extension such as `.png`. Any other file goes in as a link, `[name](address)`. When the host turns down every pasted file and the clipboard has text too, as a spreadsheet gives a picture of its cells along with their text, the text is pasted at the caret instead. The read-only note takes no files.

`imageUrl` may answer a promise, such as for a blob URL read from storage. The editor shows `.cm-folio-image-loading` in the picture's place, colored by `--folio-image-loading`, and the picture once the promise settles, in table cells too. A promise that settles with `undefined` or fails shows the image as text. The editor asks once per `src` for as long as the view lives, so drawing again shows the picture at once. `folio.redraw()` asks again for every `src`, as after a sync brought a missing file, and keeps showing a picture until its new URL comes.

## Checkers

`check` gets one segment per block of prose, table cells and headings included. Each segment's `text` has one U+FFFC for each run of what isn't prose: inline code, math, wikilinks, mentions and the text of links whose address starts with one of `uncheckedLinks` on `createFolio`, such as `['mindstream://']`. Code blocks are left out. A link's address is no part of its text. `from` and `to` are offsets in UTF-16 units that place a segment among those of one check, one unit apart. They aren't places in the note. Findings use the same offsets: `{ from, to, kind, message, replacements, source }`, where `kind` is `spelling`, `grammar` or `style`.

The editor checks every block on open, then only blocks whose text changed, 400 ms after the last change, from this user or a peer. A newer check aborts `signal` and its answers are dropped. `onPartial` takes everything found so far: a segment takes those findings once some of them are in it, and the promise's answer replaces every segment's. Until a block is checked again, its findings stay on the text they are about while the user edits, and a finding whose text changed goes. `folio.recheck()` checks every block again, as when the languages or the dictionary changed. To turn checking off, answer `[]` and call it.

Findings are underlined as `.cm-folio-diagnostic` with `.cm-folio-diagnostic-spelling`, `-grammar` or `-style` and `data-diagnostic-kind` set to the kind, in table cells too, colored by `--folio-diagnostic-spelling`, `--folio-diagnostic-grammar` and `--folio-diagnostic-style`. `diagnosticMenu` gets the finding with `from` and `to` in the view's text and `word`, its text without Markdown markers. `apply(replacement)` takes any text, also one not in `replacements`, as one undo step. It does nothing while read-only or once the finding has moved or gone, so close the menu on edits.

`spellcheck: true` lets the browser's own spell check run on prose, for a host without checkers of its own. Code, math and the markers around the caret keep it off. It is off unless set, and `folio.configure({ spellcheck })` switches it while the note is open, in a table cell's editor too.

## Looks of links

`linkLook` gets each link, wikilink and mention in view as `{ kind, address, label }`: `kind` is `link`, `wikilink` or `mention`, `address` a link's `href`, a wikilink's target or a mention's user name, and `label` the text it shows. It answers `undefined` or `{ class, attributes, title, after }`: classes and attributes such as `data-*` go on the link's text, `title` is its tooltip, and a copy of the `after` element is drawn right behind it, not editable and with no place in the text, so the caret steps over it. It applies at the caret and away from it, in table cells too. The editor asks on every draw, as often as the caret moves, so answer from memory. When answers change, as when a linked note goes to the trash, call `folio.redraw()` to ask again, or `redrawView(view)` for a host's own view.

## Menus and bars

The completion menu, the selection toolbar, the link popover, the find bar, the table menus and the language picker of code blocks are surfaces. The editor works out what each shows and what its buttons do, and a surface only draws. The package draws them with plain DOM. A host passes its own in `options.surfaces` to draw them with its components. Each has one method, `update(state, actions, view)`, called with `null` when it closes. `src/surface.ts` has the types. Items of the slash and table menus name a Lucide icon in `icon`, which the plain menus draw with the `lucide` package and a host can draw with its own. A `completion` surface with `kinds`, such as `['wikilink', 'mention']`, draws only those, and the plain menu draws the rest. `openFind(view)` and `openLink(view)` open the bar and the popover from a host's own buttons.

A host draws its own toolbars, such as a bar above the note or one above a phone's keyboard, through the `commands` surface. The package draws none. Its state has an entry for each `FolioCommand` with `enabled` and `active`, and `actions.run(command)` presses one: `undo`, `redo`, the marks `strong`, `em`, `strike` and `code`, `link`, `paragraph`, `heading_1` to `heading_6`, `bullet_list`, `numbered_list`, `task_list`, `code_block`, `math_block`, `diagram`, `table` and `image`. A block button on a block of its kind turns it back into a paragraph. A code block, math block, diagram or table follows a block with text instead of changing it. `image` asks for a picture file and needs `storeFile`. Buttons should keep the editor's focus, for example with `preventDefault` on `mousedown`, so a phone keeps its keyboard. `demo/toolbar.ts` has an example.

## Following links

Ctrl or Cmd and a click on a link or a wikilink calls `openLink(address, kind)`: `kind` is `link` with the `href` as `address`, or `wikilink` with the target. With `openLinksOnClick: true` a plain click does the same, but only while the link is drawn as one, its source hidden. Once the caret is in a link, which the keyboard and the link popover put there, its source shows, and a plain click there places the caret to edit it. Shift and a click selects as usual. A link opens when the press ends on it without moving and leaves the caret where it was, and a drag that starts on a link selects. Mentions never open. A Markdown link always counts as a link, so a host that writes mentions as links, such as `mindstream://user/<name>`, can pass a function as `openLinksOnClick`: on each press it gets `(address, kind)` and answers whether a plain click opens that link. A link it answers `false` for takes a plain click as if the setting were off, so the click places the caret, and Ctrl or Cmd and a click still opens it. It applies in table cells too, and `folio.configure({ openLinksOnClick })` switches it, `true`, `false` or a function, while the note is open.

`math`, `mermaid`, `autoPair` and `callouts` switch features, each on unless set to `false`. None of them changes the note or its Markdown: off, a formula shows its source and leaves the slash menu and the `math_block` button, a Mermaid block is drawn as code and the `diagram` button and the slash menu's Mermaid diagram go, brackets stop pairing, and a quote that starts with `[!type]` is a plain quote. `spellcheck` and `openLinksOnClick` are off unless set, see Checkers and Following links. `diagramExternal` is off unless set too: a diagram in a shared note could otherwise hold links that lead the user away and images that load from any host as soon as the note opens. On, diagrams draw their links and images. A disabled button stays in the `commands` state with `enabled: false`. `folio.configure({ callouts: true })` switches them, and redraws the diagrams for `diagramExternal`, while the note is open, and `configure(view, features)` does the same for a view a host built with `folioState`.

`mentions: false` on `createFolio` makes `@name` text instead of Folio's mention atom. It is fixed for the editor's life, and the state differs by it, so every device and the backend that writes the note have to use the same setting: pass it to `seedUpdate` as well, and in Rust read and write with `folio_editor::note_syntax(mentions)`. `@` still opens completion, so a host can answer with a link.

`selectionToolbar: false` turns off the toolbar over selected text. On a phone the system then shows its own menu there to copy and paste.

The block under the pointer shows a handle left of its first line: an add button, which puts an empty paragraph below the block and opens the slash menu there, and a grip to drag the block by or click to select its text. `blockAdd: false` leaves out the add button.

`tableSizing` sets how a table sizes its columns: `content` by default, or `sheet`, `document` or `auto`. `tableWidth` sets what a table wider than the text column does until the user switches it with its button: `grow` into the margins by default, or `fit` the column. `src/sizing.ts` describes each. A table is found again by its place among the note's tables, so a table added above another one takes over the layout the other one had.

## Collaborators

A Folio syncs the way a `Y.Doc` does, so a Yjs provider can carry it. `folio.on('update', (update, origin) => ...)` hears every change as a Yjs update. Each local change gives one, undo, `replaceMarkdown`, `insertMarkdown` and a checker's fix too, with origin `null`. `folio.applyUpdate(update, origin)` gives one for what the update brought, with that origin, so a provider passes over what it applied itself. A deletion gives one too, though the state vector stays as it was. An update that brings nothing new and an edit refused while read-only give none. `stateVector()` and `encodeUpdate(remoteState)` answer a provider's sync steps, and `off` stops listening. `onChange(local)` still tells the host when to save.

Carets travel in a y-protocols `Awareness`, the one the provider already syncs:

```ts
awareness.setLocalStateField('user', { name: 'Ada', color: '#db2777' });
const folio = await createFolio({ parent, state, markdown, awareness });
```

While the editor has the focus, Folio keeps the user's selection in the `folio` field of the local state, as `{ selection }` with the presence bytes in base64, and sets it to `null` on a blur and on `destroy`. It draws the caret and selection of every other client with a `folio` field, named and colored by its `user.name` and `user.color`, and redraws when the awareness or the note changes. Folio only needs the members `FolioAwareness` lists, so the package does not depend on y-protocols. The selection sticks to Folio's own blocks, so an editor of another kind on the same awareness, such as y-prosemirror with its `cursor` field, neither shows Folio's carets nor shows in Folio.

A host that carries presence another way takes the bytes from `presence` and gives each editor the others' with `setPeers` or `folio.setPeers`:

```ts
folio.setPeers([{ id: clientId, name: 'Ada', color: '#db2777', selection }]);
```

With an awareness too, Folio draws both: the peers of `setPeers` beside those of the awareness. A peer whose bytes refer to text this replica has not received yet shows once the update arrives.

## Styling

The editor reads `--folio-*` CSS variables with light defaults: `--folio-surface`, `--folio-border`, `--folio-link`, `--folio-accent`, `--folio-code-background`, `--folio-code-border`, `--folio-mono`, the `--folio-token-*` colors of code and the `--folio-callout-*` colors of callouts: `info`, `accent`, `success`, `warning`, `danger` and `neutral`. A quote draws a bar at the left of each of its levels, in a list item at the item's text. At the caret each level shows its `>` as `.cm-folio-quote-sign` between its bar and the next, pale like other markers. `--folio-quote-indent` (default `1em`) is how far each quote moves its text right of where its bar starts, and `--folio-callout-indent` (default `--folio-quote-indent`) how far a callout moves its text right of its box's edge. A quote inside a callout puts its bar at the callout's text. `--folio-quote-bar-color` (default `currentColor` at 30%), `--folio-quote-bar-width` (`3px`), `--folio-quote-bar-radius` (half the width) and `--folio-quote-bar-inset` (`0.25em`, the gap at the quote's top and bottom) style the bar, and `--folio-callout-radius` (`0`) rounds the callout box. Bars and boxes sit in a layer beside `.cm-content`, so set these on the editor or an ancestor, not on `.cm-content` or its lines. pele reads `--pele-*` variables. The demo sets both for a dark theme. The block handle stands in the margin left of the text, its right edge at the text, and needs 66px there, or `2 * --folio-handle-size + 2px`. It is a child of `.cm-editor`, not of the scroller, so that room can be `.cm-content`'s left padding or space outside the editor. In the second case `.cm-editor` and every element between it and that space must not clip: no `overflow` other than `visible` and no `contain: paint`. `--folio-handle-color` colors its icons (default `rgba(127, 127, 127, 0.7)`), `--folio-handle-hover` is a button's background under the pointer (default `--folio-highlight`), and `--folio-handle-size` is the size of each button (`32px`).

## Develop

```sh
pnpm install
pnpm build:wasm   # the core into wasm/, after every change to the Rust side
pnpm test
pnpm check
pnpm demo         # the demo at localhost
pnpm build:demo   # a static build in dist/, with relative paths
```

Tests run in happy-dom. It reports selection changes of a focused editor in the middle of an update, which CodeMirror refuses, so tests that need focus pretend it instead of calling `focus()`.
