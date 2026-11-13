//! A demo of the Folio editor: `folio-demo note.md` opens a Markdown file,
//! Ctrl+S saves it.

use folio_masonry::{FolioAction, FolioView, open};
use masonry::core::{ErasedAction, NewWidget, WidgetId};
use masonry::theme::default_property_set;
use masonry::widgets::Portal;
use masonry_winit::app::{AppDriver, DriverCtx, MasonryState, NewWindow, WindowId};
use masonry_winit::winit::window::Window;
use std::path::PathBuf;

const SAMPLE: &str = include_str!("sample.md");

struct Driver {
    editor: WidgetId,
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
        }
    }

    /// The editor takes the keyboard from the start, without a click.
    fn on_start(&mut self, state: &mut MasonryState<'_>) {
        for root in state.roots() {
            root.focus_on(Some(self.editor));
        }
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
    let path = std::env::args_os().nth(1).map(PathBuf::from);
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
    let title = match &path {
        Some(path) => format!("Folio: {}", path.display()),
        None => "Folio".to_owned(),
    };
    let view = FolioView::new(open(&markdown), path);
    let editor = WidgetId::next();
    let root = Portal::new(NewWidget::new_with_id(view, editor)).constrain_horizontal(true);
    let window = Window::default_attributes().with_title(title.clone());
    masonry_winit::app::run(
        masonry_winit::app::EventLoop::with_user_event(),
        vec![NewWindow::new(window, NewWidget::new(root).erased())],
        Driver { editor, title },
        default_property_set(),
    )
    .unwrap();
}
