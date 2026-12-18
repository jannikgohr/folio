# Implementation plan

This is a side project, so each slice is a few weeks at most and ends in something that runs. A slice is done when its exit test passes in CI.

The design is in [design.md](design.md).

## Milestone one: a usable desktop editor

### Slice 1: model and block buffer, headless

The riskiest idea in the design is the block buffer, so it goes first and without a window.

- `folio-model`: Yrs document with the flat block map, schema registry, repair, inline content, positions and sticky positions, sync by state vector and update
- `folio-markdown`: inline parser and serializer for emphasis, strong, strikethrough, code spans, links, images, wikilinks and escapes, with an offset map between buffer and content
- `folio-editor`: block buffer with local edits and rebuild after remote changes

Exit test: two replicas type into the same block, including half-typed markers, exchange updates in random order and converge. After every step each replica's Yrs text equals `parse(buffer)`.

Status: done. Two things came out of it. Yrs loses track of formats when a delta mixes deletions and inserts. And Markdown markers cannot express every content, so the first serializer dropped marks. Slice 2 fixes both.

### Slice 2: exact codec and one entry point

Slice 1 kept characters but could lose marks, and it relied on callers to refresh the buffer. This slice removes both weak spots before anything is built on them.

- Tags as a second spelling for every mark and atom, read by the parser
- A serializer that moves a mark from markers to a tag when the parser does not read it back, so `parse(serialize(c)) == c`
- Valid names for marks, atom kinds and attributes, enforced when writing and when reading
- `set_inline` with one Yrs call per change in place of `apply_delta`
- `Editor`, which owns the document and the buffer. `Doc` changes need `&mut`

Exit test: `parse(serialize(c)) == c` for generated content, including marks without syntax and crossing marks. Two replicas type, format and sync in random order, and after every step each document equals `parse(buffer)`, with no exceptions.

Status: done. `crates/folio-markdown/tests/inline.rs` and `crates/folio-editor/tests/editor.rs` hold the exit tests.

### Slice 3: Markdown files

- Block import with `pulldown-cmark` for structure and the Folio inline parser for content
- Block export with the normalized style
- Paragraphs, headings, list items with nesting, tasks, quotes, code blocks, dividers, empty paragraphs, opaque blocks, frontmatter
- Inline HTML, entities and autolinks in the inline parser
- Reference links resolved to inline links on import
- A save that reads its own output back and keeps the old file when the two differ

Exit test: the CommonMark spec examples that Folio models import to the expected tree. Export then import is the identity over the mindstream-notes docs folder and a sample of real notes.

Status: done. 603 of the 652 spec examples import as the spec says and the rest differ on purpose. Export then import is the identity for generated trees, for the 53 mindstream-notes documents and for about 2,000 Markdown files from a `node_modules` folder. Hard breaks stay literal text, see the design.

### Slice 4: editing commands

- Selection across blocks as a pair of positions
- Enter, Backspace and Delete at block boundaries, split and join
- Indent, outdent and block moves
- Input rules for headings, lists, quotes, code fences and dividers
- An edited opaque block is read again as Markdown
- Mark toggles that leave whitespace at the edges of a selection unmarked, so the result needs no tags
- Undo and redo with selection restore and typing groups
- A scenario test format such as `a **b|c** d` plus key events

Exit test: a scenario suite covers each command at the start, middle and end of a block, and with a selection that spans blocks.

Status: done. `crates/folio-editor/tests/scenarios.rs` holds the suite and a property test that lets two replicas press any keys. That test found that deleting a block also deleted blocks another parent listed after a concurrent move. Removal now follows the repaired tree. Left for the first window: marks at a caret, and Tab and block moves over a multi-block selection.

### Slice 5: first window

- `folio-view`: Parley layout per block, caret and selection geometry, hit testing, reveal decorations from buffer constructs
- Marks at a caret for the next typed character, Tab and block moves over a selection of several blocks, caret movement between blocks
- `folio-masonry`: one widget with keyboard and pointer input, scrolling, clipboard
- A demo binary that opens and saves a Markdown file

