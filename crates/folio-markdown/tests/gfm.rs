//! The examples of the GitHub Flavored Markdown extensions, run through
//! import the way `commonmark.rs` runs the CommonMark ones. The examples
//! that differ are listed in `data/gfm-known-failures.txt`.
//!
//! Two extensions are left out because Folio does not have them:
//!
//! - Autolinks: a bare URL or email address stays text. Only `<...>` makes
//!   a link.
//! - Disallowed raw HTML: Folio keeps HTML as written and does not filter
//!   tags.
//!
//! The task list examples are marked disabled in the spec, which keeps
//! cmark-gfm's own runner from checking them. They run here.
//!
//! The examples are the extension sections of the GitHub Flavored Markdown
//! spec 0.29 at cmark-gfm 0.29.0.gfm.14, licensed CC BY-SA 4.0,
//! https://github.com/github/cmark-gfm/blob/0.29.0.gfm.14/test/spec.txt.

mod html;

#[test]
fn gfm_extension_examples_import_as_the_spec_says() {
    html::check("gfm-0.29.0.gfm.14.json", "gfm-known-failures.txt", &["Autolinks", "Disallowed Raw HTML"]);
}
