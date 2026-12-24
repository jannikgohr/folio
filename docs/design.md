# Folio design

Folio is a rich text editor library written in Rust. It edits like Obsidian's live preview and stores a structured document like Milkdown. There is no source mode. Markdown is the file format and the editing language, and a block tree in Yrs is the document.

`folio` is a working name.

## Goals

- One editing mode that is good enough to make a source view unnecessary.
- A document model that merges edits from several devices without a server deciding the outcome.
- Markdown files on disk that other tools can read.
- Windows, Linux, macOS and Android from one code base.
- The editor features of mindstream-notes, ported as extensions.
- A web view on the same core, so mindstream-notes can replace Milkdown with Folio.

A general plugin ABI is out of scope for version one.

## Editing model

The document is a tree of blocks. Syntax markers such as `**` or `#` are not stored. The view draws them around the cursor for inline marks, links, atoms, heading prefixes, the fences of code and math and the line of a divider. List bullets, quote bars and tables stay structural. The user changes them with keys, input rules and menus. At the caret every line of the block shows a pale `>` for each quote around it, as its heading prefix would show, but the `>` is drawn, not text: the caret steps over it and Backspace at the start does what it did without it. Making it text would need rules for deleting one `>` from a line in the middle of a quote, which splits the quote. A table cell shows none, since its row holds the `>`.

### The block buffer

While the cursor is inside a block, the editor keeps that block's inline content as a local Markdown string, the buffer. A keystroke edits the buffer. The inline parser runs over the whole buffer and the result is diffed into the block's Yrs text.

One rule holds at every moment. The Yrs text equals `parse(buffer)`.

After a local edit it holds because the editor writes `parse(buffer)` into Yrs. Half-typed syntax such as an unclosed `**` is literal text in Yrs until it parses as a mark. Peers see literal characters, never half-open marks.

A heading's buffer also starts with its prefix, such as `## `, and the rule covers the level as well. Typing or deleting a `#` changes the level. A buffer that no longer starts with one to six `#` and a space makes the heading a paragraph, with the rest as literal text. Backspace right behind the prefix also makes it a paragraph, so leaving a heading still takes one key. A paragraph whose buffer comes to start with such a prefix turns into a heading. Typing that gets it there is one undo step and the new heading another, as for any input rule. A paragraph whose text only starts like a heading keeps a backslash in front of it in its buffer. Deleting an escaped character takes its backslash along, so the backslash never turns into text of its own, and deleting any part of a character reference such as `&amp;` takes all of it.

The buffer of a code or math block stands between its fences, as in the file: `` ```rust ``, the code and `` ``` ``, or `$$`, the formula and `$$`. They are edited like any text, the way Obsidian lets you. The opening fence names the language. Fences that are no longer whole make the block a paragraph with the whole buffer as its text, and a paragraph whose buffer becomes a whole fenced block turns into code or math. A file reads those texts the same way, since a paragraph cannot start with a fence. Blocks without the caret show only their code.

A divider's buffer is its line, `---`, and edits the same way. A paragraph whose buffer becomes a line such as `---`, `***` or `___` turns into a divider at the third mark, and a divider whose line stops being one is a paragraph again. A paragraph whose text only looks like such a line keeps a backslash in front of it in its buffer. Enter on the line starts a paragraph below it, or above it from the start of the line. Away from the caret the divider shows as a rule.

An empty quote or table holds no text, and its buffer stays empty. The first text typed or pasted there writes the block it takes into it, a paragraph into a quote or a row with a cell into a table, and goes there. Deleting that text again takes the block back out. Nothing is written while the caret only rests there, so two replicas that look at the same empty quote do not each add a paragraph.

When anything else changes the block, a remote update or a command such as a mark toggle, the editor rebuilds the buffer as `serialize(text)` and maps the selection through Yrs sticky indexes. The rule then holds because the serializer is exact, see below. The user's unparsed markers survive a rebuild because they are literal text in Yrs. The one visible cost is spelling. If the user wrote `__bold__`, the rebuilt buffer says `**bold**`. A block nothing else touched keeps its buffer.

### The exact codec

`parse` and `serialize` are total, and for every content `c` a document can hold, `parse(serialize(c)) == c`. Nothing is dropped and nothing is added, marks included. Opening a block therefore never changes it, and a merge cannot leave content the buffer fails to show.

Markdown markers alone cannot do this. Emphasis cannot start or end at a space, a closing `**` between a parenthesis and a letter does not close, and marks cannot cross. So the inline syntax has a second spelling for every mark and atom, and the parser reads both.

