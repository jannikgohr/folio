# Folio

A rich text editor for the web. It edits like Obsidian's live preview, stores a block tree in Yrs and reads and writes Markdown. `folio` is a working name.

The core is Rust and runs headless: the document model, Markdown import and export, and the editing session with its block buffer, commands and undo. The web editor runs that core as Wasm under CodeMirror 6. The core decides every edit, and CodeMirror shows its text, takes input and applies the core's answers. It is what mindstream-notes is meant to use.

- [Design](docs/design.md)
- [Implementation plan](docs/implementation-plan.md)
- [LanguageTool in the web view](docs/languagetool.md)

## Web demo

The web demo needs the Rust target `wasm32-unknown-unknown`, `wasm-bindgen-cli` 0.2.126 and pnpm.

```sh
cd packages/folio-codemirror
pnpm install
pnpm build:wasm
pnpm demo
```

It shows the sample note twice. Both copies are replicas of one document, so a change in one shows in the other, with the other's caret and selection. `?single` shows one copy, and `?large&single` opens a note of one megabyte. `pnpm build:demo` writes a static build with relative paths to `packages/folio-codemirror/dist`. Each push to `main` publishes that build to GitHub Pages.

The package's [README](packages/folio-codemirror/README.md) says how a host uses the editor.

## Editing

The core owns these keys, so the web editor and the native one share them. Ctrl means Cmd on a Mac.

- Ctrl+Z and Ctrl+Y undo and redo. Ctrl+B, Ctrl+I and Ctrl+E toggle bold, italic and code. In the web editor Ctrl+Shift+X toggles strike.
- Enter splits the block, and Shift+Enter breaks the line inside it.
- Copy, cut and paste carry Markdown.
- Selected text shows a toolbar for bold, italic, strike, code and link. Ctrl+K opens the link popover for the selection or for the link at the caret: Enter applies the address, Delete removes the link, Escape cancels. Ctrl and a click opens a link.
- Ctrl+F opens the find bar. Enter and Shift+Enter walk the matches, Tab goes to the replacement, Enter there replaces, Ctrl+Enter replaces all, Escape closes.
- `[[` and `@` offer the links and mentions the host gives. `/` at the start of a block offers what the block can become: a heading, a list, a quote, a code block, a divider or a table.
- `$x^2$` is a formula in a line, and `$$` and Enter start a math block, both written in LaTeX.
- Tab and Shift+Tab move a list item in and out, Ctrl+Up and Ctrl+Down move a block. The block under the pointer shows a handle on its left: `+` puts a paragraph below it and opens the `/` menu, and the grip moves it. Drag the grip to move the block, with what is below it, to another place. How far right it is dropped says how deep it goes: into the list item or quote above, to the start of the quote below, or out of them. The handle on a quote's or callout's first line moves the whole quote.
- Three backticks and Enter start a code block. Ctrl+Enter, a third Enter at its end, or Down on its last line leave it. Ctrl+Shift+Enter, or Up on the first line of a code block that opens the document, starts a paragraph above. A table is left the same way: Ctrl+Enter or Down in its last row at the end of the document, Ctrl+Shift+Enter or Up in its first row at the start. Ctrl+Enter at the end of a quote leaves it.
- A table shows handles at its rows and columns, and a click on one opens a menu to insert, move, align and delete. Delete or Backspace in an empty line in front of a table or a code block takes the line away. Backspace or Delete in a table without text removes the table.

The web editor also draws callouts, Mermaid diagrams and the cursors of other people, takes pasted and dropped pictures through the host, and edits a table as a grid with an editor in the cell that has the caret.

## Development

