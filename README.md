# Folio

A rich text editor library in Rust. It edits like Obsidian's live preview, stores a block tree in Yrs and reads and writes Markdown. `folio` is a working name.

The core runs headless: the document model, Markdown import and export, and the editing session with its block buffer, commands and undo. Two views sit on it. A Masonry widget edits a file on the desktop and on Android. A CodeMirror 6 package runs the core as Wasm in a browser, and is what mindstream-notes is meant to use.

- [Design](docs/design.md)
- [Implementation plan](docs/implementation-plan.md)
- [LanguageTool in the web view](docs/languagetool.md)

## Crates

| Crate | Contents |
| --- | --- |
| `folio-model` | Yrs document, schema, repair, inline content, positions |
| `folio-markdown` | Inline parser and serializer, import and export of files, checked save |
| `folio-editor` | Editing session, block buffer, selection, commands, input rules, undo, scenario tests |
| `folio-masonry` | The editor as a Masonry widget, and the demo |
| `folio-android` | The bridge to Android's soft keyboard, and the Android demo |
| `folio-web` | The core as Wasm, for the web view |

The web view is the TypeScript package `packages/folio-codemirror`. Its README says how a host uses it.

## Demo

```sh
cargo run --release -p folio-masonry -- note.md
```

Without a file name the demo opens a sample document. Two demos can edit one document: start one with `--listen 127.0.0.1:7878` behind the file name and another with `--connect 127.0.0.1:7878`. The one that connects takes the document of the other. A file name it is given only says where it saves. Ctrl+S saves. A file that another program changed is taken in at the next key or click, as long as nothing is unsaved. Ctrl+Z and Ctrl+Y undo and redo, Ctrl+B, Ctrl+I and Ctrl+E toggle bold, italic and code. Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste Markdown. Ctrl with Left, Right, Backspace or Delete works on words. Ctrl and a click opens a link. Ctrl+F opens the find bar: Enter and Shift+Enter walk the matches, Tab goes to the replacement, Enter there replaces, Ctrl+Enter replaces all, Escape closes. `[[` offers the other notes in the folder of the open one. An image shows its picture when the file lies next to the note. `$x^2$` is a formula in a line, and `$$` and Enter start a math block, both written in LaTeX. The block under the pointer shows a handle on its left. Drag it to move the block, with what is below it, to another place. Selected text shows a toolbar for bold, italic, strike, code and link. Ctrl+K opens the link popover for the selection or for the link at the caret: Enter applies the address, Delete removes the link, Escape cancels. A table shows handles at its rows and columns, and a click on one opens a menu to insert, move, align and delete. `/` at the start of a block offers what the block can become: a heading, a list, a quote, a code block, a divider or a table. Tab and Shift+Tab move a list item in and out, Ctrl+Up and Ctrl+Down move a block. Three backticks and Enter start a code block. Ctrl+Enter, a third Enter at its end, or Down on its last line leave it. Ctrl+Shift+Enter, or Up on the first line of a code block that opens the document, starts a paragraph above. A table is left the same way: Ctrl+Enter or Down in its last row at the end of the document, Ctrl+Shift+Enter or Up in its first row at the start. Ctrl+Enter at the end of a quote leaves it. Delete or Backspace in an empty line in front of a table or a code block takes the line away. Backspace or Delete in a table without text removes the table.

## Web demo

The web demo needs the Rust target `wasm32-unknown-unknown`, `wasm-bindgen-cli` 0.2.126 and pnpm.

```sh
cd packages/folio-codemirror
pnpm install
pnpm build:wasm
pnpm demo
```

It shows the sample note twice. Both copies are replicas of one document, so a change in one shows in the other, with the other's caret and selection. `?single` shows one copy, and `?large&single` opens a note of one megabyte. `pnpm build:demo` writes a static build with relative paths to `packages/folio-codemirror/dist`.

## Android demo

The demo for Android is the `folio-android` crate. It needs the Android SDK with platform 34, the build tools and an NDK, the Rust target of the device, and [`cargo-apk`](https://crates.io/crates/cargo-apk).

```sh
rustup target add aarch64-linux-android
cargo install cargo-apk
cd crates/folio-android
ANDROID_HOME=~/Android/Sdk ANDROID_NDK_ROOT=~/Android/Sdk/ndk/<version> cargo apk run --lib
```

That builds a debug APK, installs it on the phone that `adb` sees and starts it. For an emulator add `--target x86_64-linux-android`. A tap in the text brings up the keyboard, a drag scrolls, and a finger that rests on a word selects it and shows handles to drag. The demo opens the sample document. Ctrl+S on a keyboard that is plugged in saves it to the folder of the app, and the next start opens it from there.

The Java side of the keyboard bridge is checked in as `crates/folio-android/src/classes.dex`. After a change to the Java source, `crates/folio-android/java/build.sh` builds it again. That takes a JDK.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --check
```

The property tests run 256 to 2,000 cases by default. Set `PROPTEST_CASES=40000` and add `--release` for a deeper run.

The corpus test saves and reloads every Markdown file it is given. It always covers the documents in this repository. Point `FOLIO_CORPUS` at more files or folders, separated by `:`, to run it over your own notes.

```sh
FOLIO_CORPUS=~/notes cargo test --release -p folio-markdown --test corpus
cargo run -p folio-markdown --example normalize -- note.md
```

The second command prints a file the way Folio would save it.
