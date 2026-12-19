// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The Android entry: `cargo apk` packages this crate's `cdylib` as a
//! `NativeActivity`, whose glue calls [`android_main`] on its own thread.

pub mod focus;
pub mod media;
pub mod storage;

use crate::shell::WindowAppExt as _;
use android_activity::AndroidApp;
use jni::objects::{Global, JClass, JObject, JString, JValue};
use jni::{Env, jni_sig, jni_str};

/// The activity of this process and the VM it lives in.
struct Host {
    vm: jni::JavaVM,
    /// A global reference of our own: `android-activity`'s pointer is freed when the activity
    /// is destroyed, and a call racing with that would use a dead reference. This one keeps
    /// the (finished) Java object valid for as long as any call holds it.
    activity: Global<JObject<'static>>,
}

/// The [`Host`] of the latest [`android_main`] (a relaunch in the same process gets a new
/// activity), shared with the calls that are running so [`android_main`] can replace or clear it
/// without waiting for them.
static HOST: std::sync::Mutex<Option<std::sync::Arc<Host>>> = std::sync::Mutex::new(None);

/// Records the activity of [`android_main`] for [`with_activity`].
fn set_host(android: &AndroidApp) -> jni::errors::Result<()> {
    // SAFETY: the pointer is the JavaVM of this process, valid for its whole life.
    let vm = unsafe { jni::JavaVM::from_raw(android.vm_as_ptr().cast()) };
    let activity = vm.attach_current_thread(|env| {
        // SAFETY: `android-activity` keeps this reference valid while `android_main` runs, which
        // is when this is called; the global reference made from it outlives it.
        let activity =
            unsafe { JObject::from_raw(env, android.activity_as_ptr() as jni::sys::jobject) };
        env.new_global_ref(&activity)
    })?;
    *HOST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(std::sync::Arc::new(Host { vm, activity }));
    Ok(())
}

/// The app's private files directory, set once by [`android_main`].
static BASE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Runs `f` on a thread attached to the JVM, with the activity object of
/// [`HOST`]. `None` when there is no activity. Local references made by `f`
/// are freed when it returns, and a Java exception it leaves pending comes
/// back as the error.
fn with_activity<T>(
    f: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
) -> Option<jni::errors::Result<T>> {
    let host = HOST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()?;
    Some(
        host.vm
            .attach_current_thread(|env| f(env, host.activity.as_obj())),
    )
}

/// Loads the class `name` of the app's dex files through the activity's class loader
/// (`FindClass` on a native thread only sees the boot class path).
fn load_class<'l>(
    env: &mut Env<'l>,
    activity: &JObject,
    name: &str,
) -> jni::errors::Result<JClass<'l>> {
    let loader = env
        .call_method(
            activity,
            jni_str!("getClassLoader"),
            jni_sig!("()Ljava/lang/ClassLoader;"),
            &[],
        )?
        .l()?;
    let name = env.new_string(name)?;
    let class = env
        .call_method(
            &loader,
            jni_str!("loadClass"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
            &[JValue::Object(&name)],
        )?
        .l()?;
    env.cast_local::<JClass>(class)
}

/// The permission that makes the shared Music folder readable.
fn audio_permission_name(env: &mut Env) -> jni::errors::Result<&'static str> {
    let sdk = env
        .get_static_field(
            jni_str!("android/os/Build$VERSION"),
            jni_str!("SDK_INT"),
            jni_sig!("I"),
        )?
        .i()?;
    Ok(if sdk >= 33 {
        "android.permission.READ_MEDIA_AUDIO"
    } else {
        "android.permission.READ_EXTERNAL_STORAGE"
    })
}

/// Whether the audio permission is granted. A JNI failure counts as granted: nothing can be
/// done about it, and the user can still grant it in the system settings.
fn audio_permission_granted() -> bool {
    with_activity(|env, activity| {
        let name = audio_permission_name(env)?;
        let permission = env.new_string(name)?;
        Ok(env
            .call_method(
                activity,
                jni_str!("checkSelfPermission"),
                jni_sig!("(Ljava/lang/String;)I"),
                &[JValue::Object(&permission)],
            )?
            .i()?
            == 0)
    })
    .is_none_or(|granted| granted.unwrap_or(true))
}

