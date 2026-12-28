// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Android's file dialogs and writes outside the app's reach, over the Storage Access Framework.
//! The Java half is `crates/aulos/android/java/io/github/m0rf30/aulos/Storage.java`, which
//! documents how documents map to paths, what is copied to the cache and what is staged.
//!
//! A dialog is started with one quick JNI call; Java answers from a worker thread through
//! [`native_result`], which wakes the awaiting future. Neither the UI thread nor the app's event
//! thread ever blocks on the user (waiting for an activity result there would deadlock Android's
//! pause/resume handshake, see gpui_ce_mobile's `document_picker.rs`).
//!
//! Writes: [`commit_save`] finishes a [`save_file`], [`Staging`] (installed into the converter by
//! [`install`]) moves converter output into a folder the app cannot create files in by path, and
//! [`Editing`] does the same for the tag editor rewriting an existing file, or writes the edit of
//! a picker's copy back into the document it came from.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use aulos_core::convert::OutputStaging;
use aulos_core::edit_staging::{EditPlan, EditStaging};
use futures::channel::oneshot;
use jni::errors::Result as JniResult;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::strings::JNIStr;
use jni::sys::jint;
use jni::{Env, NativeMethod, jni_sig, jni_str, native_method};

use super::with_activity;
use crate::dialogs::Filter;

const CLASS: &str = "io.github.m0rf30.aulos.Storage";
/// What separates the values of a result.
const SEPARATOR: char = '\u{1f}';

/// `Storage.FILES`, `FOLDER` and `SAVE`.
const FILES: jint = 0;
const FOLDER: jint = 1;
const SAVE: jint = 2;

/// What a dialog came back with: `None` when cancelled.
type Answer = Result<Option<Vec<String>>, String>;

/// The dialogs waiting for an answer, by request id.
static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    next: 0,
    senders: None,
});

struct Waiting {
    next: jint,
    senders: Option<HashMap<jint, oneshot::Sender<Answer>>>,
}

/// `Storage.nativeResult(int, String)`, registered with `RegisterNatives`.
// jni 0.22.4's macro expands to the deprecated `Atomic::fetch_update`.
#[allow(deprecated)]
const NATIVE_RESULT: NativeMethod = native_method! {
    static fn native_result(id: jint, payload: JString),
};

/// Java's answer: a null payload is a cancelled dialog, `O` and the values a success, `E` and a
/// message a failure. Called on whatever thread Java finished the work on.
fn native_result(env: &mut Env, _class: JClass, id: jint, payload: JString) -> JniResult<()> {
    let answer: Answer = if payload.is_null() {
        Ok(None)
    } else {
        let text = payload.try_to_string(env)?;
        match text.split_at_checked(1) {
            Some(("O", values)) => Ok(Some(
                values
                    .split(SEPARATOR)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )),
            Some(("E", message)) => Err(message.to_owned()),
            _ => Err(format!("unexpected answer {text:?}")),
        }
    };
    let sender = WAITING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .senders
        .as_mut()
        .and_then(|senders| senders.remove(&id));
    if let Some(sender) = sender {
        let _ = sender.send(answer);
    }
    Ok(())
}

/// Loads `Storage` and binds its native method.
fn storage_class<'l>(env: &mut Env<'l>, activity: &JObject) -> JniResult<JClass<'l>> {
    let class = super::load_class(env, activity, CLASS)?;
    // SAFETY: `native_result` matches `Storage.nativeResult(ILjava/lang/String;)V`.
    unsafe { env.register_native_methods(&class, &[NATIVE_RESULT])? };
    Ok(class)
}

/// `Storage.<name>(activity, ...)` returning a `String` (null as `None`).
fn string_result(env: &mut Env, value: JObject) -> JniResult<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    let value = env.cast_local::<JString>(value)?;
    Ok(Some(value.try_to_string(env)?))
}

