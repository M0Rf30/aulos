// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

package dev.gpui.mobile;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.graphics.Insets;
import android.media.AudioManager;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.view.DisplayCutout;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * The Activity of the gpui-ce Android app: a NativeActivity plus the Java half of gpui_ce_mobile's
 * text input and window insets.
 *
 * <p>NativeActivity alone gives the IME a key-event-only connection (no committed text, no
 * composition): gpui_ce_mobile then logs "IME requires GpuiInputActivity" and shows no keyboard.
 * It calls the {@code gpui*} methods below from its render thread (names and signatures are fixed
 * by its jni.rs) and receives text and insets through the two natives, which its library exports
 * as {@code Java_dev_gpui_mobile_GpuiInputActivity_*}. Everything that touches a View runs on the
 * UI thread.
 *
 * <p>The window draws edge to edge: the app keeps its content clear of the bars, the cutout and
 * the keyboard by the insets {@link #nativeInsets} reports (physical pixels).
 *
 * <p>IME event kinds, as gpui_ce_mobile's text_input.rs reads them: 0 compose, 1 commit, 2 delete
 * surrounding text (UTF-16), 3 delete surrounding (code points), 5 keyboard hidden by the user,
 * 6 set selection.
 *
 * <p>Compiled by crates/aulos/android/package.sh (javac + d8) into the APK's classes2.dex.
 */
public class GpuiInputActivity extends NativeActivity {
    private static final int COMPOSE = 0;
    private static final int COMMIT = 1;
    private static final int DELETE = 2;
    private static final int DELETE_CODE_POINTS = 3;
    private static final int HIDDEN_BY_USER = 5;
    private static final int SELECT = 6;

    static native void nativeIme(long session, int kind, String text, int start, int end,
                                 long generation);

    native void nativeInsets(int safeTop, int safeRight, int safeBottom, int safeLeft,
                             int imeTop, int imeRight, int imeBottom, int imeLeft);

    private ImeProxy proxy;
    /** The GPUI input session the keyboard is shown for; 0 while it is hidden. */
    private volatile long session;
    int inputType = InputType.TYPE_CLASS_TEXT;
    private long generation;
    private boolean imeVisible;

    // The focused GPUI field as the native side last reported it (gpuiUpdateInputSnapshot).
    String snapshotText = "";
    int snapshotSelStart;
    int snapshotSelEnd;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // NativeActivity dlopens the app's library itself, which does not bind `native` methods to
        // this class's loader; loading it here, before NativeActivity does, does (the second load
        // returns the same handle). The name is the one cargo-apk put in the manifest.
        try {
            ActivityInfo info = getPackageManager()
                    .getActivityInfo(getComponentName(), PackageManager.GET_META_DATA);
            System.loadLibrary(info.metaData.getString("android.app.lib_name"));
        } catch (PackageManager.NameNotFoundException | RuntimeException e) {
            throw new IllegalStateException("cannot load the app library", e);
        }
        edgeToEdge();
        super.onCreate(savedInstanceState);
        // The volume keys change the music volume while nothing plays too, not the ringer's.
        setVolumeControlStream(AudioManager.STREAM_MUSIC);
        proxy = new ImeProxy(this);
        addContentView(proxy, new ViewGroup.LayoutParams(1, 1));
        getWindow().getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            reportInsets(insets);
            return view.onApplyWindowInsets(insets);
        });
    }

    /** The file, folder and save dialogs of {@link io.github.m0rf30.aulos.Storage}. */
    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (!io.github.m0rf30.aulos.Storage.onActivityResult(this, requestCode, resultCode, data)) {
            super.onActivityResult(requestCode, resultCode, data);
        }
    }

    /** The home screen, not the end of the app: playback goes on in the background. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        moveTaskToBack(true);
    }

    @SuppressWarnings("deprecation")
    private void edgeToEdge() {
        Window window = getWindow();
        window.clearFlags(WindowManager.LayoutParams.FLAG_TRANSLUCENT_STATUS
                | WindowManager.LayoutParams.FLAG_TRANSLUCENT_NAVIGATION);
        window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        if (Build.VERSION.SDK_INT >= 28) {
            window.getAttributes().layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
        } else {
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        }
    }

    /**
     * Reports the window insets to the native side again; called over JNI by gpui_ce_mobile when
     * a window gets its surface and on resume. Android dispatches insets once, usually before the
     * native library has a session to take them, and does not repeat an unchanged dispatch, so
     * without this the first layout would run with no system-bar insets.
     */
    public void requestInsets() {
        runOnUiThread(() -> {
            View decor = getWindow().getDecorView();
            WindowInsets current = decor.getRootWindowInsets();
            if (current != null) {
                reportInsets(current);
            } else {
                decor.requestApplyInsets();
            }
        });
    }

    @SuppressWarnings("deprecation")
    private void reportInsets(WindowInsets insets) {
        int safeTop, safeRight, safeBottom, safeLeft, imeBottom;
        boolean visible;
        if (Build.VERSION.SDK_INT >= 30) {
            Insets safe = insets.getInsets(
                    WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsets.Type.ime());
            safeTop = safe.top;
            safeRight = safe.right;
            safeBottom = safe.bottom;
            safeLeft = safe.left;
            imeBottom = ime.bottom;
            visible = insets.isVisible(WindowInsets.Type.ime());
        } else {
            safeTop = insets.getStableInsetTop();
            safeRight = insets.getStableInsetRight();
            safeBottom = insets.getStableInsetBottom();
            safeLeft = insets.getStableInsetLeft();
            if (Build.VERSION.SDK_INT >= 28) {
                DisplayCutout cutout = insets.getDisplayCutout();
                if (cutout != null) {
                    safeTop = Math.max(safeTop, cutout.getSafeInsetTop());
                    safeRight = Math.max(safeRight, cutout.getSafeInsetRight());
                    safeBottom = Math.max(safeBottom, cutout.getSafeInsetBottom());
                    safeLeft = Math.max(safeLeft, cutout.getSafeInsetLeft());
                }
            }
            // Before API 30 the keyboard is whatever the system bottom inset adds to the stable one.
            int systemBottom = insets.getSystemWindowInsetBottom();
            imeBottom = systemBottom > insets.getStableInsetBottom() ? systemBottom : 0;
            visible = imeBottom > 0;
        }
        nativeInsets(safeTop, safeRight, safeBottom, safeLeft, 0, 0, imeBottom, 0);
        if (imeVisible && !visible && session != 0) {
            // Hidden with back or the keyboard's own button while the field keeps focus.
            send(HIDDEN_BY_USER, "", 0, 0);
        }
        imeVisible = visible;
    }

    /**
     * Dark navigation-bar icons for a light bar (and white ones for a dark bar); called over JNI
     * by the app, which colors the bars itself (gpui_ce_mobile's set_system_chrome does the
     * status bar's icons but not the navigation bar's).
     */
    @SuppressWarnings("deprecation")
    public void aulosLightNavigationBar(boolean light) {
        runOnUiThread(() -> {
            Window window = getWindow();
            if (Build.VERSION.SDK_INT >= 30) {
                window.getInsetsController().setSystemBarsAppearance(
                        light ? WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS : 0,
                        WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
            } else {
                View decor = window.getDecorView();
                int flags = decor.getSystemUiVisibility();
                decor.setSystemUiVisibility(light
                        ? flags | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
                        : flags & ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
            }
        });
    }

    void send(int kind, String text, int start, int end) {
        long current = session;
        if (current != 0) {
            nativeIme(current, kind, text, start, end, ++generation);
        }
    }

    private InputMethodManager imm() {
        return (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
    }

    // -- called by gpui_ce_mobile (render thread) ---------------------------------------------

    public void gpuiShowKeyboard(int keyboardType, long newSession) {
        runOnUiThread(() -> {
            session = newSession;
            switch (keyboardType) {
                case 1:
                    inputType = InputType.TYPE_CLASS_TEXT
                            | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS;
                    break;
                case 2:
                    inputType = InputType.TYPE_CLASS_PHONE;
                    break;
                case 3:
                    inputType = InputType.TYPE_CLASS_NUMBER;
                    break;
                case 4:
                    inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI;
                    break;
                case 5:
                    inputType = InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL;
                    break;
                default:
                    inputType = InputType.TYPE_CLASS_TEXT
                            | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                            | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
                    break;
            }
            proxy.requestFocus();
            InputMethodManager imm = imm();
            imm.restartInput(proxy);
            imm.showSoftInput(proxy, 0);
        });
    }

    public void gpuiHideKeyboard(long oldSession) {
        runOnUiThread(() -> {
            session = 0;
            imm().hideSoftInputFromWindow(proxy.getWindowToken(), 0);
            proxy.clearFocus();
        });
    }

    public void gpuiResetComposition(long newSession) {
        runOnUiThread(() -> {
            session = newSession;
            imm().restartInput(proxy);
        });
    }

    public void gpuiUpdateInputSnapshot(long forSession, String text, int selStart, int selEnd,
                                        int markStart, int markEnd, long forGeneration) {
        runOnUiThread(() -> {
            if (forSession != session) {
                return;
            }
            snapshotText = text == null ? "" : text;
            snapshotSelStart = selStart;
            snapshotSelEnd = selEnd;
            imm().updateSelection(proxy, selStart, selEnd, markStart, markEnd);
        });
    }

    // -- the IME's view of the focused GPUI field ---------------------------------------------

    // Static nested: d8 8.2 cannot read the MethodParameters javac 21 writes for the outer-instance
    // parameter of an inner class.
    private static final class ImeProxy extends View {
        private final GpuiInputActivity owner;

        ImeProxy(GpuiInputActivity owner) {
            super(owner);
            this.owner = owner;
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo info) {
            info.inputType = owner.inputType;
            info.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            info.initialSelStart = owner.snapshotSelStart;
            info.initialSelEnd = owner.snapshotSelEnd;
            return new Connection(owner, this);
        }
    }

    private static final class Connection extends BaseInputConnection {
        private final GpuiInputActivity owner;
        private String composing = "";

        Connection(GpuiInputActivity owner, View view) {
            super(view, false);
            this.owner = owner;
        }

        @Override
        public boolean commitText(CharSequence text, int newCursorPosition) {
            composing = "";
            owner.send(COMMIT, text.toString(), 0, 0);
            return true;
        }

        @Override
        public boolean setComposingText(CharSequence text, int newCursorPosition) {
            composing = text.toString();
            int cursor = composing.length();
            owner.send(COMPOSE, composing, cursor, cursor);
            return true;
        }

        @Override
        public boolean finishComposingText() {
            if (!composing.isEmpty()) {
                String text = composing;
                composing = "";
                owner.send(COMMIT, text, 0, 0);
            }
            return true;
        }

        @Override
        public boolean deleteSurroundingText(int beforeLength, int afterLength) {
            owner.send(DELETE, "", beforeLength, afterLength);
            return true;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
            owner.send(DELETE_CODE_POINTS, "", beforeLength, afterLength);
            return true;
        }

        @Override
        public boolean setSelection(int start, int end) {
            owner.send(SELECT, "", start, end);
            return true;
        }

        @Override
        public CharSequence getTextBeforeCursor(int n, int flags) {
            int end = Math.max(0, Math.min(owner.snapshotSelStart, owner.snapshotText.length()));
            return owner.snapshotText.substring(Math.max(0, end - n), end);
        }

        @Override
        public CharSequence getTextAfterCursor(int n, int flags) {
            int start = Math.max(0, Math.min(owner.snapshotSelEnd, owner.snapshotText.length()));
            // An IME may ask for Integer.MAX_VALUE: `start + n` would overflow.
            return owner.snapshotText.substring(start,
                    start + Math.min(n, owner.snapshotText.length() - start));
        }

        @Override
        public boolean performEditorAction(int actionCode) {
            // A Done/Go/Send key: deliver it as the Enter key, as a hardware keyboard would.
            sendKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER));
            sendKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER));
            return true;
        }
    }
}