Exit test: the demo edits a real note with mouse and keyboard on Linux, Windows and macOS.

Status: done on Linux. `folio-masonry` holds one widget and the binary `folio-demo`. Tests drive it through Masonry's harness without a window, and it has run in an X11 window under a virtual display. Wayland, Windows and macOS are untested by the author of the code.

- A construct shows its markers only while the selection touches it
- A block keeps its Parley layout until its shown text, styles or width change
- Copy, cut and paste carry Markdown. Word movement, double and triple click, a click on a task box, Ctrl and a click on a link
- The host hears about unsaved changes and saves, and the demo shows both in the window title

`folio-view` is not a crate of its own. What a block shows and how that maps to its source is the module `view` of the widget crate, without a dependency on Masonry. It moves out when a second adapter needs it.

### Slice 6: text input and accessibility

- IME composition, dead keys and candidate window placement through winit
- Grapheme-aware caret movement, word and line movement, bidi caret behavior
- AccessKit tree for blocks, text runs, caret and selection

Exit test: Japanese and German dead-key input work on all three desktops. Orca or NVDA reads the document and follows the caret.

Status: built, and tested only through simulated events. The exit test needs a person at each system.

- Composed text shows underlined at the caret before it is committed, and the input method is told where the caret is
- Dead keys type, through a patched copy of `ui-events-winit`
- The caret moves and deletes by grapheme cluster, by word, and to the edges of the line as it is broken on the screen
- Every block is an AccessKit node with its text runs below it, headings carry their level, tasks their state, and the selection is told as places in the runs

Still open: the caret moves in the order of the text, not of the screen, in right-to-left text. The accessibility tree is a flat list of blocks and does not tell nesting. Actions a screen reader sends, such as setting the caret, are not handled.

### Slice 7: scale

- Viewport-only layout and paint, estimated heights, per-block layout cache
- An in-memory index of block parents so moves and lookups stop scanning
- `openers_bottom` in the inline parser
- Serializer cost on blocks with many special characters
- Benchmarks in CI for keystroke latency and file open

Exit test: a 1 MB note opens in under a second and a keystroke costs under 8 ms on a mid-range laptop.

Status: done, measured on one desktop machine. A note of one megabyte has about 22,000 blocks. It opens in 0.3 s headless and 0.45 s in the widget. A typed character costs 0.1 ms in the widget, Enter 5 ms headless. Before this slice opening took 4.4 s headless, and the widget made what every block shows again on every key.

- The document keeps its stored state and the repaired tree as plain values and updates them change by change. Text goes into the tree directly. A structural change moves the nodes it concerns, as long as the tree mirrors the stored state, and falls back to building the tree from scratch otherwise
- A whole file goes into the document with one write per list of children
- The widget scrolls its own content and lays out the blocks on the screen and a margin around it. Other blocks have a measured or an estimated height. It reads the tree only when the shape of the document changed
- The inline parser bounds its search for an opening marker
- The serializer takes escapes back by halves, within a budget that shrinks as the text grows
- `cargo run --release -p folio-editor --example bench -- --check` runs in CI and fails when opening or a key got slow

Still slow, and known: a change to the shape of the document, such as Enter, reads the whole tree again in the widget, about 10 ms in the large note. A save writes and reads back the whole file, about 0.3 s.

### Slice 8: first extensions