| Content | Markers | Tag |
| --- | --- | --- |
| strong | `**a**` | `<strong>a</strong>` |
| em | `*a*` | `<em>a</em>` |
| strike | `~~a~~` | `<del>a</del>` |
| code | `` `a` `` | `<code>a</code>` |
| link | `[a](href "title")` | `<span data-mark="link" data-href="…">a</span>` |
| mention | `@alice` | `<span data-atom="mention" data-user="alice"></span>` |
| any other mark |  | `<span data-mark="name" data-key="value">a</span>` |
| any atom without syntax |  | `<span data-atom="kind" data-key="value"></span>` |
| any character | `a`, `\*` | `&#42;` |

`<b>`, `<i>` and `<s>` are read as well. Obsidian and GitHub render the named tags as the same formatting and show the content of a span unstyled. This rests on their documented HTML support and still needs a check in both, see the open checks in the plan.

The serializer never guesses whether markers will work. It writes markers, parses its own output and compares. A mark the parser did not read back at its markers becomes a tag, outermost first, until the output parses to the content. Tags pair by name with the nearest opening tag, whatever stands around them. With every mark a tag and every special character escaped, no marker is left that could be read differently, so this search always ends at a spelling that works. Escapes are then removed one at a time where the result still parses the same.

Tags show up in files only where markers fail. Crossing marks after a merge are the usual case. Bold over `ab` and emphasis over `bc` come out as `<strong>a*b*</strong>*c*`.

Two things follow for extensions. A mark or atom kind this build does not know passes through the buffer and the file as a span, unchanged. And no kind can exist without a spelling, since the span covers all of them.

A kind can bring a nicer spelling. A `Syntax` holds a list of rules, and each rule implements `InlineSyntax`:

- `starts` names the punctuation characters the spelling can start with.
- `read` looks at one such character in the source of a block and returns an atom and where its source ends.
- `write` returns the source for an atom.

The parser asks the rules before it looks for Markdown, outside code. The serializer checks what a rule writes the way it checks everything else: it reads the answer back, and an atom that does not come back the same is written as a span. Text that a rule would read gets a backslash. So a rule can refuse an atom, or be wrong, and the file still holds the content.

Wikilinks and mentions are two such rules, `Wikilinks` and `Mentions`. `Syntax::standard()` has both and `Syntax::core()` has none. An editor takes its syntax from the host, which uses the same one to load and save files. Rules add atoms for now. Marks and blocks keep the spellings above.

### One entry point

The `Editor` owns the document and the buffer. A document only changes through `&mut`, so typing, commands and remote updates all pass through the editor, and it brings the buffer up to date before it returns. No caller can leave the two out of step.

### Positions

A line break inside a block is the character U+000A. The view shows it as a line break, which is how Obsidian shows a single newline, and a file holds it as a plain newline. The hard break spellings of CommonMark, a backslash or two spaces before the newline, stay in the text as they are.

A position is a block id, an offset into the block's text and an affinity. Offsets count UTF-8 bytes, and an inline atom counts as one. The affinity says which neighbor the position belongs to when marker text sits between two characters.

Positions that must survive edits, such as the selection, diagnostics and search hits, are Yrs sticky indexes. UTF-16 offsets appear only where Android and accessibility APIs demand them.

## Document model

### Yrs layout

```
blocks: Y.Map<block id, Y.Map>
  kind:     string
  a.<name>: attribute value, one key per attribute
  text:     Y.Text, format attributes carry marks, embeds carry atoms
  children: Y.Array<block id>
root: Y.Array<block id>
```

Blocks live in one flat map and parents hold arrays of child ids. A move rewrites two id arrays and leaves the block untouched, so text typed on another device during the move survives. Every block has `text` and `children`, even when its kind uses neither. Changing a paragraph into a list item is then one write to `kind`. A removed attribute holds null rather than losing its key. Yrs cannot undo the removal of a key once a value set there later was undone and the redo stack emptied, so undo would turn a level 2 heading back into one without a level.

Marks are Yrs format attributes. `strong`, `em`, `strike` and `code` hold `true`. `link` holds a map with `href` and `title`.

Names of marks, atom kinds and attributes are an ASCII letter followed by letters, digits, `-` or `_`. Attribute values are any string. The span spelling depends on this, so `set_inline` refuses other names and reading a document leaves them out.

Each change to a block's text is its own Yrs call: remove, insert with attributes, or format. `Text::apply_delta` would do it in one, but in Yrs 0.28 a deletion inside a delta records formats that lie behind it as already in effect, and the next insert in the same delta gets the wrong marks.

Wikilinks, mentions, images and inline math are embeds in the Y text. A mention is `@` and a user name at the start of a word, so every such word in a note is one, whether the user exists or not. An `@` inside a word, as in an email address, is text. An atom is one unit and cannot be half-selected. Two people who change the same atom at once get last writer wins. Links with free text labels are a mark over real text.

List items are blocks with children. There is no list container. Adjacent items of the same kind form a list when rendered and exported. Indent and outdent are moves.

### Schema

Node kinds register in a `Schema` at startup. A node spec says whether the block has rich text, plain text or none, and which kinds it accepts as children. Built-in kinds use the same registration as extensions. Wasm plugins cannot add node kinds.