/// Opens a dialog and waits for its answer.
async fn ask(kind: jint, extensions: &[String], multiple: bool, name: &str) -> Answer {
    let (sender, receiver) = oneshot::channel();
    let id = {
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.next += 1;
        let id = waiting.next;
        waiting
            .senders
            .get_or_insert_with(HashMap::new)
            .insert(id, sender);
        id
    };
    let started = with_activity(|env, activity| {
        env.with_local_frame(16, |env| -> JniResult<()> {
            let class = storage_class(env, activity)?;
            let string_class = env.find_class(jni_str!("java/lang/String"))?;
            let empty = env.new_string("")?;
            let list = env.new_object_array(extensions.len() as jint, string_class, &empty)?;
            for (index, extension) in extensions.iter().enumerate() {
                let extension = env.new_string(extension)?;
                list.set_element(env, index, &extension)?;
            }
            let name = env.new_string(name)?;
            env.call_static_method(
                &class,
                jni_str!("start"),
                jni_sig!("(Landroid/app/Activity;II[Ljava/lang/String;ZLjava/lang/String;)V"),
                &[
                    JValue::Object(activity),
                    JValue::Int(id),
                    JValue::Int(kind),
                    JValue::Object(&list),
                    JValue::Bool(multiple),
                    JValue::Object(&name),
                ],
            )?
            .v()
        })
    });
    let failure = match started {
        Some(Ok(())) => None,
        Some(Err(error)) => Some(error.to_string()),
        None => Some(aulos_core::fl!("android-no-activity")),
    };
    if let Some(failure) = failure {
        if let Some(senders) = WAITING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .senders
            .as_mut()
        {
            senders.remove(&id);
        }
        return Err(failure);
    }
    // A dropped sender is a dialog replaced by a newer one.
    receiver.await.unwrap_or(Ok(None))
}

fn extensions(filter: Option<&Filter>) -> &[String] {
    filter.map_or(&[], |filter| &filter.extensions)
}

/// Files (one or several); `None` when cancelled. A file without a readable path comes as a copy
/// in the app's files directory.
pub async fn pick_files(
    filter: Option<&Filter>,
    multiple: bool,
) -> Result<Option<Vec<PathBuf>>, String> {
    Ok(ask(FILES, extensions(filter), multiple, "")
        .await?
        .map(|paths| paths.into_iter().map(PathBuf::from).collect()))
}

/// A folder as a filesystem path; `None` when cancelled. The grant is kept across restarts.
pub async fn pick_folder() -> Result<Option<PathBuf>, String> {
    Ok(ask(FOLDER, &[], false, "")
        .await?
        .and_then(|paths| paths.into_iter().next())
        .map(PathBuf::from))
}

/// Where to write a file named `file_name` the user chose: a staging path to write to and then
/// finish with [`commit_save`]; `None` when cancelled.
pub async fn save_file(file_name: &str) -> Result<Option<PathBuf>, String> {
    Ok(ask(SAVE, &[], false, file_name)
        .await?
        .and_then(|paths| paths.into_iter().next())
        .map(PathBuf::from))
}

/// Copies the staging file `staged` ([`save_file`]'s answer, now written) into the document the
/// user chose and deletes it. Blocking: run it off the UI thread.
pub fn commit_save(staged: &Path) -> Result<(), String> {
    call_with_paths(jni_str!("commitSave"), &[staged])
}

/// `Storage.<method>(activity, path...)`, an error message (or null) coming back.
fn call_with_paths(method: &JNIStr, paths: &[&Path]) -> Result<(), String> {
    let outcome = with_activity(|env, activity| {
        env.with_local_frame(16, |env| -> JniResult<Option<String>> {
            let class = storage_class(env, activity)?;
            let mut args = vec![JValue::Object(activity)];
            let strings = paths
                .iter()
                .map(|path| env.new_string(path.to_string_lossy()))
                .collect::<JniResult<Vec<_>>>()?;
            args.extend(strings.iter().map(|string| JValue::Object(string)));
            let signature = match paths.len() {
                1 => jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                _ => jni_sig!(
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
                ),
            };
            let result = env
                .call_static_method(&class, method, signature, &args)?
                .l()?;
            string_result(env, result)
        })
    });
    match outcome {
        Some(Ok(None)) => Ok(()),
        Some(Ok(Some(message))) => Err(message),
        Some(Err(error)) => Err(error.to_string()),
        None => Err(aulos_core::fl!("android-no-activity")),
    }
}

