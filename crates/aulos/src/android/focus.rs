// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Audio focus and the "becoming noisy" broadcast: playback pauses for a call or a navigation
//! prompt and resumes after the short ones, and stops when the headphones are unplugged. The
//! Java half is `crates/aulos/android/java/io/github/m0rf30/aulos/AudioFocus.java`, which
//! documents the rules; this side tells it when playback starts and stops ([`update`], from the
//! media layer) and turns its answers into the same [`MprisCommand`]s the notification buttons
//! send.

use aulos_core::mpris::MprisCommand;
use jni::errors::Result as JniResult;
use jni::objects::JClass;
use jni::sys::jint;
use jni::{Env, NativeMethod, jni_sig, jni_str, native_method};

const CLASS: &str = "io.github.m0rf30.aulos.AudioFocus";

// `AudioFocus.nativeEvent` codes.
const EVENT_PLAY: jint = 1;
const EVENT_PAUSE: jint = 2;

/// `AudioFocus.nativeEvent(int)`, registered with `RegisterNatives`.
// jni 0.22.4's macro expands to the deprecated `Atomic::fetch_update`.
#[allow(deprecated)]
const NATIVE_EVENT: NativeMethod = native_method! {
    static fn native_event(event: jint),
};

/// Called on the Android main thread when another app takes or returns audio focus or the
/// output is about to become the speaker.
fn native_event(_env: &mut Env, _class: JClass, event: jint) -> JniResult<()> {
    match event {
        EVENT_PLAY => super::media::send_command(MprisCommand::Play),
        EVENT_PAUSE => super::media::send_command(MprisCommand::Pause),
        _ => {}
    }
    Ok(())
}

/// Calls `AudioFocus.<method>(activity[, playing])` after binding its native method.
fn call(method: &'static jni::strings::JNIStr, playing: Option<bool>) {
    let outcome = super::with_activity(|env, activity| {
        env.with_local_frame(16, |env| -> JniResult<()> {
            let class = super::load_class(env, activity, CLASS)?;
            // SAFETY: `native_event` matches `AudioFocus.nativeEvent(I)V`.
            unsafe { env.register_native_methods(&class, &[NATIVE_EVENT])? };
            match playing {
                Some(playing) => env.call_static_method(
                    &class,
                    method,
                    jni_sig!("(Landroid/content/Context;Z)V"),
                    &[
                        jni::objects::JValue::Object(activity),
                        jni::objects::JValue::Bool(playing),
                    ],
                )?,
                None => env.call_static_method(
                    &class,
                    method,
                    jni_sig!("(Landroid/content/Context;)V"),
                    &[jni::objects::JValue::Object(activity)],
                )?,
            }
            .v()
        })
    });
    if let Some(Err(error)) = outcome {
        tracing::warn!("audio focus unavailable: {error}");
    }
}

/// Playback started (`playing`) or stopped: takes audio focus and listens for the output
/// becoming noisy, or gives them back.
pub fn update(playing: bool) {
    call(jni_str!("update"), Some(playing));
}

/// Gives focus and the broadcast receiver back for good, at the end of the activity.
pub fn release() {
    call(jni_str!("release"), None);
}