### Repair

Concurrent edits can produce a tree the schema forbids. Every reader sees the tree through one pure repair function, so all peers agree on the result without writing anything. A write only happens when the user next edits the affected block.

- An id listed twice, or inside its own subtree, counts once. The first occurrence in document order wins.
- An id with no block entry is skipped. A concurrent delete beats a concurrent move.
- A block whose parent does not accept it moves up to the nearest ancestor that does, placed right after the subtree it came from.
- A block of unknown kind keeps its kind and renders as an opaque source block.
- A block entry that no parent lists is ignored. If the caret is in such a block after a merge, the editor closes the buffer.
- A container with a missing required child, such as a table without rows, gets an empty child with an id derived from the parent's. This rule arrives with tables.

Repair lives in `folio-model`, so no view code can see an invalid tree.

The document keeps the repaired tree and updates it with each change, since building it reads every block. A change to a block's text is written into the tree. A change to the structure moves the nodes it concerns, but only while the tree mirrors the stored state one to one. After a merge that left a block listed twice or in a parent that does not accept it, and in any case the step does not cover, the tree is built from scratch. The repair function stays the one definition of the tree, and a property test compares the two after every change.

Writes follow the repaired tree too. Deleting a block deletes what the tree shows below it. A block that a second parent also lists after a concurrent move, and that the tree shows elsewhere, is left alone.

### Undo

The Yrs `UndoManager` tracks transactions with the local origin. Remote edits never enter the stack.

The editor decides where a group ends. A command is one group. Typing joins one group until a word starts, a command runs or the selection moves, so undo takes back a word at a time. A host that wants groups by time ends them from a timer. Next to each group the editor keeps the selection before and after it, and undo and redo put it back. A command that changes nothing opens no group and leaves the last one alone. A group that leaves the document as it found it is no step: Yrs passes over one whose items cancel out, and the editor goes on over one that only swapped text for the same text, such as a letter typed and the same letter in front of it deleted.

## Editing commands

The selection is a pair of positions, anchor and head, which may be in different blocks. The buffer belongs to the head's block. The ends of a range hold on to the text between them, so a selection stays around its text when markers appear next to it.

| Key | At a caret | Special cases |
| --- | --- | --- |
| Enter | Splits the block. The second half is a paragraph, or a list item after a list item | An empty list item moves out one level or becomes a paragraph. An empty last paragraph leaves its quote. Code takes a line break, and a third Enter at the end of code leaves the block. Behind an item with children the new item is the first child |
| Shift+Enter | Breaks the line inside the block, which Markdown writes as a soft break | A heading holds one line, so there it splits the block like Enter |
| Backspace at the start | Joins the block to the one before | A heading or a top-level list item becomes a paragraph first. A nested item moves out. The first block of a quote leaves the quote. A divider in front is removed. An empty block that opens the document goes |
| Delete at the end | Joins the next block to this one | A divider behind is removed. An empty block in front of a table, code or a quote goes |
| Tab, Shift+Tab | Makes the block the last child of the one before, or moves it out behind its parent | On the way out the siblings below come along as children, so no line moves on the screen |
| Move up, move down | Swaps the block with a sibling | A table cell stays where it is |
| In a table | Tab and Shift+Tab go to the next and the previous cell, Enter to the cell below | Behind the last cell and below the last row the table grows by a row. Backspace and Delete do not join cells. In a table without text they remove it and leave an empty paragraph |
| Ctrl+Enter | Starts a paragraph behind the block, or behind the quote at its end | This is the way out of a code block or a table from anywhere in it, and out of a quote without an empty line first |
| Ctrl+Shift+Enter | Starts a paragraph in front of the block | The way to write above code or a table that opens the document |

Down on the closing fence of a code block that ends the document also starts a paragraph below it, and Up on the opening fence of one that opens the document starts a paragraph above it. So does Enter behind the closing fence or in front of the opening one, anywhere in the document. A table does the same from its last and its first row. The line this makes goes again with Delete or Backspace while it is empty. Backspace on the empty line of an empty code block turns it into a paragraph. Tiptap leaves code the same three ways, and Typora uses Ctrl+Enter.

A selection across blocks is deleted by joining the end of the last block to the start of the first. Children of a deleted block that lie behind the selection move up behind the block that stays. A table that the selection covers from the start of its first cell to the end of its last goes like any other block. A selection that starts or ends inside a table only takes text and every block stays, since removing cells would leave rows of different lengths. A selection over the whole document leaves one empty paragraph, so no list marker or heading level stays behind.