/// Converter output into folders the app cannot create files in by path.
struct Staging;

impl OutputStaging for Staging {
    fn stage(&self, out_dir: &Path) -> Option<PathBuf> {
        let outcome = with_activity(|env, activity| {
            env.with_local_frame(16, |env| -> JniResult<Option<String>> {
                let class = storage_class(env, activity)?;
                let dir = env.new_string(out_dir.to_string_lossy())?;
                let result = env
                    .call_static_method(
                        &class,
                        jni_str!("redirectDir"),
                        jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                        &[JValue::Object(activity), JValue::Object(&dir)],
                    )?
                    .l()?;
                string_result(env, result)
            })
        });
        match outcome {
            Some(Ok(staged)) => staged.map(PathBuf::from),
            Some(Err(error)) => {
                tracing::warn!(
                    "checking whether {} is writable failed: {error}",
                    out_dir.display()
                );
                None
            }
            None => None,
        }
    }

    fn deliver(&self, staged_dir: &Path, file: &Path) -> Result<(), String> {
        call_with_paths(jni_str!("commitFile"), &[staged_dir, file])
    }
}

/// What `Storage.editPlan` answers when the app cannot change a file (`E` plus one of these).
const NO_GRANT: &str = "no-grant";
const NO_SOURCE: &str = "no-source";

/// The tag editor rewriting files the app cannot rewrite by path.
struct Editing;

impl Editing {
    /// The user-facing reason for one of `Storage`'s refusal codes, or the message itself.
    fn reason(code: &str) -> String {
        match code {
            NO_GRANT => aulos_core::fl!("android-edit-no-grant"),
            NO_SOURCE => aulos_core::fl!("android-edit-no-source"),
            message => message.to_owned(),
        }
    }
}

impl EditStaging for Editing {
    fn plan(&self, file: &Path) -> EditPlan {
        let outcome = with_activity(|env, activity| {
            env.with_local_frame(16, |env| -> JniResult<Option<String>> {
                let class = storage_class(env, activity)?;
                let file = env.new_string(file.to_string_lossy())?;
                let result = env
                    .call_static_method(
                        &class,
                        jni_str!("editPlan"),
                        jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                        &[JValue::Object(activity), JValue::Object(&file)],
                    )?
                    .l()?;
                string_result(env, result)
            })
        });
        match outcome {
            Some(Ok(None)) => EditPlan::InPlace,
            Some(Ok(Some(answer))) => match answer.split_at_checked(1) {
                Some(("S", dir)) => EditPlan::Staged {
                    dir: PathBuf::from(dir),
                },
                Some(("E", code)) => EditPlan::Unavailable(Self::reason(code)),
                _ => EditPlan::Unavailable(format!("unexpected answer {answer:?}")),
            },
            Some(Err(error)) => EditPlan::Unavailable(error.to_string()),
            None => EditPlan::Unavailable(aulos_core::fl!("android-no-activity")),
        }
    }

    fn deliver(&self, original: &Path, staged: &Path) -> Result<(), String> {
        call_with_paths(jni_str!("commitEdit"), &[original, staged])
            .map_err(|message| Self::reason(&message))
    }
}

/// Lets the converter write into folders only a tree grant reaches, and the tag editor change
/// files the same way (or write a picked copy's tags back to its document).
pub fn install() {
    // A relaunch in the same process has installed them already.
    aulos_core::convert::set_output_staging(Staging);
    aulos_core::edit_staging::set_edit_staging(Editing);
}