/// Asks for the audio permission when it is missing, without waiting for the answer: the
/// dialog must not hold up the window ([`rescan_when_audio_granted`] picks the answer up).
/// Returns whether it is already granted.
fn request_audio_permission() -> bool {
    if audio_permission_granted() {
        return true;
    }
    let result = with_activity(|env, activity| {
        let name = audio_permission_name(env)?;
        let permission = env.new_string(name)?;
        request_permission(env, activity, &permission, 1)
    });
    if let Some(Err(error)) = result {
        tracing::warn!("audio permission request failed: {error}");
    }
    false
}

/// Scans the library once the audio permission is granted (the first scan found nothing to
/// read): every second for a minute, then every 10 s for as long as the window lives.
fn rescan_when_audio_granted(window: gpui::WindowHandle<crate::shell::Shell>, cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        for attempt in 0_u32.. {
            let wait = if attempt < 60 { 1 } else { 10 };
            cx.background_executor()
                .timer(std::time::Duration::from_secs(wait))
                .await;
            if window.update_app(cx, |_, _, _| {}).is_err() {
                return;
            }
            if audio_permission_granted() {
                window
                    .update_app(cx, |app, _, cx| {
                        let reload = app.session.scan_library();
                        app.run(reload, cx);
                    })
                    .ok();
                return;
            }
        }
    })
    .detach();
}

/// `activity.requestPermissions(new String[] { permission }, code)`.
fn request_permission(
    env: &mut Env,
    activity: &JObject,
    permission: &JString,
    code: jni::sys::jint,
) -> jni::errors::Result<()> {
    let class = env.find_class(jni_str!("java/lang/String"))?;
    let list = env.new_object_array(1, class, permission)?;
    env.call_method(
        activity,
        jni_str!("requestPermissions"),
        jni_sig!("([Ljava/lang/String;I)V"),
        &[JValue::Object(&list), JValue::Int(code)],
    )?;
    Ok(())
}

/// Whether the notification permission still has to be asked for, once per
/// install (Android 13+; before that notifications need none, and an answer
/// already given is never asked again).
fn notification_permission_needed(env: &mut Env, activity: &JObject) -> jni::errors::Result<bool> {
    if BASE
        .get()
        .is_none_or(|base| base.join("notification_permission_asked").exists())
    {
        return Ok(false);
    }
    let sdk = env
        .get_static_field(
            jni_str!("android/os/Build$VERSION"),
            jni_str!("SDK_INT"),
            jni_sig!("I"),
        )?
        .i()?;
    if sdk < 33 {
        return Ok(false);
    }
    let permission = env.new_string("android.permission.POST_NOTIFICATIONS")?;
    Ok(env
        .call_method(
            activity,
            jni_str!("checkSelfPermission"),
            jni_sig!("(Ljava/lang/String;)I"),
            &[JValue::Object(&permission)],
        )?
        .i()?
        != 0)
}

/// Shows the system's notification permission dialog and records that it was
/// asked, so it never comes back. Never waits for the answer: the service
/// plays either way, only its notification stays hidden when denied. The app
/// calls this a moment after explaining why (see [`media::sync`]).
pub fn request_notification_permission() {
    let result = with_activity(|env, activity| {
        let permission = env.new_string("android.permission.POST_NOTIFICATIONS")?;
        request_permission(env, activity, &permission, 2)
    });
    let Some(result) = result else { return };
    if let Err(error) = result {
        tracing::warn!("notification permission request failed: {error}");
        return;
    }
    if let Some(base) = BASE.get() {
        let _ = std::fs::write(base.join("notification_permission_asked"), b"");
    }
}