Markdown typed at the start of a paragraph changes the block: `# ` to `###### ` make a heading, `- `, `* ` and `+ ` a list item, `1. ` a numbered item, `> ` a quote. `[ ] ` at the start of a list item makes it a task. A paragraph that says ` ```rust ` becomes a code block on Enter, and a line of cells such as `| a | b |` becomes a table with that head. The typed characters are their own undo group, so one undo brings them back as text.

A mark toggle turns the mark on over the selection, or off when all of it has the mark. Blanks at both ends of the selection keep their marks as they are, so the result can be written with Markdown markers. At a caret it writes the pair of markers around the caret, so what is typed next has the mark. Blanks typed into an empty pair go in front of it, since a marker with a blank behind it does not open. The same key again takes an empty pair away.

Find and replace looks in the content, not in the Markdown. Markers never match, and a word that is half bold is one word. A match stays inside one block and does not cross an atom. Replacing all matches is one step for undo.

An opening bracket, `(`, `[` or `{`, brings its closing one or wraps the selection. A closing bracket typed in front of the same one steps over it, and Backspace inside an empty pair takes both. Code is left alone. Quotes and backticks do not pair.

Diagnostics come from the host. The editor cuts the document into segments, one per block of prose, and marks code and atoms in each as not prose. The host checks them when and where it likes and hands its findings back with the segment it checked. If the block was edited meanwhile, a finding moves to where its text is now, or is dropped when that text was changed. A finding is attached to the content and follows edits. Text that moves to another block, as in a split, loses its findings, and the host checks the changed blocks again. Nothing changes the document until the user takes a fix.

`[[` and `@` in front of the caret open a completion menu. The trigger is worked out from the buffer and the caret every time, so it cannot drift from the text: the nearest `[[` on the line with no `]` behind it, or an `@` at the start of a word. The host supplies the items and the Markdown each one becomes. Escape closes the menu until the caret leaves that trigger. Code has no menu.

The clipboard carries Markdown. A paste of one paragraph is text. A paste of several blocks splits the block at the caret, and the first and last pasted block join the two halves, so cutting text and pasting it back changes nothing.

Commands are written as scenarios: a Markdown document with `|` for the caret and `«` for the anchor, a list of keys, and the document expected afterwards. `a|b` and Enter give two paragraphs with the caret in front of `b`.

## Markdown

`pulldown-cmark` finds block structure on import. Folio takes only the structure from it. The text of each block is cut from the file as source, with the quote markers and indentation of its containers removed, and goes through Folio's own inline parser. That is the parser the block buffer uses, so import and live editing cannot disagree. Folio has its own serializer.

Saving normalizes to one output style. A file may change once when first saved.

### What import produces

| Markdown | Block |
| --- | --- |
| Paragraph | `paragraph` |
| ATX or setext heading | `heading` with `level` |
| List item | `list_item`, with `ordered`, `start` and `checked` |
| Block quote | `quote` |
| Fenced or indented code | `code_block` with `info` |
| Thematic break | `divider` |
| `---`, lines, `---` at the start of the file | `frontmatter` |
| GFM table | `table` with `align`, holding `table_row` blocks of `table_cell` blocks |
| HTML block, footnote definition | `opaque`, which keeps its source |
| A line that holds `<br>` | `paragraph` without text |

- The first paragraph of a list item is the item's text. Its other blocks are children.
- A numbered item carries `start` when it begins a list that does not start at 1, or that follows another numbered list directly. On export the second of two such lists uses `)` after its numbers, which is how CommonMark tells them apart.
- `[ ]` and `[x]` at the start of an item make it a task. A box alone on its line ends the item at the next blank line, as an item that starts blank does in pulldown-cmark, so `- [x]`, a blank line and an indented code block is a task and a code block below it. A task without text is written `- [ ] <br>`, which keeps the blocks after it inside the item.
- Link reference definitions are resolved. `[text][label]` comes out as `[text](url)` and the definition is gone. That also holds inside a footnote, whose source changes to the inline link.
- The first row of a table is its head. A cell holds inline content on one line. In a file every pipe in a cell is written `\|`, also inside code, as GFM reads it. Rows that are shorter than the widest one are filled up with empty cells.
- A list item without text is written `- <br>`.
- Math is stored as LaTeX. In a line of text it is `$x^2$`, an atom, and prices are told apart from formulas the way Pandoc does it: no blank behind the opening sign, none in front of the closing one, and no digit behind it. On lines of its own it stands between two lines of `$$` and is a block of plain text, typed and left like a code block. The host draws formulas through the `MathRenderer` trait. The demo does it with `mitex`, which converts LaTeX to Typst, and Typst itself. A formula that fails shows its source and the reason. A block shows its picture in the middle of the line, and its source with the picture below while the caret is in it.
- Mermaid blocks are plain code blocks for now.
- A quote whose first paragraph starts with `[!type]`, as in `> [!note] Title`, is a callout, written the way Obsidian and GitHub write them. The document keeps an ordinary quote with the marker as text, so the file is the same in every other app. The core tells the views which quote is a callout, its type, its color and its icon. The marker shows at the caret, and away from it a known type shows its icon in its place. A callout without a title shows its type as one away from the caret. A click on the icon puts the caret behind the type, and a click on that title puts it behind the marker. Text typed right behind the marker gets a space in front, since a letter there would end the callout. A fold sign behind the type stays in the file, but Folio does not fold. The web view draws callouts. The Masonry widget shows them as quotes for now.

Inline, any complete HTML tag or comment that is not one of the mark tags is an atom of kind `html` that keeps its source. `<https://example.com>` and `<me@example.com>` are links and are written back the same way. Character references such as `&amp;` and `&#38;` stand for their character.

### Export is exact too

Blocks follow the same rule as inline content. For every tree, `import(export(t)) == t`.

Text that would start a block is escaped. A paragraph that says `# not a heading` is written `\# not a heading`, and `1. x` becomes `1\. x`. Blanks at the start of a line or the end of a block, and line breaks that would end the block, are written as character references such as `&#32;` and `&#10;`.

The serializer does not decide this by rules alone. It asks the importer. Each block's text is placed where the writer will put it and read back, and a spelling counts only if the importer returns the same text. The search is the one from the inline codec: write it plainly, and if that fails escape everything that could matter and take the escapes back one at a time.

Text with a `~` or a `[` is also read the way other apps read it. Folio takes a single `~` for text, but GFM apps pair single tildes into strikethrough, each by rules of its own. And Folio forms no link around an autolink, since links do not nest, but CommonMark does. A spelling counts only if neither cmark-gfm's tilde rule nor pulldown-cmark strikes or links anything Folio does not, and pulldown-cmark strikes everything Folio strikes with tildes. So `~5 minutes` stays as it is, `~a~` becomes `\~a~`, `\[<https://a.b>](/u)` keeps its backslash and `~~e~~~~e~~\\.` keeps its tildes bare. Tilde escapes are taken back apart from the others, so a backslash that must stay does not keep them.

Before a save replaces a file, Folio imports the whole output and compares it with the tree. If the two differ, the save fails, names the first block that differs and leaves the old file in place. The new file is written next to the old one and renamed over it.

Trees are compared in a canonical form, since some attribute values mean the same thing. A heading without a level is level 1, and a list that starts at 1 says nothing about its start.

Markdown has no syntax for every block a document can hold: a kind an extension added, an attribute without a place such as a color on a paragraph, or an opaque block whose text is no longer an HTML block or a footnote. Such a block is written between two tags, in the way a mark without syntax is written as a span:

```
<div data-block="callout" data-text data-tone="warn" data-level=2>

The text of the block.

Its children.

</div>
```

The first attribute names the kind. `data-text` without a value says that the first block inside is the text of the block itself. That text is a paragraph, or a code fence when it is plain text of several lines. A string stands in quotes, a number and `true` or `false` stand bare. To any other Markdown reader both tags are HTML blocks and what stands between them is Markdown. A tag without its partner stays an HTML block.

Only a kind or an attribute whose name is not an ASCII letter followed by letters, digits, `-` or `_` has no spelling. The check before a save reports it, the save is refused and the document is unharmed.

## Storage and sync

The core stores nothing. The host loads and saves Yrs updates and Markdown files through a trait. The library ships an in-memory and a plain file implementation for tests and the demo.

When another program changes a `.md` file, Folio parses it, matches blocks against the current tree by content and writes only the difference. Matching goes in steps, list of children by list of children:

1. Blocks that are the same with all that is below them stay. For long lists these are found the way a patience diff does it, from the blocks that occur once on each side.
2. Between them, blocks of one kind with the same text are one block whose attributes or children changed.
3. Then a block whose text was edited is the next new block of its kind that reads alike.
4. What is left pairs up by its place where the kinds agree. The rest goes and comes.

A block that is matched keeps its identity, so the caret, a selection and what other replicas did to the block stay. The change is not the user's, and undo skips it. A stretch of more than 512 blocks in which nothing stayed is replaced as a whole.

The widget looks at the file's time of change at every key and click. If nothing is unsaved it takes the file in. Otherwise the document stays and the user is told that a save will replace the file.

A host that syncs asks the document to keep its updates. Each transaction that was made here, undo included, gives one, and what came from another replica gives none, so nothing is sent back to where it came from. For that to be enough, taking in an update must change nothing beyond the update itself. Yrs would also delete formatting markers that a remote deletion left redundant, but only on the replica that takes the update in, and a later insert on the sending replica can rely on such a marker for its marks. That cleanup is off. Redundant markers stay in the document and cost a few bytes each. A replica that joins gets the whole document first, and the caret lands at the start of its first block, as when a file opens. An update that removes the block with the caret puts the caret at the start of the block now in that place. A merge can leave a document without blocks, for a while when an update comes before one it needs, or for good when two replicas each delete the blocks the other kept. The web view then shows one empty line, commands do nothing, and the first text typed or pasted writes a paragraph. Writing it any earlier would give every replica that saw no block a paragraph of its own. Two replicas that type into the empty line at once keep two paragraphs. The widget hands the updates to the host as actions and takes those of the other replicas in. The demo shows this with two processes and one socket.

Version one merges edits made on other devices. It has no cursors of other users.

## View and platform

The first adapter is a Masonry widget, on winit, Vello and Parley. AccessKit exposes blocks, text runs, the caret and the selection.

Layout is cached per block. Only blocks in the viewport get laid out and painted, and blocks outside it use estimated heights. The target is a 1 MB note, about 20,000 blocks, with a keystroke reaching the screen in under 8 ms.

The widget scrolls its own content, which is how it knows what is on the screen. A block keeps its layout until its shown text, styles or width change. A block that was on the screen once keeps its measured height, and the block at the top of the screen stays in place while guesses above it turn into measurements.

The document tells a view what changed since it last asked: the blocks whose text changed, and a counter for every other change. Only a new counter makes the view read the tree again.

Desktop IME composition and dead keys come first. A desktop input method hands over finished text, and the view shows what is still being composed next to the caret without putting it into the document.

Android works the other way round. Its keyboards talk to a Java view through an `InputConnection`: they read the text around the caret and change it, to compose a word, to correct the one before it or to take a suggestion. The editor shows such a keyboard the Markdown of the block under the caret and nothing more. What the keyboard makes of that text comes back whole, and the editor works out the one stretch that changed. A change at the caret counts as typing, so brackets pair, a list marker turns the block into a list item and a line break splits the block. Any other change, such as a correction of an earlier word, replaces the text it touched. The word being composed is ordinary text in the document, and the view underlines it.

The keyboard and the editor each hold a copy of that text, on two threads, and neither waits for the other. Whenever the editor ends up with another text than the keyboard holds, it sends the keyboard the new one: after Enter, after a command, when the caret goes to another block, when typing did more than put a letter in. Each text it sends has a number. What the keyboard did to an older text than the last one sent is dropped, because it no longer fits. That can lose a letter typed in the same instant as, say, an update from another replica to the same block. It cannot put text in the wrong place.

Backspace at the start of a block changes no text the keyboard can see, so it comes as a key. So do Enter, Tab and the arrows when a keyboard sends them as keys.

`folio-android` holds the Android side: a Java view of one pixel that owns the `InputConnection`, compiled to a dex file that is checked in and loaded from memory, so a host needs no Java build. It works with a plain `NativeActivity`.

A native activity draws on the whole window, under the bars of the system and under the keyboard. The Java view hears where they are and the view is told through `set_insets`. The text starts below the top bar, and the view counts only what is above the keyboard as its screen, so the caret stays in sight.

A finger is not a mouse. A drag scrolls, and the document glides on when the finger lets go. A tap is a click and brings the keyboard up. A tap on a link follows it, unless the caret is already in that block. A finger that rests selects the word under it and gives the selection a handle at each end. A drag on a handle moves that end. The handles go when a key is pressed or the keyboard changes the text.

Slash menu, selection toolbar, block handles, link popovers and the find bar are state machines in the core. Each exposes a trigger, a query, items and an anchor rectangle. The Masonry crate ships default widgets and a host can replace them.

The slash menu is a trigger of the completion menu, next to `[[` and `@`. It opens on a `/` that starts a block, followed by letters and digits. A slash anywhere else is a slash, so no sentence opens a menu by accident. An item of the slash menu either writes Markdown in the place of the trigger or runs a command on the block. The commands that come with Folio turn the block into text, a heading, a list item, a task or a code block, put it into a quote, or put a divider, a table or a Mermaid diagram in. An empty paragraph gives its place to the divider, table or diagram, and any other block is followed by it. Picking an item is one step for undo.

A block handle moves a block, with everything below it, into the gap in front of another block or behind it. The gap offers a place for each depth it touches, deepest first: into the list item above it, behind that item, behind each list item or quote that ends there, out to the depth of the block below. A list item above with children takes the block as its first child instead. A quote that starts below the gap also offers its start, and so does each quote that starts there inside it, except a callout, whose `[!type]` line stays first. A block goes into a callout below its first block. The view picks the place whose text would start nearest to the pointer and draws the drop line there, so a block goes into a list or a quote and out of one by where it is dropped. A block does not go into itself, and rows and cells stay in their table. Next to a cell means next to the table. The handle on the first line of a quote or a callout moves the whole quote, and next to that line means next to the quote, so a quote never loses its first block and is never left empty. A later block in a quote has a handle of its own and moves within the quote or out of it. Which block is under the pointer and where the drop line goes is for the view to say.

The selection toolbar has no state. `Editor::toolbar` gives its buttons whenever text that takes marks is selected, each with whether all of the selection has the mark. The link popover holds the address being typed. It opens on a selection or on the link around the caret, and an empty address removes the link. A link that is changed keeps its title.

A host's own toolbar, such as a bar above the note or above a phone's keyboard, is a list of `Tool`s. The editor says for each whether it applies at the caret and whether it is on: the mark at the caret or over the selection, the kind of the selected blocks, undo and redo. A button that turns blocks into another kind turns every selected paragraph, heading and list item, and when all of them have that kind already it turns them back into paragraphs. A list button that changes a list's kind changes all of that list, since Markdown has no list of mixed kinds; turning items back into paragraphs takes out only the selected ones. A code block, math block or diagram pressed over a selection of sibling paragraphs, headings or list items without children takes their text as Markdown, one line each, and takes their place. Otherwise it, like a table, takes the place of an empty paragraph or follows the block, so pressing one never loses text. Each press is one step for undo.

The controls of a table are a menu as well. The editor says which actions apply to the row and the column of the cell with the caret, such as insert, move, align and delete, and runs one. The first row is the head, so nothing goes above it and it neither moves nor goes on its own. `TableMenu` holds the open menu. The widget draws a handle at each row and column of the table with the caret or under the pointer. A click on a handle puts the caret into that row or column and opens the menu.

### The web view

The web view is the second adapter. It makes Folio the Markdown editor of mindstream-notes in its Tauri webviews on Windows, Linux, macOS and Android, and in its browser build. The Masonry widget stays the native adapter and may lag behind. The core decides every editing behaviour. No TypeScript edits the document.

The core is compiled to Wasm as `folio-web`. A TypeScript package next to it puts the whole note into one CodeMirror 6 editor. Its text is a projection the core produces: the Markdown of every block, with the buffer of the block under the caret. CodeMirror reports each change, the package hands it to the core as a buffer edit and applies what the core answers. For plain typing the answer equals the change. Keys with a meaning, such as Enter, Backspace at the start of a block, Tab, the mark shortcuts and undo, call core commands, and CodeMirror's own history is off. An update from another replica rewrites only the blocks it touched. After every step CodeMirror's text equals the projection, and tests and debug builds check that.

What a block shows comes from the core as a view model: which markers are hidden and which are revealed, the styles and the structure. The package turns it into CodeMirror decorations. Hidden markers are replaced by nothing. List bullets and task boxes are widgets the caret cannot enter. Each quote draws one bar, and each callout one box, over all of its lines in a layer under the text, so it runs on unbroken over wrapped lines, tables and formulas. The `>` of a quote at the caret stands in the same layer, in the quote's indentation between its bar and the next level, so the text does not move when the caret comes. The core says which quotes around a line are callouts, since a callout indents its text by its own amount and everything inside counts from there. Pictures and formulas in a line are widgets. A formula block and a Mermaid block away from the caret stand in for their source, and at the caret their picture shows under it. KaTeX draws formulas, as Milkdown's Crepe does in mindstream, and pele draws diagrams. Both are the defaults of host hooks and load with the first note that needs them. The Masonry widget reads the same view model once it is ported to it.

A table is one block widget over the lines of its cells. The cell with the caret gets a small CodeMirror editor of its own, the way Obsidian edits tables. It hands what the user does to the core with the cell's place in the main text, and the main editor applies the answer a microtask later, when the cell's editor is out of its update. The cell's editor then takes its text and selection from the main one. The other cells are drawn from the view model. One editor for the active cell keeps a large table cheap, and every cell edit still goes through the one projection.

CodeMirror moves the caret and the selection and tells the core, so word and line movement can differ a little from the Masonry widget. Edits cannot.

CodeMirror 6 is the base because it brings input methods, dead keys, Android keyboards, the native selection and context menu, screen reader support and viewport rendering. Obsidian's live preview runs on it in the same webviews. If the projection fails on a platform, the fallback is a hidden textarea that holds the buffer and takes input through the `InputState` path of Android, with the caret and the selection drawn by the view.

The core decides what menus and popovers offer: the trigger and its query, the built-in slash commands, the toolbar's buttons, the link at the caret, the matches of a search, the block a handle moves and the actions of a table row. It also runs what the user picks. Which item is highlighted and what is typed into the find bar live in the package, since they never touch the document. Each menu draws through a surface, an object with one `update(state, actions)` method. mindstream-notes hands in surfaces built from its own components, and the package has plain ones.

A collaborator's selection travels as Yrs sticky positions, encoded as bytes. They resolve on any replica that has the text they point at, and they follow edits made after they were sent. They go in a y-protocols awareness state, base64-encoded, or travel however the host carries them.

## Host traits

The editor asks the host for everything outside the document.

- Note lookup and user lookup for completion
- Asset resolution and storage for pasted files: `Assets::picture` gives the pixels for the `src` of an image and `Assets::store` keeps a file and says how a note refers to it. Folio reads no image formats and knows no folders. A picture stands in the text where its image is, at its own size but no wider than the text. An image the host has no picture for shows its alt text. While the caret is at an image its source shows next to the picture
- Diagnostics with ranges, severity and fixes
- Navigation when a link is activated
- Code highlighting: the host names the tokens of a code block. Folio ships no highlighter of its own for now
- Rendering for math and other source blocks

Wasm plugins are a host concern. A native mindstream client would connect its plugin runtime to these traits.

## Crates

| Crate | Contents |
| --- | --- |
| `folio-model` | Yrs document, schema, repair, inline content, positions |
| `folio-markdown` | Inline parser and serializer, block import and export |
| `folio-editor` | Editing session, block buffer, selection, commands, input rules, undo, menu state |
| `folio-view` | Layout, hit testing, painting, reveal decorations |
| `folio-masonry` | Masonry widget, input and IME, AccessKit tree, default popovers |
| `folio-android` | Bridge to Android's soft keyboard, and the Android demo |
| `folio-web` | Wasm bindings for the web view |
| `folio-extensions` | Wikilinks, mentions, diagnostics, find and replace, tasks, auto-pairing |

`folio-editor` was not in the first outline. Headless editing state needs a home that depends on both the model and the Markdown crate and on no layout code.

`folio-android` was not in the first outline either. Talking to Java takes unsafe code, which every other crate forbids, so it has a crate of its own.

The TypeScript package of the web view lives in `packages/folio-codemirror`, so its tests run against the same core as the Rust ones, built as Wasm. They don't run the Rust scenarios. A property test drives real CodeMirror views on two replicas with random steps and checks after each one that the view holds the core's text.

`folio-view` and `folio-extensions` are not crates so far. What the view needs sits in `folio-masonry`. Wikilinks and mentions are rules in `folio-markdown`, and find and replace, completion, diagnostics, tasks and auto-pairing are modules of `folio-editor`.

## Testing

- Scenario tests drive the headless editor with a document, a selection and key events. The mindstream-notes plugin tests get ported to this form.
- The CommonMark spec examples run through import, with the result rendered to HTML and compared. 604 of 652 agree. The rest differ on purpose and are listed in a file that the test holds the importer to in both directions.
- The examples of the GFM extensions run the same way. All 12 of the tables, task list items and strikethrough agree. Bare autolinks and the raw HTML filter are left out because Folio has neither.
- Property tests generate block trees with text that looks like block syntax and require `import(export(t)) == t`. A second property feeds arbitrary text to import and requires that a save changes nothing further.
- A property test generates Markdown that mixes block and inline syntax, nested, and renders it and the file Folio saves for it with pulldown-cmark. The two must give the same HTML once the deliberate differences are taken out, so import cannot drop or change content unnoticed. The losses that are known and not yet fixed are listed in the test, each with its smallest file. The editor tests use the same files: a caret that passes through every block, a letter typed and deleted in every block, a replica built from the encoded state and the web session's `markdown()` change nothing.
- A corpus test saves and reloads real files. It runs over this repository's documents in CI and over any folder named in `FOLIO_CORPUS`.
- Property tests generate arbitrary inline content, marks without syntax and crossing marks included, and require `parse(serialize(c)) == c`.
- Property tests let two replicas type, format and sync in random order. A sync hands each replica the updates the other kept, as a host does. They require that the replicas converge, that repair yields a valid tree and that each document equals `parse(buffer)` after every step.
- A property test lets two replicas press any keys, undo and redo included, select across blocks and sync in random order, with the same requirements and the rule that no key fails.

## Known limits

- Rebuilding the buffer normalizes the spelling of that block's syntax. This happens when a remote change, a command or an undo touches the block being edited.
- The serializer parses its output once per mark it moves to a tag, and a bounded number of times to find the escapes it can take back. A block of 4,000 characters that is all literal markers takes about 50 ms. Past the bound, escapes that are not needed stay in the text.
- A block that needs an escape is imported once per trial while it is written, with the same caps. Ordinary blocks need one import.
- Import follows CommonMark with a few deliberate differences, listed at the top of `crates/folio-markdown/tests/commonmark.rs`. The ones a user may notice: nested emphasis of the same kind is one emphasis, bullet lists with different markers merge, and unused link reference definitions are dropped.
- A lazy continuation line gets its full prefix on save. In a footnote in a nested quote that prefix can let the line start a block, so import indents such a line far enough that it stays text of its paragraph. Where an opaque block still reads differently, import takes it the way its source reads on its own.
- Names that stand for two characters, such as `&NotEqualTilde;`, are not read as character references.
- Every command walks the tree once to find its block, and a change to the structure makes the view read the tree again. In a note of 22,000 blocks that is about 5 ms and 10 ms.
- The accessibility tree holds the blocks on the screen, not the whole document.
- The block moves act on the block with the caret, not on every block of a selection.
- In right-to-left text the arrow keys follow the order of the text, not of the screen.
- Undo restores the selection as plain positions. After a merge changed the same blocks it can be off by what the merge added.
