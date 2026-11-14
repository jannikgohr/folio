package dev.folio.input;

import android.app.Activity;
import android.content.Context;
import android.graphics.Insets;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.TextUtils;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.ExtractedText;
import android.view.inputmethod.ExtractedTextRequest;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * The view the soft keyboard talks to. It draws nothing. It keeps the text
 * around the caret for the keyboard to read and change, and tells the
 * editor every time the keyboard changed it.
 *
 * All offsets on this side are UTF-16 units, as Android counts.
 */
public final class FolioInput extends View {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static FolioInput view;

    private final Editable text = Editable.Factory.getInstance().newEditable("");
    private final InputMethodManager manager;
    /** Which text of the editor this is. The editor counts them. */
    private int epoch;
    /** How many batch edits of the keyboard are open. */
    private int batch;
    /** What the editor was last told. */
    private String toldText = "";
    private int toldAnchor, toldHead, toldComposeStart = -1, toldComposeEnd = -1;

    /** The keyboard changed the text. Called on the main thread. */
    private static native void onState(
            String text, int anchor, int head, int composeStart, int composeEnd, int epoch);

    /** The keyboard sent a key that is no text. Called on the main thread. */
    private static native void onKey(int code, int epoch);

    /**
     * How many pixels the system covers at the top and at the bottom of the
     * window: its bars and the keyboard. Called on the main thread.
     */
    private static native void onInsets(int top, int bottom);