/// The system's languages, most preferred first (`Configuration.getLocales()` of the activity's
/// resources, so a per-app language the user chose counts). Android sets no `LANG`, which is all
/// the desktop language requester reads.
fn system_languages() -> Vec<aulos_core::i18n::LanguageIdentifier> {
    let tags = with_activity(|env, activity| {
        env.with_local_frame(32, |env| -> jni::errors::Result<Vec<String>> {
            let resources = env
                .call_method(
                    activity,
                    jni_str!("getResources"),
                    jni_sig!("()Landroid/content/res/Resources;"),
                    &[],
                )?
                .l()?;
            let config = env
                .call_method(
                    &resources,
                    jni_str!("getConfiguration"),
                    jni_sig!("()Landroid/content/res/Configuration;"),
                    &[],
                )?
                .l()?;
            let locales = env
                .call_method(
                    &config,
                    jni_str!("getLocales"),
                    jni_sig!("()Landroid/os/LocaleList;"),
                    &[],
                )?
                .l()?;
            let count = env
                .call_method(&locales, jni_str!("size"), jni_sig!("()I"), &[])?
                .i()?;
            let mut tags = Vec::new();
            for index in 0..count {
                let locale = env
                    .call_method(
                        &locales,
                        jni_str!("get"),
                        jni_sig!("(I)Ljava/util/Locale;"),
                        &[JValue::Int(index)],
                    )?
                    .l()?;
                let tag = env
                    .call_method(
                        &locale,
                        jni_str!("toLanguageTag"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?
                    .l()?;
                let tag = env.cast_local::<JString>(tag)?;
                tags.push(tag.try_to_string(env)?);
            }
            Ok(tags)
        })
    });
    match tags {
        Some(Ok(tags)) => tags.iter().filter_map(|tag| tag.parse().ok()).collect(),
        Some(Err(error)) => {
            tracing::warn!("reading the system languages failed: {error}");
            Vec::new()
        }
        None => Vec::new(),
    }
}

/// The user's font scale (`Configuration.fontScale`), 1.0 when it cannot be
/// read. Cheap enough to poll about once a second.
pub fn font_scale() -> f32 {
    with_activity(|env, activity| {
        let resources = env
            .call_method(
                activity,
                jni_str!("getResources"),
                jni_sig!("()Landroid/content/res/Resources;"),
                &[],
            )?
            .l()?;
        let config = env
            .call_method(
                &resources,
                jni_str!("getConfiguration"),
                jni_sig!("()Landroid/content/res/Configuration;"),
                &[],
            )?
            .l()?;
        env.get_field(&config, jni_str!("fontScale"), jni_sig!("F"))?
            .f()
    })
    .and_then(Result::ok)
    .filter(|scale| scale.is_finite() && *scale > 0.0)
    .unwrap_or(1.0)
}

/// The text on the system clipboard. winit's Android backend has no system
/// clipboard (egui keeps a private one), so a copy made in another app only
/// reaches a text field through this. `None` when the clipboard is empty or
/// holds no text.
pub fn clipboard_text() -> Option<String> {
    let read = with_activity(|env, activity| {
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?
            .l()?;
        let clip = env
            .call_method(
                &manager,
                jni_str!("getPrimaryClip"),
                jni_sig!("()Landroid/content/ClipData;"),
                &[],
            )?
            .l()?;
        if clip.is_null()
            || env
                .call_method(&clip, jni_str!("getItemCount"), jni_sig!("()I"), &[])?
                .i()?
                == 0
        {
            return Ok(None);
        }
        let item = env
            .call_method(
                &clip,
                jni_str!("getItemAt"),
                jni_sig!("(I)Landroid/content/ClipData$Item;"),
                &[JValue::Int(0)],
            )?
            .l()?;
        let text = env
            .call_method(
                &item,
                jni_str!("coerceToText"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/CharSequence;"),
                &[JValue::Object(activity)],
            )?
            .l()?;
        if text.is_null() {
            return Ok(None);
        }
        let text = env
            .call_method(
                &text,
                jni_str!("toString"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        let text = env.cast_local::<JString>(text)?;
        Ok(Some(text.try_to_string(env)?))
    })?;
    match read {
        Ok(text) => text.filter(|t| !t.is_empty()),
        Err(error) => {
            tracing::warn!("reading the clipboard failed: {error}");
            None
        }
    }
}

/// Puts `text` on the system clipboard, so a copy made in Aulos can be pasted
/// into other apps.
pub fn set_clipboard_text(text: &str) {
    let result = with_activity(|env, activity| {
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?
            .l()?;
        let label = env.new_string("Aulos")?;
        let body = env.new_string(text)?;
        let clip = env
            .call_static_method(
                jni_str!("android/content/ClipData"),
                jni_str!("newPlainText"),
                jni_sig!(
                    "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"
                ),
                &[JValue::Object(&label), JValue::Object(&body)],
            )?
            .l()?;
        env.call_method(
            &manager,
            jni_str!("setPrimaryClip"),
            jni_sig!("(Landroid/content/ClipData;)V"),
            &[JValue::Object(&clip)],
        )?;
        Ok(())
    });
    if let Some(Err(error)) = result {
        tracing::warn!("writing the clipboard failed: {error}");
    }
}

/// What the two clipboards last agreed on: gpui-ce's Android backend keeps a private clipboard
/// (no system access), so Aulos copies the system's text in when it comes to the foreground and
/// its own text out when it leaves, and only what changed on that side.
static CLIPBOARD_SEEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Mirrors the clipboards on a change of `active` (the window coming to or leaving the
/// foreground). Android lets an app read the clipboard only once it has input focus, which
/// follows the resume a little later, so the system's text is also looked at again shortly after.
pub fn sync_clipboard(active: bool, cx: &mut gpui::App) {
    if active {
        clipboard_in(cx);
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            cx.update(clipboard_in);
        })
        .detach();
    } else if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
        let mut seen = CLIPBOARD_SEEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.as_deref() != Some(&text) {
            set_clipboard_text(&text);
            *seen = Some(text);
        }
    }
}

/// Copies a new system clipboard text into gpui-ce's clipboard.
fn clipboard_in(cx: &mut gpui::App) {
    let Some(text) = clipboard_text() else { return };
    let mut seen = CLIPBOARD_SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if seen.as_deref() != Some(&text) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
        *seen = Some(text);
    }
}

/// Colors the system bars after the theme: the status bar like the page, the navigation bar like
/// the tab bar or now bar above it, and their icons dark on a light theme and light on a dark one.
/// Cheap to call every frame: only a change reaches the system.
pub fn sync_chrome(pal: &crate::theme::Palette) {
    use std::sync::Mutex;

    static LAST: Mutex<Option<(u32, u32, bool)>> = Mutex::new(None);

    let hex = |c: gpui::Rgba| {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        byte(c.red) << 16 | byte(c.green) << 8 | byte(c.blue)
    };
    let style = (hex(pal.bg), hex(pal.bg_bar), pal.dark);
    {
        let mut last = LAST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *last == Some(style) {
            return;
        }
        *last = Some(style);
    }
    gpui_mobile::set_system_chrome(&gpui_mobile::SystemChromeStyle {
        status_bar_color: Some(style.0),
        status_bar_style: if pal.dark {
            gpui_mobile::StatusBarContentStyle::Light
        } else {
            gpui_mobile::StatusBarContentStyle::Dark
        },
        navigation_bar_color: Some(style.1),
    });
    let light = !pal.dark;
    let result = with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("aulosLightNavigationBar"),
            jni_sig!("(Z)V"),
            &[JValue::Bool(light)],
        )?;
        Ok(())
    });
    if let Some(Err(error)) = result {
        tracing::warn!("navigation bar icons: {error}");
    }
}

