# Folio design

Folio is a rich text editor library written in Rust. It edits like Obsidian's live preview and stores a structured document like Milkdown. There is no source mode. Markdown is the file format and the editing language, and a block tree in Yrs is the document.

`folio` is a working name.

## Goals

- One editing mode that is good enough to make a source view unnecessary.
- A document model that merges edits from several devices without a server deciding the outcome.
- Markdown files on disk that other tools can read.
- Windows, Linux, macOS and Android from one code base.
- The editor features of mindstream-notes, ported as extensions.

Live presence, a web build and a general plugin ABI are out of scope for version one.

## Editing model

The document is a tree of blocks. Syntax markers such as `**` or `#` are not stored. The view draws them around the cursor for inline marks, links, atoms and heading prefixes. List bullets, quote bars, tables and code fences stay structural. The user changes them with keys, input rules and menus.

### The block buffer

While the cursor is inside a block, the editor keeps that block's inline content as a local Markdown string, the buffer. A keystroke edits the buffer. The inline parser runs over the whole buffer and the result is diffed into the block's Yrs text.

Two rules follow from this.

After every local edit, the Yrs text equals `parse(buffer)`. Half-typed syntax such as an unclosed `**` is literal text in Yrs until it parses as a mark. Peers see literal characters, never half-open marks.

When a remote change touches the block being edited, the editor rebuilds the buffer from Yrs and maps the selection through Yrs sticky indexes. The remote text wins. The user's unparsed markers survive because they are literal text in Yrs. The one visible cost is spelling. If the user wrote `__bold__`, the rebuilt buffer says `**bold**`. A block no remote change touched keeps its buffer.

The serializer and the parser must agree, or opening a block would change it. These properties hold and are tested.

1. `parse` and `serialize` are total.
2. `parse(serialize(c))` has the same characters and atoms as `c`. Marks that Markdown cannot express, such as bold that ends between a closing parenthesis and a letter, are dropped. Marker characters never leak into the text.
3. Serializing settles after one pass. What a block shows when opened is what it shows every time after.
4. Ordinary Markdown survives the round trip exactly, so opening a block does not change it.

Rule 4 has exceptions. The parser accepts a few marks whose flanking depends on a neighboring marker that the serializer merges away, for example `_*a*~~*b~~*_`. Rule 2 still covers them: the mark drops and no character changes.

The serializer enforces rule 2 by parsing its own output. A run the parser did not recognize first lets go of the whitespace at its edges and is dropped if that does not help.

### Positions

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

Blocks live in one flat map and parents hold arrays of child ids. A move rewrites two id arrays and leaves the block untouched, so text typed on another device during the move survives. Every block has `text` and `children`, even when its kind uses neither. Changing a paragraph into a list item is then one write to `kind`.

Marks are Yrs format attributes. `strong`, `em`, `strike` and `code` hold `true`. `link` holds a map with `href` and `title`.

Wikilinks, mentions, images and inline math are embeds in the Y text. An atom is one unit and cannot be half-selected. Two people who change the same atom at once get last writer wins. Links with free text labels are a mark over real text.

List items are blocks with children. There is no list container. Adjacent items of the same kind form a list when rendered and exported. Indent and outdent are moves.

### Schema

Node kinds register in a `Schema` at startup. A node spec says whether the block has rich text, plain text or none, and which kinds it accepts as children. Built-in kinds use the same registration as extensions. Wasm plugins cannot add node kinds.

### Repair

Concurrent edits can produce a tree the schema forbids. Every reader sees the tree through one pure repair function, so all peers agree on the result without writing anything. A write only happens when the user next edits the affected block.

- An id listed twice, or inside its own subtree, counts once. The first occurrence in document order wins.
- An id with no block entry is skipped. A concurrent delete beats a concurrent move.
- A block whose parent does not accept it moves up to the nearest ancestor that does, placed right after the subtree it came from.
- A block of unknown kind keeps its kind and renders as an opaque source block.
- A block entry that no parent lists is ignored.
- A container with a missing required child, such as a table without rows, gets an empty child with an id derived from the parent's. This rule arrives with tables.

