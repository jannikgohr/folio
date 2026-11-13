//! Math for the demo: LaTeX to Typst with MiTeX, Typst to pixels.
//!
//! This is what a host does behind [`MathRenderer`]. It lives in the demo
//! and not in the widget because Typst is a lot of code.

use std::sync::{Arc, Mutex};

use folio_editor::{Formula, MathRenderer, Picture};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::layout::{Abs, Frame, FrameItem};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;

/// The Typst files MiTeX's output relies on, see `mitex/README.md`.
const FILES: [(&str, &str); 3] = [
    ("/mitex/specs/mod.typ", include_str!("mitex/specs/mod.typ")),
    ("/mitex/specs/prelude.typ", include_str!("mitex/specs/prelude.typ")),
    ("/mitex/specs/latex/standard.typ", include_str!("mitex/specs/latex/standard.typ")),
];

fn file_id(path: &str) -> FileId {
    let path = VirtualPath::new(path).expect("the path is written out here");
    RootedPath::new(VirtualRoot::Project, path).intern()
}

/// A Typst project of one page: the formula.
struct Page {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    files: Vec<(FileId, Source)>,
    main: Mutex<Source>,
}

impl World for Page {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.main.lock().expect("no panic while the lock is held").id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        let main = self.main.lock().expect("no panic while the lock is held");
        if main.id() == id {
            return Ok(main.clone());
        }
        let found = self.files.iter().find(|(other, _)| *other == id).map(|(_, source)| source.clone());
        found.ok_or(FileError::AccessDenied)
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.source(id).map(|source| Bytes::from_string(source.text().to_owned()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// How far down in a frame the first line of text has its baseline.
fn baseline(frame: &Frame, top: Abs) -> Option<Abs> {
    if frame.has_baseline() {
        return Some(top + frame.baseline());
    }
    frame.items().find_map(|(at, item)| match item {
        FrameItem::Group(group) => baseline(&group.frame, top + at.y),
        _ => None,
    })
}

/// Draws formulas with MiTeX and Typst.
pub struct Typst {
    page: Page,
}

impl Typst {
    pub fn new() -> Self {
        let fonts: Vec<Font> = typst_assets::fonts().flat_map(|data| Font::iter(Bytes::new(data))).collect();
        let files =
            FILES.iter().map(|(path, text)| (file_id(path), Source::new(file_id(path), (*text).to_owned())));
        Typst {
            page: Page {
                library: LazyHash::new(Library::default()),
                book: LazyHash::new(FontBook::from_fonts(&fonts)),
                fonts,
                files: files.collect(),
                main: Mutex::new(Source::new(file_id("/main.typ"), String::new())),
            },
        }
    }
}

impl MathRenderer for Typst {
    fn render(&self, latex: &str, display: bool, size: f32, scale: f32) -> Result<Formula, String> {
        // As fine as the screen, within reason.
        let scale = scale.clamp(1.0, 4.0);
        // The letters of a math font are small next to those of the text
        // around them. KaTeX makes up for it with about this much.
        let size = size * 1.2;
        let math = mitex::convert_math(latex, None)?;
        // The Typst math goes in as a string, so that an error in it is an
        // error of the formula and not of this file.
        let quoted = math.replace('\\', "\\\\").replace('"', "\\\"");
        let main = format!(
            "#import \"/mitex/specs/mod.typ\": mitex-scope\n\
             #set page(width: auto, height: auto, margin: 1pt, fill: none)\n\
             #set text(size: {size}pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n\
             #math.equation(block: {display}, eval(\"$\" + \"{quoted}\" + \"$\", scope: mitex-scope))\n"
        );
        self.page.main.lock().expect("no panic while the lock is held").replace(&main);
        let compiled = typst::compile::<PagedDocument>(&self.page).output;
        let document = compiled.map_err(|errors| {
            errors
                .first()
                .map_or_else(|| "the formula cannot be drawn".to_owned(), |error| error.message.to_string())
        })?;
        let page = document.pages().first().ok_or("the formula is empty")?;
        let options =
            typst_render::RenderOptions { pixel_per_pt: Scalar::new(f64::from(scale)), render_bleed: false };
        let pixmap = typst_render::render(page, &options);
        // The renderer multiplies alpha into the colors. A picture has
        // them apart.
        let mut rgba = pixmap.data().to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for channel in &mut pixel[..3] {
                    *channel = (u32::from(*channel) * 255 / alpha).min(255) as u8;
                }
            }
        }
        let picture = Picture { width: pixmap.width(), height: pixmap.height(), rgba: Arc::new(rgba) };
        // What is below the line the formula is written on.
        let below = baseline(&page.frame, Abs::zero()).map_or(Abs::zero(), |line| page.frame.height() - line);
        let descent = if display { 0.0 } else { (below.to_pt() as f32 * scale).max(0.0) };
        Ok(Formula { picture, scale, descent })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_become_pictures() {
        let typst = Typst::new();
        let formulas = [
            r"x^2",
            r"\frac{a}{b} + \sqrt{c}",
            r"\sum_{i=1}^n i = \frac{n(n+1)}{2}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\alpha \xrightarrow{f} \beta",
            r"\int_0^\infty e^{-x^2} \, dx",
            r"\text{if } x \ge 0",
        ];
        for latex in formulas {
            let inline =
                typst.render(latex, false, 16.0, 2.0).unwrap_or_else(|error| panic!("{latex}: {error}"));
            let picture = &inline.picture;
            assert_eq!(picture.rgba.len(), (picture.width * picture.height * 4) as usize);
            assert!(
                picture.width > 10 && picture.height > 10,
                "{latex}: {}x{}",
                picture.width,
                picture.height
            );
            // Something is drawn, on a clear ground.
            assert!(picture.rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 200), "{latex}");
            assert!(picture.rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] == 0), "{latex}");
            let block = typst.render(latex, true, 16.0, 2.0).unwrap();
            assert!(block.picture.height >= picture.height, "{latex}");
        }
        // What hangs below the line is part of the picture: with limits
        // the sum is taller than without.
        let plain = typst.render(r"\sum i", false, 16.0, 2.0).unwrap().picture.height;
        let limits = typst.render(r"\sum_{i=1}^n i", false, 16.0, 2.0).unwrap().picture.height;
        assert!(limits > plain + 4, "{limits} and {plain}");
        // And it says how much of it that is, so that a line of text can
        // take the formula on its own line.
        let low = typst.render(r"\sum_{i=1}^n i", false, 16.0, 2.0).unwrap();
        let flat = typst.render("x", false, 16.0, 2.0).unwrap();
        assert!(low.descent > flat.descent + 4.0, "{} and {}", low.descent, flat.descent);
        assert!(flat.descent < 6.0 && low.descent < low.picture.height as f32 / 2.0);
        // One of them as a file, for a person to look at.
        let shown = typst.render(formulas[2], true, 16.0, 2.0).unwrap().picture;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-formula.png");
        image::save_buffer(out, &shown.rgba, shown.width, shown.height, image::ColorType::Rgba8).unwrap();
        // A bigger text makes a bigger picture.
        let small = typst.render("x^2", false, 16.0, 2.0).unwrap().picture.width;
        assert!(typst.render("x^2", false, 32.0, 2.0).unwrap().picture.width > small);
    }

    #[test]
    fn a_formula_that_fails_says_why() {
        let typst = Typst::new();
        for latex in [r"\notacommand{x}", r"\frac{a}"] {
            let error =
                typst.render(latex, false, 16.0, 2.0).err().unwrap_or_else(|| panic!("{latex} is drawn"));
            assert!(!error.is_empty(), "{latex}");
        }
        // And the next one is drawn all the same.
        assert!(typst.render("x", false, 16.0, 2.0).is_ok());
    }
}