/// Opens `url` in the user's browser with an `ACTION_VIEW` intent.
pub fn open_url(url: &str) -> Result<(), String> {
    let result = with_activity(|env, activity| {
        let action = env.new_string("android.intent.action.VIEW")?;
        let uri_text = env.new_string(url)?;
        let uri = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&uri_text)],
            )?
            .l()?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(
            activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })
    .ok_or("Could not open the browser: no activity")?;
    result.map_err(|e| format!("Could not open the browser: {e}"))
}

/// Unpacks the MilkDrop presets bundled in the APK (`assets/presets`, the
/// files of `aulos-core/assets/presets`) into the user preset folder, where
/// the visualizer scans. A file is rewritten only when it is missing or its
/// size differs, so a launch costs a directory listing once everything is in
/// place, and presets the user added next to them are never touched. Failures
/// are logged: the visualizer then just has fewer presets.
fn install_presets(android: &AndroidApp) {
    let Some(dest) = aulos_core::visualizer::presets::user_preset_dir() else {
        return;
    };
    let assets = android.asset_manager();
    let Some(names) = assets.open_dir(c"presets") else {
        tracing::warn!("the APK has no bundled presets");
        return;
    };
    if let Err(error) = std::fs::create_dir_all(&dest) {
        tracing::warn!("preset folder {}: {error}", dest.display());
        return;
    }
    for name in names {
        let Ok(file) = name.to_str() else { continue };
        let target = dest.join(file);
        let Ok(path) = std::ffi::CString::new(format!("presets/{file}")) else {
            continue;
        };
        let Some(mut asset) = assets.open(&path) else {
            continue;
        };
        let Ok(bytes) = asset.buffer() else { continue };
        let current = std::fs::metadata(&target).map(|m| m.len()).ok();
        if current == Some(bytes.len() as u64) {
            continue;
        }
        if let Err(error) = std::fs::write(&target, bytes) {
            tracing::warn!("preset {}: {error}", target.display());
        }
    }
}

