# Callout examples

Notes on how I use callouts in the wiki. Every type, with the things people put in them.

> [!note]
> Plain note with no title.

> [!info] With a title
> And a body with **bold**, `code` and a [link](https://example.com).

> [!tip] Lists inside
> - first point
> - second point
>   - nested point
> 1. and numbered
> 2. like this

> [!warning] Code inside
> ```python
> def risky():
>     return 1 / 0
> ```
> Don't call `risky()` in production.

> [!danger] Nested quote
> Someone wrote:
>
> > This will never break.
> >
> > > Famous last words.
>
> It broke.

> [!question]- Collapsed by default
> Folio does not fold, but the minus stays in the file.

> [!example]+ Open by default
> A table in a callout:
>
> | a | b |
> |---|---|
> | 1 | 2 |

> [!quote] Le Guin
> The only thing that makes life possible is permanent, intolerable uncertainty.

> [!abstract] *Formatted* title with `code`
> - [ ] a task in a callout
> - [x] a done task

> [!bug] Callout followed by text
> body
plain lazy continuation line

> [!todo]
> $$
> e^{i\pi} + 1 = 0
> $$

Not a callout: > [!note] in the middle of a line, or \[!note] escaped.

> [!NOTE] Upper case
> GitHub writes them like this.
