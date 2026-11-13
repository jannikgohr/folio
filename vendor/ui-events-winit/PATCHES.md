# Changes to ui-events-winit 0.2.0

This is a copy of `ui-events-winit` 0.2.0 from crates.io with one change, used through `[patch.crates-io]` in the workspace manifest.

- `src/keyboard.rs`, `from_winit_keyboard_event`: a key press that produced text reports that text as its key. Upstream reports only winit's logical key, which is Space for a dead key followed by Space. On a German keyboard that made `` ` ``, `´` and `^` impossible to type.

Remove this copy once upstream carries the text of a key press.