Repair lives in `folio-model`, so no view code can see an invalid tree.

### Undo

The Yrs `UndoManager` tracks transactions with the local origin. Typing bursts and commands form groups. Each stack item stores the selection before and after. Remote edits never enter the stack.

## Markdown

`pulldown-cmark` finds block structure on import. Inline content goes through Folio's own inline parser, the same one the block buffer uses, so import and live editing cannot disagree. Folio has its own serializer.

Saving normalizes to one output style. A file may change once when first saved.

- Empty paragraphs are real blocks. Export writes a line that holds `<br>` and import reads it back as an empty block. This needs a check against Obsidian and GitHub.
- Raw HTML and syntax Folio does not model become opaque blocks or inline atoms that keep their source.
- Frontmatter is its own node kind.
- Tables are GFM tables with inline content in cells.
- Math is stored as LaTeX. `mitex` converts it to Typst for rendering. A formula that fails to convert shows its source and an error.
- Mermaid blocks are plain code blocks for now.

## Storage and sync

The core stores nothing. The host loads and saves Yrs updates and Markdown files through a trait. The library ships an in-memory and a plain file implementation for tests and the demo.

When another program changes a `.md` file, Folio parses it, matches blocks against the current tree by content and applies the difference as a local transaction.

Version one merges edits made on other devices. It has no cursors of other users.

## View and platform

The first adapter is a Masonry widget, on winit, Vello and Parley. AccessKit exposes blocks, text runs, the caret and the selection.

Layout is cached per block. Only blocks in the viewport get laid out and painted, and blocks outside it use estimated heights. The target is a 1 MB note, about 20,000 blocks, with a keystroke reaching the screen in under 8 ms.

Desktop IME composition and dead keys come first. Android needs a bridge to `InputConnection` over JNI, plus touch selection handles, and gets its own milestone.

Slash menu, selection toolbar, block handles, link popovers and the find bar are state machines in the core. Each exposes a trigger, a query, items and an anchor rectangle. The Masonry crate ships default widgets and a host can replace them.

## Host traits

The editor asks the host for everything outside the document.

- Note lookup and user lookup for completion
- Asset resolution and storage for pasted files
- Diagnostics with ranges, severity and fixes
- Navigation when a link is activated
- Code highlighting, with a default behind a feature flag
- Rendering for math and other source blocks

Wasm plugins are a host concern. A native mindstream client would connect its plugin runtime to these traits.

## Crates

| Crate | Contents |
| --- | --- |
| `folio-model` | Yrs document, schema, repair, inline content, positions |
| `folio-markdown` | Inline parser and serializer, block import and export |
| `folio-editor` | Block buffer, selection, commands, input rules, undo, menu state |
| `folio-view` | Layout, hit testing, painting, reveal decorations |
| `folio-masonry` | Masonry widget, input and IME, AccessKit tree, default popovers |
| `folio-extensions` | Wikilinks, mentions, diagnostics, find and replace, tasks, auto-pairing |

`folio-editor` was not in the first outline. Headless editing state needs a home that depends on both the model and the Markdown crate and on no layout code.

## Testing

- Scenario tests drive the headless editor with a document, a selection and key events. The mindstream-notes plugin tests get ported to this form.
- The CommonMark and GFM spec examples run through import. Export followed by import must give the same tree, checked over a corpus of real notes.
- Property tests apply random edits on several replicas and require that they converge, that repair yields a valid tree and that the buffer rules hold.

## Known limits

- Marks that cross in ways Markdown cannot nest lose one side when the block is next edited or exported. A merge can create such marks. Until someone edits the block they show in the rendered text but not in the buffer.
- Rebuilding the buffer after a remote change normalizes the spelling of that block's syntax.
- Marks and atoms without inline syntax do not survive the buffer. The syntax registry in slice 7 lets extensions add theirs.
- `Doc::tree` and block moves read the whole document. Slice 6 adds an index.
- The inline parser does not yet use the CommonMark `openers_bottom` bound, so a paragraph made of thousands of unmatched delimiters parses in quadratic time.
