//! A demo of the Folio editor: `folio-demo note.md` opens a Markdown file,
//! Ctrl+S saves it.

use folio_editor::{
    Assets, Checker, CompletionItem, CompletionSource, Finding, Picture, Segment, Severity, TriggerKind,
};
use folio_masonry::{FolioAction, FolioView, open, open_replica};
use masonry::core::{ErasedAction, NewWidget, WidgetId};
use masonry::theme::default_property_set;
use masonry_winit::app::{AppDriver, DriverCtx, MasonryState, NewWindow, WindowId};
use masonry_winit::winit::window::Window;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

mod math;
mod share;

const SAMPLE: &str = include_str!("sample.md");

struct Driver {
    editor: WidgetId,
    /// Where updates for the other demo go, when there is one.
    share: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    /// The window title without the marks for unsaved changes.
    title: String,
}

impl AppDriver for Driver {
    fn on_action(
        &mut self,
        window: WindowId,
        ctx: &mut DriverCtx<'_, '_>,
        _: WidgetId,
        action: ErasedAction,
    ) {
        let action = match action.downcast::<share::Net>() {
            // From the other demo: its updates go into the document, and
            // when it has just arrived it gets the whole of this one.
            Ok(net) => {
                let whole = ctx.render_root(window).edit_widget(self.editor, |mut widget| {
                    let mut view = widget.downcast::<FolioView>();
                    match *net {
                        share::Net::Update(update) => {
                            FolioView::apply_update(&mut view, &update);
                            None
                        }
                        share::Net::Connected => view.widget.editor().doc().encode_update(None).ok(),
                    }
                });
                if let (Some(whole), Some(share)) = (whole, &self.share) {
                    let _ = share.send(whole);
                }
                return;
            }
            Err(action) => action,
        };
        let Ok(action) = action.downcast::<FolioAction>() else { return };
        match *action {
            // The title says whether there is something to save and what
            // the last save reported.
            FolioAction::Status { unsaved, message } => {
                let mark = if unsaved { "● " } else { "" };
                let message = message.map(|message| format!(" ({message})")).unwrap_or_default();
                ctx.window(window).handle().set_title(&format!("{mark}{}{message}", self.title));
            }
            FolioAction::OpenLink(href) => open_link(&href),
            FolioAction::Update(update) => {
                if let Some(share) = &self.share {
                    let _ = share.send(update);
                }
            }
        }
    }

    /// The editor takes the keyboard from the start, without a click.
    fn on_start(&mut self, state: &mut MasonryState<'_>) {
        for root in state.roots() {
            root.focus_on(Some(self.editor));
        }
    }
}

/// The files next to the open note. An image names its file from the
/// folder of the note.
struct Files {
    folder: Option<PathBuf>,
    /// What was read so far, and what could not be read.
    pictures: RefCell<HashMap<String, Option<Picture>>>,
}

impl Assets for Files {
    fn picture(&self, src: &str) -> Option<Picture> {
        let folder = self.folder.as_ref()?;
        let mut pictures = self.pictures.borrow_mut();
        let read = || {
            // A web address is not a file. The demo fetches nothing.
            if src.contains("://") {
                return None;
            }
            let image = image::open(folder.join(src)).ok()?.into_rgba8();
            let (width, height) = image.dimensions();
            Some(Picture { width, height, rgba: Arc::new(image.into_raw()) })
        };
        pictures.entry(src.to_owned()).or_insert_with(read).clone()
    }

    fn store(&self, name: &str, bytes: &[u8]) -> Option<String> {
        let folder = self.folder.as_ref()?;
        // Only the name counts, and a file that is there stays.
        let name = std::path::Path::new(name).file_name()?.to_str()?.to_owned();
        let free = (0..1000)
            .map(|count| if count == 0 { name.clone() } else { format!("{count}-{name}") })
            .find(|name| !folder.join(name).exists())?;
        std::fs::write(folder.join(&free), bytes).ok()?;
        Some(free)
    }
}

/// The notes next to the open one: every Markdown file in its folder.
struct Notes {
    folder: Option<PathBuf>,
}

