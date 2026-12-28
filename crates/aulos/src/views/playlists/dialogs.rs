//! Create, rename and delete dialogs.

use super::*;

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

/// The body of the create dialog: kind, hint, name, Cancel / Create.
pub(super) fn create_dialog(
    app: &mut AulosApp,
    _window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let Some(form) = app.views.playlists.create.as_ref() else {
        return div().into_any_element();
    };
    let (smart, ready) = (form.smart, !form.input.field.text(cx).trim().is_empty());
    let this = cx.entity();
    let submit_this = this.clone();
    let hint = if smart {
        aulos_core::fl!("playlists-create-hint-smart")
    } else {
        aulos_core::fl!("playlists-create-hint-plain")
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(
            div()
                .text_size(dp(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("playlists-new")),
        )
        .child(
            Segmented::new(
                "playlists-create-kind",
                [
                    Seg::from(aulos_core::fl!("playlists-kind-playlist").as_str()),
                    Seg::from(aulos_core::fl!("playlists-kind-smart-label").as_str()),
                ],
                usize::from(smart),
            )
            .height(28.0)
            .on_change(move |kind, _, cx| {
                this.update(cx, |app, cx| {
                    if let Some(form) = app.views.playlists.create.as_mut() {
                        form.smart = kind == 1;
                    }
                    cx.notify();
                });
            }),
        )
        .child(div().text_size(dp(12.5)).text_color(pal.text_2).child(hint))
        .child(
            TextField::new(&form.input.field)
                .placeholder(aulos_core::fl!("playlists-name-placeholder"))
                .on_submit(move |window, cx| {
                    submit_this.update(cx, |app, cx| submit_create(app, window, cx));
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(dp(8.0))
                .child(
                    Pill::new(
                        "playlists-create-cancel",
                        aulos_core::fl!("playlists-cancel"),
                        PillKind::Ghost,
                    )
                    .height(32.0)
                    .on_click(cx.listener(|app, _, _, cx| app.close_dialog(cx))),
                )
                .child(
                    Pill::new(
                        "playlists-create-submit",
                        aulos_core::fl!("playlists-create"),
                        PillKind::Primary,
                    )
                    .height(32.0)
                    .enabled(ready)
                    .on_click(cx.listener(|app, _, window, cx| submit_create(app, window, cx))),
                ),
        )
        .into_any_element()
}

pub(super) fn submit_create(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) {
    let Some(form) = app.views.playlists.create.as_ref() else {
        return;
    };
    let name = form.input.field.text(cx).trim().to_owned();
    if name.is_empty() {
        return;
    }
    let smart = form.smart;
    app.close_dialog(cx);
    app.views.playlists.create = None;
    if smart {
        app.session.playlists.new_smart_playlist();
        if let Some(ed) = &mut app.session.playlists.smart_playlist_editor {
            ed.set_name(name);
        }
        cx.notify();
    } else {
        let known = named(app, false, &name);
        let effect = app.session.create_playlist(name.clone());
        app.run(effect, cx);
        app.views.playlists.select_new = Some((false, name, known, Instant::now()));
    }
}

pub(super) fn open_rename(
    app: &mut AulosApp,
    sel: &Sel,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) {
    let Sel::Plain(id) = sel else { return };
    let Some(name) = app
        .session
        .playlists
        .playlists
        .iter()
        .find(|p| p.id == *id)
        .map(|p| p.name.clone())
    else {
        return;
    };
    let id = id.clone();
    app.prompt(
        aulos_core::fl!("playlists-rename-title"),
        aulos_core::fl!("playlists-editor-name"),
        aulos_core::fl!("playlists-name-placeholder"),
        aulos_core::fl!("rename-playlist"),
        move |app, new_name, _, cx| {
            let new_name = new_name.trim().to_owned();
            if let Some(idx) = playlist_index(app, &id)
                && !new_name.is_empty()
            {
                let effect = app.session.rename_playlist(idx, new_name);
                app.run(effect, cx);
            }
        },
        window,
        cx,
    );
    if let Some(crate::overlay::Dialog::Prompt(d)) = app.overlays.dialog.as_ref() {
        d.input.set_text(&name, cx);
    }
}

pub(super) fn open_delete(
    app: &mut AulosApp,
    sel: &Sel,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) {
    let Some(name) = resolve(app, sel).map(|c| c.name().to_owned()) else {
        return;
    };
    let sel = sel.clone();
    app.confirm(
        aulos_core::fl!("playlists-delete-title", name = name.as_str()),
        aulos_core::fl!("playlists-delete-body"),
        aulos_core::fl!("delete-playlist"),
        true,
        move |app, _, cx| delete(app, &sel, cx),
        window,
        cx,
    );
}
