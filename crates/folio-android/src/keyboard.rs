//! The bridge to the soft keyboard.
//!
//! Android's keyboards talk to a Java `View` through an `InputConnection`.
//! A native activity has no such view, so this module brings one: a small
//! Java class, compiled into `classes.dex` and loaded from memory, that
//! holds the text around the caret for the keyboard. This side tells it
//! what the text is, and hears what the keyboard made of it.
//!
//! The Java class lives on the main thread of the app and the editor on
//! another, so the two sides send each other messages and neither waits.
//! Each text the editor sends has a number. What the keyboard did to an
//! older text than the last one sent is dropped, since it no longer fits.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, OnceLock};

use folio_editor::{InputState, SoftKeyboard};
use folio_masonry::{KeyboardInput, SoftKey};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::jint;
use jni::{JNIEnv, JavaVM, NativeMethod};
use winit::platform::android::activity::AndroidApp;

use crate::mailbox::Mailbox;
use crate::utf16;

/// The Java side, see `java/build.sh`.
static DEX: &[u8] = include_bytes!("classes.dex");

const CLASS: &str = "dev.folio.input.FolioInput";

struct Shared {
    vm: JavaVM,
    class: GlobalRef,
    mailbox: Mailbox,
    /// What the system covers at the top and the bottom of the window,
    /// in pixels.
    insets: (AtomicI32, AtomicI32),
    /// Tells the thread of the editor that something is waiting.
    wake: Box<dyn Fn() + Send + Sync>,
}

/// The Java side calls functions, not objects, so there is one bridge per
/// process.
static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// The soft keyboard of the device. Hand a clone to
/// [`FolioView::with_keyboard`](folio_masonry::FolioView::with_keyboard)
/// and keep one to [`take`](Keyboard::take) what was typed.
#[derive(Clone)]
pub struct Keyboard {
    shared: Arc<Shared>,
}

impl Keyboard {
    /// Put the input view into the activity. `wake` is called on the main
    /// thread of the app whenever the keyboard did something. It should
    /// make the thread of the editor call [`take`](Keyboard::take).
    pub fn attach(app: &AndroidApp, wake: impl Fn() + Send + Sync + 'static) -> Result<Keyboard, String> {
        if let Some(shared) = SHARED.get() {
            return Ok(Keyboard { shared: shared.clone() });
        }
        let shared = Arc::new(load(app, Box::new(wake)).map_err(|error| error.to_string())?);
        let shared = SHARED.get_or_init(|| shared).clone();
        Ok(Keyboard { shared })
    }

    /// What the keyboard did since the last call, in order. Each goes
    /// into [`FolioView::keyboard_input`](folio_masonry::FolioView::keyboard_input).
    pub fn take(&self) -> Vec<KeyboardInput> {
        self.shared.mailbox.take()
    }

    /// How many pixels of the screen the system covers at the top and at
    /// the bottom of the window: its bars, and the keyboard while it is
    /// up. `wake` is called when this changes. Divided by the scale of
    /// the window it goes into
    /// [`FolioView::set_insets`](folio_masonry::FolioView::set_insets).
    pub fn insets(&self) -> (f64, f64) {
        let (top, bottom) = &self.shared.insets;
        (f64::from(top.load(Ordering::Relaxed)), f64::from(bottom.load(Ordering::Relaxed)))
    }

    fn call(
        &self,
        name: &str,
        signature: &str,
        arguments: impl FnOnce(&mut JNIEnv<'_>) -> jni::errors::Result<Vec<jni::sys::jvalue>>,
    ) {
        let result = self.shared.vm.attach_current_thread().and_then(|mut env| {
            let arguments = arguments(&mut env)?;
            let class = JClass::from(env.new_local_ref(&self.shared.class)?);
            let method = env.get_static_method_id(&class, name, signature)?;
            let void = jni::signature::ReturnType::Primitive(jni::signature::Primitive::Void);
            // The arguments were made for this signature right above.
            #[allow(unsafe_code, reason = "a Java call with arguments that match its signature")]
            unsafe { env.call_static_method_unchecked(&class, method, void, &arguments) }.map(drop)
        });
        if let Err(error) = result {
            eprintln!("folio: the keyboard bridge failed in {name}: {error}");
        }
    }
}

impl SoftKeyboard for Keyboard {
    fn update(&self, state: &InputState) {
        let epoch = self.shared.mailbox.next_text();
        let anchor = utf16::to_units(&state.text, state.selection.anchor);
        let head = utf16::to_units(&state.text, state.selection.head);
        self.call("setState", "(Ljava/lang/String;III)V", |env| {
            let text = env.new_string(&state.text)?;
            Ok(vec![
                JValue::Object(&text).as_jni(),
                JValue::Int(anchor).as_jni(),
                JValue::Int(head).as_jni(),
                JValue::Int(epoch).as_jni(),
            ])
        });
    }