impl CompletionSource for Notes {
    fn items(&self, kind: TriggerKind, query: &str) -> Vec<CompletionItem> {
        // The demo knows no users, so `@` offers nothing.
        let (TriggerKind::Wikilink, Some(folder)) = (kind, &self.folder) else { return Vec::new() };
        let query = query.to_lowercase();
        let mut titles: Vec<String> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
            .filter(|title| title.to_lowercase().contains(&query))
            .collect();
        titles.sort();
        titles
            .into_iter()
            .map(|title| CompletionItem::insert(title.clone(), format!("[[{title}]]")))
            .collect()
    }
}

/// A small checker to show how findings look: a word written twice in a
/// row.
struct Doubles;

impl Checker for Doubles {
    fn check(&self, segment: &Segment) -> Vec<Finding> {
        let mut findings = Vec::new();
        let mut previous: Option<(usize, &str)> = None;
        for (at, word) in segment.text.split_word_bound_indices() {
            if word.trim().is_empty() {
                continue;
            }
            if let Some((start, before)) = previous
                && before.eq_ignore_ascii_case(word)
                && word.chars().all(char::is_alphabetic)
            {
                findings.push(Finding {
                    range: start as u32..(at + word.len()) as u32,
                    severity: Severity::Warning,
                    message: format!("\"{word}\" is written twice"),
                    fixes: vec![before.to_owned()],
                    source: "doubles".to_owned(),
                });
            }
            previous = Some((at, word));
        }
        findings
    }
}

/// Hand a link to the system. Only web and mail links go out, since a
/// link in a note can say anything.
fn open_link(href: &str) {
    if !["https://", "http://", "mailto:"].iter().any(|scheme| href.starts_with(scheme)) {
        return;
    }
    let mut command = if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    if let Err(error) = command.arg(href).spawn() {
        eprintln!("cannot open {href}: {error}");
    }
}

fn main() {
    // `--listen address` and `--connect address` share the document with
    // another demo. Anything else is the file to open.
    let mut args = std::env::args_os().skip(1);
    let (mut path, mut role) = (None, None);
    while let Some(arg) = args.next() {
        let address = |args: &mut dyn Iterator<Item = std::ffi::OsString>| {
            args.next().and_then(|address| address.into_string().ok()).unwrap_or_else(|| {
                eprintln!("an address such as 127.0.0.1:7878 is missing");
                std::process::exit(2);
            })
        };
        match arg.to_str() {
            Some("--listen") => role = Some(share::Role::Listen(address(&mut args))),
            Some("--connect") => role = Some(share::Role::Connect(address(&mut args))),
            _ => path = Some(PathBuf::from(arg)),
        }
    }
    let markdown = match &path {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(markdown) => markdown,
            // A file that does not exist yet starts empty.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                eprintln!("cannot read {}: {error}", path.display());
                std::process::exit(1);
            }
        },
        None => SAMPLE.to_owned(),
    };
    // The demo that connects starts with nothing and gets the document
    // of the other one. A file name then only says where Ctrl+S writes.
    // What the file holds does not go in, or both would have it twice.
    let editor_state = match &role {
        Some(share::Role::Connect(_)) => open_replica(folio_markdown::Syntax::standard()),
        _ => open(&markdown),
    };
    let title = match &path {
        Some(path) => format!("Folio: {}", path.display()),
        None => "Folio".to_owned(),
    };
    // Wikilinks complete to the other notes in the folder of this one.
    let folder =
        path.as_ref().and_then(|path| path.parent()).map(|folder| match folder.as_os_str().is_empty() {
            true => PathBuf::from("."),
            false => folder.to_owned(),
        });
    let files = Files { folder: folder.clone(), pictures: RefCell::default() };
    let view = FolioView::new(editor_state, path)
        .with_completions(Notes { folder })
        .with_assets(files)
        .with_math(math::Typst::new())
        .with_checker(Doubles);
    let view = if role.is_some() { view.with_sharing() } else { view };
    let editor = WidgetId::next();
    // The view scrolls its own content, so it is the whole window.
    let root = NewWidget::new_with_id(view, editor);
    let window = Window::default_attributes().with_title(title.clone());
    let event_loop = masonry_winit::app::EventLoop::with_user_event().build().unwrap();
    let window_id = WindowId::next();
    let share = role.map(|role| share::start(role, event_loop.create_proxy(), window_id, editor));
    masonry_winit::app::run_with(
        event_loop,
        vec![NewWindow::new_with_id(window_id, window, root.erased())],
        Driver { editor, share, title },
        default_property_set(),
    )
    .unwrap();
}
