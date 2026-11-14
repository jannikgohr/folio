//! The demo app: one note, kept in the app's own folder.

use folio_masonry::{FolioView, open};
use masonry::core::{ErasedAction, NewWidget, WidgetId};
use masonry::theme::default_property_set;
use masonry_winit::app::{AppDriver, DriverCtx, MasonryState, MasonryUserEvent, NewWindow, WindowId};
use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::platform::android::activity::AndroidApp;
use winit::window::Window;

use crate::Keyboard;

const SAMPLE: &str = include_str!("../../folio-masonry/src/sample.md");

/// Says that the keyboard did something. It comes from the main thread
/// of the app to the thread of the editor.
#[derive(Debug)]
struct Typed;

struct Driver {
    editor: WidgetId,
    keyboard: Option<Keyboard>,
}

impl AppDriver for Driver {
    fn on_action(
        &mut self,
        window: WindowId,
        ctx: &mut DriverCtx<'_, '_>,
        _: WidgetId,
        action: ErasedAction,
    ) {
        let (Ok(_), Some(keyboard)) = (action.downcast::<Typed>(), &self.keyboard) else { return };
        let inputs = keyboard.take();
        let scale = ctx.window(window).handle().scale_factor();
        let (top, bottom) = keyboard.insets();
        ctx.render_root(window).edit_widget(self.editor, |mut widget| {
            let mut view = widget.downcast::<FolioView>();
            FolioView::set_insets(&mut view, top / scale, bottom / scale);
            for input in inputs {
                FolioView::keyboard_input(&mut view, input);
            }
        });
    }

    fn on_start(&mut self, state: &mut MasonryState<'_>) {
        for root in state.roots() {
            root.focus_on(Some(self.editor));
        }
    }
}

/// The emulator's Vulkan hands out no frames to draw on. Its OpenGL
/// does.
fn in_emulator() -> bool {
    let hardware = std::process::Command::new("getprop").arg("ro.hardware").output();
    hardware.is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "ranchu")
}

#[allow(unsafe_code, reason = "the name Android looks for")]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if in_emulator() {
        // Nothing else has started yet that could read the environment
        // at the same time.
        #[allow(unsafe_code, reason = "set before any other thread of ours runs")]
        unsafe {
            std::env::set_var("WGPU_BACKEND", "gl");
        }
    }
    let path = app.internal_data_path().map(|folder| folder.join("note.md"));
    let markdown = path.as_ref().and_then(|path| std::fs::read_to_string(path).ok());
    let event_loop =
        masonry_winit::app::EventLoop::with_user_event().with_android_app(app.clone()).build().unwrap();

    let (window, editor) = (WindowId::next(), WidgetId::next());
    let proxy = event_loop.create_proxy();
    let keyboard = Keyboard::attach(&app, move || {
        let _ = proxy.send_event(MasonryUserEvent::Action(window, Box::new(Typed), editor));
    });
    let mut view = FolioView::new(open(markdown.as_deref().unwrap_or(SAMPLE)), path);
    match &keyboard {
        Ok(keyboard) => view = view.with_keyboard(keyboard.clone()),
        Err(error) => eprintln!("folio: no soft keyboard: {error}"),
    }
    let root = NewWidget::new_with_id(view, editor);
    masonry_winit::app::run_with(
        event_loop,
        vec![NewWindow::new_with_id(window, Window::default_attributes(), root.erased())],
        Driver { editor, keyboard: keyboard.ok() },
        default_property_set(),
    )
    .unwrap();
}