- Inline syntax registry, so wikilinks stop being built into the parser (done: a `Syntax` holds `InlineSyntax` rules that read and write atoms. Wikilinks and mentions are two of them. The editor, the clipboard and files use the syntax of the host)
- A Markdown spelling for block kinds and attributes that extensions add, so a save does not refuse them (done: a block Markdown has no syntax for is written between `<div data-block="kind">` and `</div>` with its attributes in the tag and Markdown inside. A property test writes and reads any block)
- Wikilinks and mentions with completion popups and host lookup traits (done: `[[` and `@` open a menu that the host fills through `CompletionSource`. A picked item is Markdown the host writes. `@name` at the start of a word is a mention atom and is saved that way)
- Diagnostics from the host, drawn as underlines that follow edits, with fixes (done: the editor hands out the prose block by block and takes findings back, also late ones. A finding follows its text and is dropped when the text changes. Ctrl+. takes a fix)
- Find and replace (done: matching in the content with case, whole word, regular expression and keep-case options, a find bar as a state machine in `folio-editor`, drawn by the widget)
- Task items and auto-pairing (done: `(`, `[` and `{` pair, wrap a selection and delete as a pair, outside code)
- Tables with inline cells, and `\|` as an escape again (done in a first, simple form: GFM tables import and export, the widget draws a grid, Tab and Enter move between cells and grow the table, and a line of pipes plus Enter makes one. The editor can add and remove rows and columns, but nothing in the widget calls that yet. Controls like Milkdown's, with handles on rows and columns, come with the block interface in milestone two)
- Code highlighting behind a host trait (done: `Highlighter` names the tokens of a code block and the widget colors them. Folio ships no highlighter of its own)

Exit test: the ported mindstream-notes plugin tests pass as scenarios.

Status: done. The tests of these mindstream-notes plugins run against Folio: auto-pairing, wikilink and mention completion, find and replace, diagnostics, empty task items and typing at the edge of a link. Three sets were left out on purpose:

- Blank lines. mindstream-notes kept every extra empty line of a file as an empty paragraph. Folio writes an empty paragraph as `<br>` and reads any run of empty lines as one separator.
- Clipboard HTML. Folio pastes Markdown.
- The selection toolbar, block handles and Mermaid, which belong to milestone two.

## Milestone two: block interface and Android

- Slash menu (done: `/` at the start of a block opens the completion menu with commands that turn the block into another kind or put a divider or a table in. A host adds items of its own)
- Selection toolbar and link popover (done: a selection of text shows buttons for bold, italic, strike, code and link, each shaded when the selection has the mark. The link button and Ctrl+K open a popover that takes an address. It makes the selection a link, changes the link at the caret or removes it)
- Block handles with drag to reorder (done: the block under the pointer shows a handle. A drag moves the block with everything below it in front of or behind another block, as deep as the pointer is far right, and a line at that depth shows where. A click selects the text of the block. An add button beside the grip puts a paragraph below and opens the slash menu. Open: scrolling while a drag is at the edge of the window, and a menu on the handle)
- Table controls like Milkdown's (done in part: a table shows a handle for each row and column while the caret or the pointer is at it. A handle opens a menu to insert, move and delete rows and columns, to align a column and to delete the table. The widget draws the alignment. Open: dragging a handle to move a row or column, and buttons on the lines between cells)
- Images and other assets through the host trait (done: the `Assets` trait hands over the pixels of a picture and keeps a file the user brought. The widget draws a picture in the text where its image stands, no wider than the text, and shows the source as well while the caret is at it. `insert_image` and `insert_asset` put an image at the caret. Reading a picture from the clipboard or a dropped file is left to the host)
- Math with `mitex` and Typst (done: `$x$` in a line is a `math` atom and `$$` lines hold a `math` block, typed and left like code. The widget asks the host's `MathRenderer` for pictures. A formula in a line stands on the line of the text around it. The demo implements the trait with MiTeX and Typst behind the `demo` feature)
- External file changes diffed into the tree (done: `Editor::sync_blocks` compares new blocks with the tree and writes only what differs, so blocks that stayed keep their identity and the caret stays in its text. The widget looks at the file at every key and click. It takes a changed file in when nothing is unsaved, and tells the user otherwise. On the one megabyte note a file with three changed places takes 60 ms)
- Android `InputConnection` bridge, soft keyboard, touch selection handles (done: `folio-android` brings a Java view that the soft keyboard talks to. The keyboard edits the Markdown of the block under the caret, with composing, corrections and suggestions, and the editor takes over what changed. A finger scrolls, taps, and selects a word by resting on it. A selection made by touch has a handle at each end. The text keeps clear of the bars of the system and of the keyboard. Tested in an emulator with Gboard and with HeliBoard, which composes words. Open: a phone, a handle for the caret alone, scrolling while a handle is dragged to the edge, copy and paste without a keyboard, and saving in the demo)
- A sync example with two processes (done: `folio-demo note.md --listen 127.0.0.1:7878` and `folio-demo --connect 127.0.0.1:7878` edit one document over a socket. The document keeps the updates of its own changes for the host, and the widget hands them out and takes the other side's in)

## Milestone three: the web view in mindstream-notes

mindstream-notes replaces Milkdown with Folio on every platform it ships: Tauri on Windows, Linux, macOS and Android, and the browser build. The design is in [design.md](design.md#the-web-view).

### Before Folio notes exist: a mindstream release

- A note whose payload schema is newer than the client knows is read-only there. The client shows its body and asks for an update, never writes its state or body, and still allows renames and moves
- A pull that brings another schema while the device has unpushed edits keeps them as a conflict copy instead of dropping them

### Slice 1: spike

Built locally, with mindstream pointing at this repo by path.

- `folio-web`, the core in Wasm
- The view model in the core: shown text, revealed markers, styles, structure
- `packages/folio-codemirror` with paragraphs, headings with their prefix, inline marks, links, nested lists and task boxes
- Undo, two copies of a note syncing live, and the check that CodeMirror's text equals the projection

Exit test, on every platform: typing, selection by mouse and touch, German dead keys, one CJK input method, Gboard and one other Android keyboard, autocorrect and paste work. Opening the 1 MB note and typing in it is no slower than Milkdown on the same device. The size of the Wasm and the time to start are measured and explained. One screen reader reads the note and follows the caret.

Status: built, and tried only in headless browsers so far. In Chromium, Firefox and WebKit, driven through Playwright, typing, headings, marks, bracket pairs, undo and two copies syncing work, and a simulated input method composes in Chromium. In mindstream's dev build on one desktop machine, the 1 MB note against a plain Crepe:

| | Folio, two live copies | Milkdown |
| --- | --- | --- |
| Open, Chromium and WebKit | 1.7 s and 1.5 s | 17 s and 24 s |
| A key | 2.3 ms and 2.0 ms | 62 ms and 82 ms |
| Enter | 23 ms and 18 ms | 1.6 s and 80 ms |

A key costs the lines it touches: the projection keeps the view's text as lines and answers with what changed in them. The Wasm is 1.46 MB, 521 KB with gzip, built with LTO and without its name section. About 29 % of its code is Yrs, 15 % the Markdown crate, 11 % pulldown-cmark and 18 % the editor and model, and 240 KB are data, mostly the HTML entity names and Unicode tables.

Still open: the app's real webviews on Windows, macOS, Linux and Android, real dead keys, a CJK input method and Android keyboards, touch, and the screen reader. mindstream's branch `feat/folio-spike` has a page for that at `/folio-spike`, also in its command palette.

### Slice 2: the rest of the editor

- Tables as a block widget with an editor per cell (done: the cell with the caret has an editor, the others are drawn. Arrows, Tab and Enter move between cells and out of the table. Buttons at the active row and column open their menus)
- Images with paste, dropped files and dragging to move them, math, code highlighting, Mermaid (done: the host's `storeFile` keeps pictures. A dragged picture or selection moves as one undo step. KaTeX draws math, pele draws Mermaid, and CodeMirror's language parsers color code)
- Slash menu, completion, selection toolbar, link popover, find bar, block handles, drawn by mindstream (done: each draws through a surface a host can replace, with plain ones in the package)
- The host's own toolbars, for the desktop and above a phone's keyboard (done: a `commands` surface gets every button's state and runs it. `selectionToolbar: false` leaves selected text to the system's menu on a phone)
- Remote cursors and presence (done: a selection travels as sticky bytes in the `folio` field of a y-protocols awareness that `createFolio({ awareness })` takes, or through the host with `presence` and `setPeers`. Each peer shows with its caret, name and selection)

Status: built, and tried in headless Chromium, Firefox and WebKit and in happy-dom. `createFolio` makes an editor in one call, and the demo shows two replicas of a note with each other's carets. `pnpm build:demo` makes a static build for GitHub Pages. Not tried yet: mindstream's own surfaces and awareness, touch on tables and handles, and screen readers in tables. Open: dragging a table row or column, and an image's width.

Typing on a divider used to leave the text in the block's buffer, where the document could not keep it. It now starts a paragraph behind the divider.

### Slice 3: mindstream integration

What mindstream-notes uses of Milkdown, and what Folio still lacks for it, as of mindstream `5294c952`. Most of it goes through `NoteEditor.svelte`.

Storage and sync:

- Folio notes are payload schema 3 of the note kind `markdown`, created only in a vault that opted in. New notes there are Folio notes, existing ones convert on request, one at a time or all at once
- Note links keep the form `[Title](mindstream://note/<id>)`, and mentions `[@name](mindstream://user/<name>)`. Runs of blank lines become `<br>` paragraphs on conversion, so spacing survives. Folio's canonical spelling is accepted once
- The backend links the Folio crates and writes the body from the state. Today `storage-core/src/yrs_doc.rs` (whether a note has content, its live strings), `sync-core/src/sync/apply/notes.rs`, the asset sweep and `bring_shown_assets` in `storage-core/src/sharing.rs` read the `prosemirror` fragment that y-prosemirror writes. The last two have to find `asset:mindstream/<id>` in Folio's image atoms
- A note without state is seeded from its body the same way on every device, so two seeds merge into one copy. `seedUpdate(markdown)` gives that seed: the same bytes on every device, with a client id and block ids hashed from the body, so seeds of different bodies merge as two copies. The host passes the state and the body, `createFolio({ state, markdown })`, and the editor seeds a state whose state vector is empty, an empty `Y.Doc`'s too, but not one whose blocks were all deleted, so later edits carry the editor's random client id
- The room's provider takes a `Y.Doc` and its awareness. With Folio it takes the `Folio` of `createFolio`, which acts as the `Y.Doc`, and the same awareness, which `createFolio({ awareness })` reads and writes. Saves stay as they are: a local edit and an update from the room save, state just pulled from SQLite does not (done: `Folio.on('update', (update, origin) => ...)`, `off`, `stateVector`, `encodeUpdate` and `applyUpdate(update, origin)` act as a `Y.Doc` does. The update of each transaction comes from Yrs' `observe_update_v1`, not from a diff of state vectors, which a deletion leaves as they were. A call into the core that writes several transactions reports them merged into one)
- Before a conversion either way the device keeps a history snapshot and the exact previous state for 30 days. A Folio note can be turned back into a classic note until Milkdown is gone

The editor's API, in `folio-codemirror`:

- Read-only, for notes in the trash, view-only shares and the history view (done: `readOnly` in the options and `Folio.setReadOnly` while a note is open. The core's `Session` refuses every local edit, so commands, table cells, dropped files and replacing in the find bar respect it, while updates from peers still come in)
- Replacing the note with new Markdown by the smallest change, so text a peer is editing elsewhere survives. History restore, browser recovery and the onboarding editor need it, outside undo: the history has an undo of its own for a restore (done: `Folio.replaceMarkdown` over `Editor::sync_markdown`, whose changes undo does not track. It works while read-only and calls `onChange(true)`. The user's own steps from before it stay on the undo stack, as with ProseMirror's `addToHistory: false`)
- `insertMarkdown` on `Folio`, for templates and the plugin effect `insertMarkdown` (done: over the core's `paste`, one undo step)
- `run(command)` on `Folio`, for mindstream's command bus, and an option that leaves every key Folio binds outside a menu, other than Enter, Backspace, Delete, Tab, Shift-Tab and the arrows, to the host, whose bindings the user can change, in the main view and in the editor of a table cell (done: `run` takes the core's command names, the `commands` surface's, `link` and `find`, and answers whether anything changed or opened. `hostKeys` binds none of those keys, but still keeps them from the browser, whose own undo, bold, line break, find and address bar would act behind the core or outside the note. `editKeys` and `fixedKeys` in `commands.ts` list them). The native menu's Undo asks the bus for `editor.markdown.undo`, which the catalogue no longer has, and falls back to `execCommand('undo')`. That has to reach `run('undo')`
- The headings of the note, with their level and place, and a way to scroll to one, for the outline. It queries `h1` to `h6` in the DOM today, which a CodeMirror view does not have, and lines out of view are not drawn. `NoteEditor.svelte` also hides the note's title above the text when the note opens with a heading of level 1 that says the same (done: `Folio.headings()` lists `{ level, text, from }` in order, from the core's block tree, with headings in quotes, callouts and list items. `text` has no Markdown and shows atoms as their text. The host reads it again on `onChange`. On the bench's 1 MB note, 5,631 headings in 28,155 blocks, it costs about 3 ms natively, mostly a string per heading, against 0.3 ms for a key; a note with tens of headings costs microseconds. `Folio.reveal(from)` scrolls the line to the top, puts the caret there, behind a heading's marker, and focuses the editor)
- Focus at the start and at the end of the note. A click below the last block puts the caret at the end (done: `Folio.focus('start' | 'end')`)
- A placeholder in an empty note (done: `placeholder`, shown while the note is one empty paragraph)
- Undo that survives the webview unloading a hidden window: dropped. A note starts with empty history after a reload, as after a quit, where mindstream snapshotted prosemirror-history.
  On yrs 0.28 an undo that restores deleted text links the original item to its copy only in memory (`Item.redone` is `pub(crate)`), so a saved stack replays wrong edits after any earlier undo. Full history needs a change upstream in yrs
- Undo across a hidden tab that mindstream unmounts to save memory (done: the host keeps the core alive. `Folio.detach()` closes the view and hands over the core with its history, and `attachFolio(core, options)` opens a view on it again. `canUndo` and `canRedo` on `Folio` and on the core)
- Options to turn off math, Mermaid, auto-pairing and callouts: done. They are on `FolioOptions` and switch while a note is open through `Folio.configure`. Each changes only drawing and typing, never the note's Markdown. Block handles on a phone have no option yet. The browser's spell check is on or off by a setting in the browser build (`spellcheck`, which `Folio.configure` switches). In the apps it is always off, along with autocorrect, since mindstream's own checkers do that work
- Pictures whose URL comes later: mindstream resolves `asset:mindstream/<id>` to a blob URL asynchronously and again after a sync brought the file (done: `imageUrl` may answer a promise, with a placeholder until it settles, in the main view and in table cells. The editor asks once per `src` for the life of the view. `Folio.redraw()` asks again and shows the old picture until the new URL comes)
- Files (done: every pasted or dropped file goes to `storeFile`, which answers `undefined` to turn it down. When it turns down every pasted file, the clipboard's text is pasted instead. A kept picture goes in as an image, told by its type or, where a native drag left the type empty, by its extension. Any other file goes in as a link with the file's name, through the core's `insert_link`). Still open: mindstream takes files dropped on the pane around the text, and Folio only drops on its own view
- Slash items for a picture, a Mermaid diagram and headings 4 to 6 (done: Image asks for a file with the picker of the toolbar's `image` and shows only with `storeFile`. Mermaid diagram puts in a block as the `diagram` tool does and shows only with `mermaid` on. `folio-web` adds Image, since the native view has no picker yet)

Links, mentions and checkers:

- A host hook for the look of a link by its address (done for classes, attributes, a tooltip and an element after it: `host.linkLook`, asked again on `redraw`). It covers links by their `href`, wikilinks and mentions. mindstream marks a note link to a note in the trash or gone and the user's own mentions. Still open: the text a link shows, such as a note link as `[[current title]]`. A setting opens a link or a wikilink on a plain click (done: `openLinksOnClick`, which `Folio.configure` switches, follows one drawn as a link, away from the caret, and as a function lets the host decide per link)
- Text checkers in the web view (done: `host.check`, `host.diagnosticMenu`, `Folio.recheck`, `uncheckedLinks` and `spellcheck`). Segments go to the host in offsets of their own, since prose and the view's text don't line up: hidden markers, atoms shown as their source. All offset mapping is in `folio-web`, and findings follow edits through the core's sticky positions, not through mapping in TypeScript. The kinds map onto `Severity`: spelling is Error, grammar Warning, style Hint. A check covers every block with prose on open, then only blocks whose text changed since their last whole check, so the first check of a long note goes to the checkers in one piece

On the mindstream side:

- `NoteEditor.svelte` is built around `createFolio`. The y-prosemirror parts go: the seed, the watch for unknown content, the undo snapshot and the presence of the source pane
- mindstream's components become surfaces: its toolbars through `commands`, `FindBar` through `find`, the wikilink and mention menus through `completion` with `kinds: ['wikilink', 'mention']`, which leaves the slash menu to Folio. The selection toolbar is off on phones
- `host.complete` gives the notes for `[[` and the people for `@`, who come from the note's share. Settings turn wikilinks and mentions off one by one
- Folio's own mention atom is off for mindstream, for the whole vault: `createFolio({ mentions: false })`, `seedUpdate(body, { mentions: false })` and `folio_editor::note_syntax(false)` in the backend. A typed `@name` stays text, and the `@` menu commits mindstream's link. All three have to agree, since a `@name` is an atom under one syntax and text under the other
- No source or split mode for Folio notes. Plugin note kinds keep theirs
- Milkdown runs in more places than the note: the read-only view of the history and of plugin docs, the diff view of the history, the onboarding editor, the builder of demo notes, which makes state and body without a view and needs the seed above, and the renderer of Kanban descriptions, which can stay on remark
- About 160 lines of `app.css` style `.milkdown`, `.ProseMirror` and `--crepe-color-*`. They move to the `--folio-*` variables
- Tests that find the editor by `.ProseMirror` or `.milkdown-*`: about 15 browser specs, the app and multi-device specs, and the unit tests of the toolbar commands and the Markdown actions

Still to decide:

- Pasting rich text. Folio pastes Markdown, so HTML from a browser arrives as plain text
- What reads the saved body: backlinks look for `](mindstream://note/`, the word count and the words a history version adds come from regular expressions in Rust with a copy in TypeScript, and the exports parse it with remark. Whether they still work with `<br>` paragraphs, `<div data-block>` and the tags of marks without syntax
- mindstream's Code block key turns the line into code and its toolbar button puts a new block in. Folio has both: the slash command turns the block, the `code_block` tool puts one in. Which one the key and the button run
- The diff view of the history: a diff of the Markdown, or a view of Folio's own

### Default and cutover

Folio becomes the default for new notes once it has live collaboration with remote cursors, screen reader support as good as Milkdown's on every platform, and every feature of slice 2. Then the remaining notes convert and Milkdown goes.

## Later

- A native mindstream client and its Wasm plugin host
- Public release under MIT and Apache-2.0, when mindstream's integration needs public builds

## Open checks

- `<br>` as the empty paragraph marker, tested in Obsidian and on GitHub
- The tags of the exact codec, `<strong>`, `<em>`, `<del>`, `<code>` and `<span data-mark>`, rendered in Obsidian and on GitHub
- `mitex` coverage over the math in real notes
- Masonry on Android, tested on a device (in the emulator it draws and takes touch and keys, with OpenGL. The emulator's Vulkan hands out no frame to draw on, so the demo picks OpenGL there. Not tried on a phone yet)
