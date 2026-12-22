// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Typed app-wide values (the theme, the system look, the edit-menu request).
//!
//! gpui-ce 0.4 deprecates `Global` in favour of entities stored under an id; this keeps one value
//! per type in that store, keyed by its `TypeId`.

use std::any::TypeId;

use gpui::{
    App,
    context::{AppContextEntity as _, AppContextGlobal as _},
};

/// The value of type `T` set with [`set_global`]; panics when none was.
#[track_caller]
pub fn global<T: 'static>(cx: &App) -> &T {
    cx.try_read_global::<T>()
        .unwrap_or_else(|| panic!("global {} not set", std::any::type_name::<T>()))
}

/// Stores `value` as the one `T`, replacing the previous one.
pub fn set_global<T: 'static>(cx: &mut App, value: T) {
    if let Some(mut slot) = cx.try_mut_global::<T>() {
        *slot = value;
        return;
    }
    let entity = cx.new(move |_| value);
    cx.insert_global_by_id(TypeId::of::<T>(), entity);
}
