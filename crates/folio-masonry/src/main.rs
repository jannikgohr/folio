//! A demo of the Folio editor: `folio-demo note.md` opens a Markdown file,
//! Ctrl+S saves it.

use folio_masonry::{FolioView, open};
use masonry::core::{ErasedAction, NewWidget, WidgetId};
use masonry::theme::default_property_set;
use masonry::widgets::Portal;
use masonry_winit::app::{AppDriver, DriverCtx, MasonryState, NewWindow, WindowId};
use masonry_winit::winit::window::Window;
use std::path::PathBuf;

const SAMPLE: &str = include_str!("sample.md");

struct Driver {
    editor: WidgetId,
}

impl AppDriver for Driver {
    fn on_action(&mut self, _: WindowId, _: &mut DriverCtx<'_, '_>, _: WidgetId, _: ErasedAction) {}

    /// The editor takes the keyboard from the start, without a click.
    fn on_start(&mut self, state: &mut MasonryState<'_>) {
        for root in state.roots() {
            root.focus_on(Some(self.editor));
        }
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
    let window = Window::default_attributes().with_title(title);
    masonry_winit::app::run(
        masonry_winit::app::EventLoop::with_user_event(),
        vec![NewWindow::new(window, NewWidget::new(root).erased())],
        Driver { editor },
        default_property_set(),
    )
    .unwrap();
}
