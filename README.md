# Folio

A rich text editor library in Rust. It edits like Obsidian's live preview, stores a block tree in Yrs and reads and writes Markdown. `folio` is a working name.

The project is at the start. The document model, the inline Markdown parser and serializer, and the editing session with its block buffer exist and run headless. There is no window yet.

- [Design](docs/design.md)
- [Implementation plan](docs/implementation-plan.md)

## Crates

| Crate | Contents |
| --- | --- |
| `folio-model` | Yrs document, schema, repair, inline content, positions |
| `folio-markdown` | Inline parser and serializer |
| `folio-editor` | Editing session and block buffer |

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --check
```

The property tests run 256 to 2,000 cases by default. Set `PROPTEST_CASES=40000` and add `--release` for a deeper run.
