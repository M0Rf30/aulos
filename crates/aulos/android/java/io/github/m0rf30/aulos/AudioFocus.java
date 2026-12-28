// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

package io.github.m0rf30.aulos;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;

/**
 * Audio focus and "becoming noisy" for the player, the Android rules for a music app that shares
 * the speaker with calls, navigation prompts and other players.
 *
 * <p>Rust ({@code crates/aulos/src/android/focus.rs}) tells {@link #update} whenever playback
 * starts or stops; this class takes focus while music plays and gives it back when it does not,
 * and answers with {@link #nativeEvent}:
 * <ul>
 * <li>another app takes focus for good: {@link #PAUSE}, and focus is given up;</li>
 * <li>another app takes it for a moment (a call, a navigation prompt, an assistant):
 * {@link #PAUSE}, and focus is kept so that {@link #PLAY} follows when it comes back. A pause
 * the user makes in between cancels the resume;</li>
 * <li>the headphones or the Bluetooth link go away ({@code ACTION_AUDIO_BECOMING_NOISY}) while
 * music plays or waits out a short loss: {@link #PAUSE} and no resume, so the speaker does
 * not suddenly play it out loud.</li>
 * </ul>
 * Callbacks come on the main thread. Compiled by crates/aulos/android/package.sh (javac + d8)
 * into the APK's classes2.dex.
 */
public final class AudioFocus {
    /** What {@link #nativeEvent} reports. */
    public static final int PLAY = 1;
    public static final int PAUSE = 2;

    /** Implemented in Rust, registered with RegisterNatives. */
    private static native void nativeEvent(int event);

    private static final Object LOCK = new Object();
    private static final Handler HANDLER = new Handler(Looper.getMainLooper());

    /** Whether focus is held. */
    private static boolean held;
    /** Whether the last pause was this class's (a transient loss), so focus is kept for it. */
    private static boolean pausedByFocus;
    private static boolean noisyRegistered;
    private static AudioFocusRequest request;

    private static final AudioManager.OnAudioFocusChangeListener LISTENER =
            new AudioManager.OnAudioFocusChangeListener() {
                @Override
                public void onAudioFocusChange(int change) {
                    switch (change) {
                        case AudioManager.AUDIOFOCUS_LOSS:
                            synchronized (LOCK) {
                                pausedByFocus = false;
                                held = false;
                            }
                            nativeEvent(PAUSE);
                            break;
                        case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
                        case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK:
                            synchronized (LOCK) {
                                pausedByFocus = true;
                            }
                            nativeEvent(PAUSE);
                            break;
                        case AudioManager.AUDIOFOCUS_GAIN:
                            boolean resume;
                            synchronized (LOCK) {
                                resume = pausedByFocus;
                                pausedByFocus = false;
                            }
                            if (resume) {
                                nativeEvent(PLAY);
                            }
                            break;
                        default:
                            break;
                    }
                }
            };

    private static final BroadcastReceiver NOISY = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                synchronized (LOCK) {
                    if (pausedByFocus) {
                        // Unplugged during a call: give focus up, or its end would resume
                        // playback on the speaker.
                        pausedByFocus = false;
                        unregister(context.getApplicationContext());
                        abandon(context.getApplicationContext());
                    }
                }
                nativeEvent(PAUSE);
            }
        }
    };

    private AudioFocus() {
    }

    /**
     * Playback started ({@code playing}) or stopped. Starting takes focus (a refusal, as during
     * a call, pauses again at once); stopping gives it up, unless the stop was a transient loss
     * of focus that {@link #PLAY} is to undo.
     */
    public static void update(Context context, boolean playing) {
        Context app = context.getApplicationContext();
        boolean refused = false;
        synchronized (LOCK) {
            if (playing) {
                pausedByFocus = false;
                if (!held) {
                    refused = !acquire(app);
                }
                if (!refused && !noisyRegistered) {
                    register(app);
                }
            } else if (!pausedByFocus) {
                // A transient loss keeps both focus and the receiver.
                unregister(app);
                abandon(app);
            }
        }
        if (refused) {
            nativeEvent(PAUSE);
        }
    }

    /** Gives everything back: focus, the receiver, a pending resume. */
    public static void release(Context context) {
        Context app = context.getApplicationContext();
        synchronized (LOCK) {
            pausedByFocus = false;
            unregister(app);
            abandon(app);
        }
    }

    private static boolean acquire(Context app) {
        AudioManager manager = (AudioManager) app.getSystemService(Context.AUDIO_SERVICE);
        if (manager == null) {
            // No audio service to arbitrate: play on.
            return true;
        }
        if (request == null) {
            AudioAttributes attributes = new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build();
            request = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(attributes)
                    .setOnAudioFocusChangeListener(LISTENER, HANDLER)
                    .build();
        }
        held = manager.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        return held;
    }

    private static void abandon(Context app) {
        if (!held || request == null) {
            held = false;
            return;
        }
        held = false;
        AudioManager manager = (AudioManager) app.getSystemService(Context.AUDIO_SERVICE);
        if (manager != null) {
            manager.abandonAudioFocusRequest(request);
        }
    }

    private static void register(Context app) {
        IntentFilter filter = new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
        if (Build.VERSION.SDK_INT >= 33) {
            app.registerReceiver(NOISY, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            app.registerReceiver(NOISY, filter);
        }
        noisyRegistered = true;
    }

    private static void unregister(Context app) {
        if (!noisyRegistered) {
            return;
        }
        noisyRegistered = false;
        try {
            app.unregisterReceiver(NOISY);
        } catch (IllegalArgumentException error) {
            // Already gone.
        }
    }
}
