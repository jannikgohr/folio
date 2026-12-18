# Folio in CodeMirror

Type here. **Bold**, *emphasis*, ~~strike~~, `code` and [a link](https://example.com) show their markers only at the caret. A formula sits in a line: $e^{i\pi} + 1 = 0$.

- A list item
  - A nested one
- [ ] A task
- [x] A done task

1. First
2. Second

| Feature | Where | Done |
| :-- | :-- | --: |
| Tables | **core** and view | yes |
| Math | KaTeX, $x^2$ | yes |

> [!tip] A callout
>
> A quote whose first line starts with `[!type]`. The icon stands in for the marker until the caret reaches it.

> [!warning]
>
> Without a title the type names it.

---

```rust
fn main() {
    let answer = 42; // a comment
    println!("{answer}");
}
```

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

```mermaid
flowchart LR
  Core[Folio core] -->|projection| View[CodeMirror]
  View -->|input| Core
```

![A picture](https://picsum.photos/seed/folio/240/120)
