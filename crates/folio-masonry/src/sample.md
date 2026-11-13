# Folio

This is a **first** demo. The block with the caret shows its *Markdown*, the others show the result.

## What works

- Typing, with `# `, `- `, `1. ` and `> ` at the start of a block
- Enter, Backspace and Delete across blocks
  - Tab and Shift+Tab move an item in and out
  - Ctrl+Up and Ctrl+Down move a block
- Three backticks and Enter start a code block, Ctrl+Enter leaves it
- [x] Tasks that are done
- [ ] Tasks that are open

1. Ctrl+B, Ctrl+I and Ctrl+E over a selection
2. Ctrl+Z and Ctrl+Y
3. Ctrl+S, when a file was given

| Key | What it does in a table |
| --- | --- |
| Tab | Goes to the next cell, and adds a row behind the last |
| Enter | Goes to the cell below |
| Ctrl+Enter | Leaves the table |

> A quote with a [link](https://example.com) and a [[Wikilink]].

```rust
fn main() {
    println!("code keeps its text");
}
```

---

Start the demo with a file name to edit that file.

## Math

A formula in a line is written between dollar signs: $e^{i\pi} + 1 = 0$. Two of them on a line of their own start a block:

$$
\int_0^\infty e^{-x^2} \, dx = \frac{\sqrt{\pi}}{2}
$$