    fn show(&self, visible: bool) {
        self.call("show", "(Z)V", |_| Ok(vec![JValue::Bool(visible.into()).as_jni()]));
    }
}

/// Load the Java class and put its view into the activity.
fn load(app: &AndroidApp, wake: Box<dyn Fn() + Send + Sync>) -> jni::errors::Result<Shared> {
    // Both pointers are the app's own and stay valid for as long as it
    // runs.
    #[allow(unsafe_code, reason = "the pointers Android handed to the app")]
    let (vm, activity) = unsafe {
        (JavaVM::from_raw(app.vm_as_ptr().cast())?, JObject::from_raw(app.activity_as_ptr().cast()))
    };
    let class = {
        let mut env = vm.attach_current_thread()?;
        let mut made = || -> jni::errors::Result<GlobalRef> {
            // The buffer is only read, and the bytes live as long as the
            // program.
            #[allow(unsafe_code, reason = "a buffer over bytes that are never freed or written")]
            let buffer = unsafe { env.new_direct_byte_buffer(DEX.as_ptr().cast_mut(), DEX.len())? };
            let parent =
                env.call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
            let loader = env.new_object(
                "dalvik/system/InMemoryDexClassLoader",
                "(Ljava/nio/ByteBuffer;Ljava/lang/ClassLoader;)V",
                &[JValue::Object(&buffer), JValue::Object(&parent)],
            )?;
            let name = env.new_string(CLASS)?;
            let class = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            let class = JClass::from(class);
            let natives = [
                NativeMethod {
                    name: "onState".into(),
                    sig: "(Ljava/lang/String;IIIII)V".into(),
                    fn_ptr: on_state as *mut c_void,
                },
                NativeMethod { name: "onKey".into(), sig: "(II)V".into(), fn_ptr: on_key as *mut c_void },
                NativeMethod {
                    name: "onInsets".into(),
                    sig: "(II)V".into(),
                    fn_ptr: on_insets as *mut c_void,
                },
            ];
            env.register_native_methods(&class, &natives)?;
            env.call_static_method(
                &class,
                "attach",
                "(Landroid/app/Activity;)V",
                &[JValue::Object(&activity)],
            )?;
            env.new_global_ref(&class)
        };
        let made = made();
        if made.is_err() && env.exception_check().unwrap_or(false) {
            // Into the log of the device, where the reason can be read.
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        made?
    };
    Ok(Shared { vm, class, mailbox: Mailbox::default(), insets: Default::default(), wake })
}

/// Queue what the keyboard did, unless it was done to a text the editor
/// has replaced since.
fn queue(epoch: jint, input: KeyboardInput) {
    let Some(shared) = SHARED.get() else { return };
    if shared.mailbox.put(epoch, input) {
        (shared.wake)();
    }
}

extern "system" fn on_state(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    text: JString<'_>,
    anchor: jint,
    head: jint,
    compose_start: jint,
    compose_end: jint,
    epoch: jint,
) {
    let Ok(text) = env.get_string(&text) else { return };
    let state = utf16::state(text.into(), anchor, head, compose_start, compose_end);
    queue(epoch, KeyboardInput::Text(state));
}

extern "system" fn on_key(_env: JNIEnv<'_>, _class: JClass<'_>, code: jint, epoch: jint) {
    // The key codes of `android.view.KeyEvent`.
    let key = match code {
        67 => SoftKey::Backspace,
        112 => SoftKey::Delete,
        66 | 160 => SoftKey::Enter,
        61 => SoftKey::Tab,
        21 => SoftKey::Left,
        22 => SoftKey::Right,
        19 => SoftKey::Up,
        20 => SoftKey::Down,
        _ => return,
    };
    queue(epoch, KeyboardInput::Key(key));
}

extern "system" fn on_insets(_env: JNIEnv<'_>, _class: JClass<'_>, top: jint, bottom: jint) {
    let Some(shared) = SHARED.get() else { return };
    let before =
        (shared.insets.0.swap(top, Ordering::Relaxed), shared.insets.1.swap(bottom, Ordering::Relaxed));
    if before != (top, bottom) {
        (shared.wake)();
    }
}