    /** Put the view into the activity. Called from any thread. */
    public static void attach(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (view != null && view.getParent() instanceof ViewGroup) {
                    ((ViewGroup) view.getParent()).removeView(view);
                }
                view = new FolioInput(activity);
                activity.addContentView(view, new ViewGroup.LayoutParams(1, 1));
                view.requestFocus();
                // A native activity draws on the whole window, under the
                // bars and under the keyboard. It has to be told where
                // they are.
                View decor = activity.getWindow().getDecorView();
                decor.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
                    @Override
                    public WindowInsets onApplyWindowInsets(View decor, WindowInsets insets) {
                        if (Build.VERSION.SDK_INT >= 30) {
                            Insets bars = insets.getInsets(
                                    WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                            Insets keyboard = insets.getInsets(WindowInsets.Type.ime());
                            onInsets(bars.top, Math.max(bars.bottom, keyboard.bottom));
                        } else {
                            onInsets(insets.getSystemWindowInsetTop(), insets.getSystemWindowInsetBottom());
                        }
                        return decor.onApplyWindowInsets(insets);
                    }
                });
                decor.requestApplyInsets();
            }
        });
    }

    /** The editor has a text the keyboard did not make. Called from any thread. */
    public static void setState(final String content, final int anchor, final int head, final int epoch) {
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                if (view != null) {
                    view.take(content, anchor, head, epoch);
                }
            }
        });
    }

    /** Bring the keyboard up or put it away. Called from any thread. */
    public static void show(final boolean visible) {
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                if (view == null) {
                    return;
                }
                if (visible) {
                    view.requestFocus();
                    view.manager.showSoftInput(view, 0);
                } else {
                    view.manager.hideSoftInputFromWindow(view.getWindowToken(), 0);
                }
            }
        });
    }

    private FolioInput(Context context) {
        super(context);
        manager = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
        setFocusable(true);
        setFocusableInTouchMode(true);
    }

    private void take(String content, int anchor, int head, int newEpoch) {
        epoch = newEpoch;
        anchor = Math.max(0, Math.min(anchor, content.length()));
        head = Math.max(0, Math.min(head, content.length()));
        boolean sameText = content.contentEquals(text);
        if (!sameText) {
            text.replace(0, text.length(), content);
            BaseInputConnection.removeComposingSpans(text);
        }
        Selection.setSelection(text, anchor, head);
        toldText = content;
        toldAnchor = anchor;
        toldHead = head;
        toldComposeStart = BaseInputConnection.getComposingSpanStart(text);
        toldComposeEnd = BaseInputConnection.getComposingSpanEnd(text);
        if (sameText) {
            // Only the caret moved. The keyboard decides what that means
            // for the word it composes.
            manager.updateSelection(
                    this, Math.min(anchor, head), Math.max(anchor, head), toldComposeStart, toldComposeEnd);
        } else {
            manager.restartInput(this);
        }
    }

    /** Tell the editor and the keyboard what the text is now, if it changed. */
    private void tell() {
        if (batch > 0) {
            return;
        }
        String now = text.toString();
        int anchor = Math.max(0, Selection.getSelectionStart(text));
        int head = Math.max(0, Selection.getSelectionEnd(text));
        int composeStart = BaseInputConnection.getComposingSpanStart(text);
        int composeEnd = BaseInputConnection.getComposingSpanEnd(text);
        if (composeStart > composeEnd) {
            int swap = composeStart;
            composeStart = composeEnd;
            composeEnd = swap;
        }
        boolean same = now.equals(toldText) && anchor == toldAnchor && head == toldHead
                && composeStart == toldComposeStart && composeEnd == toldComposeEnd;
        if (same) {
            return;
        }
        toldText = now;
        toldAnchor = anchor;
        toldHead = head;
        toldComposeStart = composeStart;
        toldComposeEnd = composeEnd;
        onState(now, anchor, head, composeStart, composeEnd, epoch);
        manager.updateSelection(this, Math.min(anchor, head), Math.max(anchor, head), composeStart, composeEnd);
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo info) {
        info.inputType = InputType.TYPE_CLASS_TEXT
                | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
        info.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN
                | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                | EditorInfo.IME_ACTION_NONE;
        int anchor = Math.max(0, Selection.getSelectionStart(text));
        int head = Math.max(0, Selection.getSelectionEnd(text));
        info.initialSelStart = Math.min(anchor, head);
        info.initialSelEnd = Math.max(anchor, head);
        info.initialCapsMode = TextUtils.getCapsMode(text, info.initialSelStart, info.inputType);
        return new Connection();
    }

    /**
     * What the keyboard calls. The base class does the editing on the
     * text. This class only notices that something was done.
     */
    private final class Connection extends BaseInputConnection {
        Connection() {
            super(FolioInput.this, true);
        }

        @Override
        public Editable getEditable() {
            return text;
        }

        @Override
        public boolean beginBatchEdit() {
            batch++;
            return true;
        }

        @Override
        public boolean endBatchEdit() {
            if (batch > 0) {
                batch--;
            }
            tell();
            return batch > 0;
        }

        @Override
        public void closeConnection() {
            super.closeConnection();
            batch = 0;
            tell();
        }

        @Override
        public boolean commitText(CharSequence content, int newCursorPosition) {
            boolean done = super.commitText(content, newCursorPosition);
            tell();
            return done;
        }

        @Override
        public boolean setComposingText(CharSequence content, int newCursorPosition) {
            boolean done = super.setComposingText(content, newCursorPosition);
            tell();
            return done;
        }

        @Override
        public boolean setComposingRegion(int start, int end) {
            boolean done = super.setComposingRegion(start, end);
            tell();
            return done;
        }

        @Override
        public boolean finishComposingText() {
            boolean done = super.finishComposingText();
            tell();
            return done;
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            int anchor = Selection.getSelectionStart(text);
            int head = Selection.getSelectionEnd(text);
            if (before > 0 && after == 0 && anchor == 0 && head == 0) {
                // Nothing stands in front of the caret, so this is
                // Backspace at the start of a block, which joins blocks.
                key(KeyEvent.KEYCODE_DEL);
                return true;
            }
            if (after > 0 && before == 0 && anchor == head && head == text.length()) {
                key(KeyEvent.KEYCODE_FORWARD_DEL);
                return true;
            }
            boolean done = super.deleteSurroundingText(before, after);
            tell();
            return done;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            boolean done = super.deleteSurroundingTextInCodePoints(before, after);
            tell();
            return done;
        }

        @Override
        public boolean setSelection(int start, int end) {
            boolean done = super.setSelection(start, end);
            tell();
            return done;
        }

        @Override
        public boolean commitCompletion(android.view.inputmethod.CompletionInfo completion) {
            boolean done = super.commitCompletion(completion);
            tell();
            return done;
        }

        @Override
        public boolean commitCorrection(android.view.inputmethod.CorrectionInfo correction) {
            boolean done = super.commitCorrection(correction);
            tell();
            return done;
        }

        @Override
        public ExtractedText getExtractedText(ExtractedTextRequest request, int flags) {
            ExtractedText extracted = new ExtractedText();
            extracted.text = text.toString();
            extracted.startOffset = 0;
            extracted.partialStartOffset = -1;
            extracted.partialEndOffset = -1;
            int anchor = Math.max(0, Selection.getSelectionStart(text));
            int head = Math.max(0, Selection.getSelectionEnd(text));
            extracted.selectionStart = Math.min(anchor, head);
            extracted.selectionEnd = Math.max(anchor, head);
            extracted.flags = 0;
            return extracted;
        }

        @Override
        public boolean performEditorAction(int action) {
            key(KeyEvent.KEYCODE_ENTER);
            return true;
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            if (event.getAction() != KeyEvent.ACTION_DOWN) {
                return true;
            }
            switch (event.getKeyCode()) {
                case KeyEvent.KEYCODE_DEL:
                case KeyEvent.KEYCODE_FORWARD_DEL:
                case KeyEvent.KEYCODE_ENTER:
                case KeyEvent.KEYCODE_NUMPAD_ENTER:
                case KeyEvent.KEYCODE_TAB:
                case KeyEvent.KEYCODE_DPAD_LEFT:
                case KeyEvent.KEYCODE_DPAD_RIGHT:
                case KeyEvent.KEYCODE_DPAD_UP:
                case KeyEvent.KEYCODE_DPAD_DOWN:
                    key(event.getKeyCode());
                    return true;
                default:
                    break;
            }
            int character = event.getUnicodeChar();
            if (character != 0) {
                // A keyboard that types with keys. The letter goes the
                // way of all text.
                return commitText(new String(Character.toChars(character)), 1);
            }
            return true;
        }

        /** Send a key behind whatever the text is by now. */
        private void key(int code) {
            finishComposingText();
            onKey(code, epoch);
        }
    }
}