Rust:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --check
```

The property tests run 256 to 2,000 cases by default. Set `PROPTEST_CASES=40000` and add `--release` for a deeper run.

The corpus test saves and reloads every Markdown file it is given and checks that the saved file renders to the same HTML. It always covers the documents in this repository and the sample notes in `crates/folio-markdown/tests/corpus`, which the web tests also open in the editor. Point `FOLIO_CORPUS` at more files or folders, separated by `:`, to run it over your own notes.

```sh
FOLIO_CORPUS=~/notes cargo test --release -p folio-markdown --test corpus
cargo run -p folio-markdown --example normalize -- note.md
```

The second command prints a file the way Folio would save it.

The fuzz targets in `fuzz/` feed random bytes to import and export, the inline codec, the editor driven through its UTF-16 projection, and two replicas syncing. They need nightly and `cargo install cargo-fuzz`. Run one from `fuzz/` with `cargo +nightly fuzz run -s none editor -- -max_total_time=300`; the targets are `markdown`, `inline`, `editor` and `sync`. A scheduled job fuzzes main once a day when it has new commits, and runs the property tests with more cases than CI does.

TypeScript, in `packages/folio-codemirror`, after `pnpm build:wasm`:

```sh
pnpm check
pnpm test
```

The tests run in happy-dom against the core built as Wasm. A property test drives two CodeMirror views on two replicas with random keys, edits, pastes, block moves, table cell edits and updates that arrive in any order, and requires after every step that the view holds the core's text. A model-based test types, deletes, splits, indents, moves the caret, selects and undoes in paragraphs, headings and bullets, and after every command compares the blocks, the text and the selection with a reference model of the core's rules, undo groups included. Each test runs 10 cases by default. Set `FC_NUM_RUNS=2000` for a deeper run, and `FC_SEED` and `FC_PATH` to replay the seed and path a failure prints (`FC_SEED` alone for the model-based test). The corpus test puts the caret into about a hundred blocks of each sample note; `FOLIO_CORPUS_ALL_BLOCKS=1` makes it visit every block.

## Crates

| Crate | Contents |
| --- | --- |
| `folio-model` | Yrs document, schema, repair, inline content, positions |
| `folio-markdown` | Inline parser and serializer, import and export of files, checked save |
| `folio-editor` | Editing session, block buffer, selection, commands, input rules, undo, scenario tests |
| `folio-web` | The core as Wasm, for the web editor |
| `folio-masonry` | The native editor as a Masonry widget, and its demo |
| `folio-android` | The bridge to Android's soft keyboard, and the Android demo |

## Native editor and Android demo

The native editor and the Android demo lag behind the web editor on purpose. They stopped getting features in November 2026 and only get the fixes they need when the core changes. They lack the drawn callouts, Mermaid diagrams, other people's cursors, pasting and dropping pictures, and editing tables as a grid. CI still builds and lints them, but it no longer runs the native editor's tests, which crash at random under the software Vulkan driver of CI. They get no new tests.

```sh
cargo run --release -p folio-masonry -- note.md
```

Without a file name the demo opens a sample document. Two demos can edit one document: start one with `--listen 127.0.0.1:7878` behind the file name and another with `--connect 127.0.0.1:7878`. The one that connects takes the document of the other. A file name it is given only says where it saves. Ctrl+S saves. A file that another program changed is taken in at the next key or click, as long as nothing is unsaved. An image shows its picture when the file lies next to the note, and `[[` offers the other notes in the folder of the open one. Ctrl with Left, Right, Backspace or Delete works on words.

The Android demo is the `folio-android` crate. It needs the Android SDK with platform 34, the build tools and an NDK, the Rust target of the device, and [`cargo-apk`](https://crates.io/crates/cargo-apk).

```sh
rustup target add aarch64-linux-android
cargo install cargo-apk
cd crates/folio-android
ANDROID_HOME=~/Android/Sdk ANDROID_NDK_ROOT=~/Android/Sdk/ndk/<version> cargo apk run --lib
```

That builds a debug APK, installs it on the phone that `adb` sees and starts it. For an emulator add `--target x86_64-linux-android`. A tap in the text brings up the keyboard, a drag scrolls, and a finger that rests on a word selects it and shows handles to drag. The demo opens the sample document. Ctrl+S on a keyboard that is plugged in saves it to the folder of the app, and the next start opens it from there.

The Java side of the keyboard bridge is checked in as `crates/folio-android/src/classes.dex`. After a change to the Java source, `crates/folio-android/java/build.sh` builds it again. That takes a JDK.

## License

Folio is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. The copy of `ui-events-winit` in `vendor/` keeps its own license files.