/// Starts the app inside the activity: private directories, logcat, a tokio runtime, then gpui-ce
/// on the activity's window. `gpui_mobile` owns the event loop (lifecycle, input, the surface) and
/// returns when the activity is destroyed.
#[unsafe(no_mangle)]
fn android_main(android: AndroidApp) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    let base = android.internal_data_path();
    if let Some(base) = &base {
        aulos_core::paths::set_android_base(base.clone());
        let _ = BASE.set(base.clone());
    }
    if let Ok(logcat) = tracing_android::layer("Aulos") {
        tracing_subscriber::registry()
            .with(tracing_subscriber::EnvFilter::new(
                "info,wgpu=warn,naga=warn",
            ))
            .with(logcat)
            .try_init()
            // A relaunch reuses the process, whose subscriber is already set.
            .ok();
    }
    if let Err(error) = set_host(&android) {
        // Nothing can reach the activity (permissions, pickers, the media session): the app
        // still runs, so say so in the log instead of stopping.
        tracing::error!("cannot reach the activity: {error}");
    }
    let audio_granted = request_audio_permission();
    aulos_core::desktop::browser::set_url_opener(open_url);
    storage::install();
    install_presets(&android);
    aulos_core::i18n::set_system_languages(system_languages);
    aulos_core::i18n::init_from_system();
    aulos_core::online::transport::install();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    {
        let _guard = runtime.enter();
        let spawner = aulos_core::task::Spawner::new(runtime.handle().clone());
        gpui_mobile::android::jni::run_native_activity(android, move |cx: &mut gpui::App| {
            use gpui::AppContext as _;
            crate::app::setup(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let window = cx
                .open_window(gpui::WindowOptions::default(), |window, cx| {
                    crate::shell::new_root(spawner, window, cx)
                })
                .expect("open window");
            // The activity can go away without the app's own quit path: write the settings
            // (the debounced writer thread would not be waited for) before the process ends.
            cx.on_app_quit(move |cx| {
                let flushed = window.update_app(cx, |app, _, _| {
                    app.session.save_queue_now();
                    app.session.config.flush();
                });
                async move {
                    drop(flushed);
                }
            })
            .detach();
            if !audio_granted {
                rescan_when_audio_granted(window, cx);
            }
            cx.activate(true);
        });
    }
    // The activity is gone: the notification and the foreground service must
    // not outlive it (nothing would be left to drive playback).
    media::shutdown();
    // Dropping the runtime would wait for running scan/convert/tag jobs.
    runtime.shutdown_timeout(std::time::Duration::from_millis(500));
    // The activity is dead from here on; calls that are still running keep their own reference.
    *HOST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}
