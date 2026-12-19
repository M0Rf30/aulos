//! The smart-playlist rule editor.

use super::*;

// ---------------------------------------------------------------------------
// The smart-playlist rules editor
// ---------------------------------------------------------------------------

/// What a smart playlist's rows are "picked" by: random first, then every other order field
/// ascending and descending.
pub(super) fn order_choices() -> Vec<(OrderField, bool)> {
    let mut choices = vec![(OrderField::Random, false)];
    for field in OrderField::ALL {
        if field != OrderField::Random {
            choices.push((field, false));
            choices.push((field, true));
        }
    }
    choices
}

/// The text of an [`order_choices`] entry after "picked": "at random", "by title, ascending".
pub(super) fn order_label((field, desc): (OrderField, bool)) -> String {
    if field == OrderField::Random {
        return aulos_core::fl!("playlists-order-random");
    }
    let field = field.label().to_lowercase();
    if desc {
        aulos_core::fl!("playlists-order-desc", field = field)
    } else {
        aulos_core::fl!("playlists-order-asc", field = field)
    }
}

/// Runs `f` on the open editor.
pub(super) fn edit(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    f: impl FnOnce(&mut EditorState),
) {
    if let Some(ed) = app.session.playlists.smart_playlist_editor.as_mut() {
        f(ed);
    }
    cx.notify();
}

pub(super) fn editor_card(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let (Some(ed), Some(fields)) = (
        app.session.playlists.smart_playlist_editor.as_ref(),
        app.views.playlists.fields.as_ref(),
    ) else {
        return div().into_any_element();
    };
    let this = cx.entity();
    let label = |text: String, color| {
        div()
            .flex_none()
            .text_size(dp(13.0))
            .text_color(color)
            .child(text)
    };

    let name_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(label(aulos_core::fl!("playlists-editor-name"), pal.text_2))
        .child(
            div().w(dp(280.0)).child(
                TextField::new(&fields.name.field)
                    .placeholder(aulos_core::fl!("playlists-name-placeholder")),
            ),
        );

    let mode = Dropdown::new(
        "match-mode",
        [
            aulos_core::fl!("playlists-editor-match-all"),
            aulos_core::fl!("playlists-editor-match-any"),
        ],
        usize::from(ed.playlist.match_mode == MatchMode::Any),
        this.clone(),
        |app, n, _, cx| edit(app, cx, |ed| ed.set_match_mode(n)),
    );
    let match_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(label(aulos_core::fl!("playlists-editor-match"), pal.text))
        .child(mode)
        .child(label(
            aulos_core::fl!("playlists-editor-of-rules"),
            pal.text,
        ));

    let mut rules = div().flex().flex_col().gap(dp(10.0));
    for (i, rule) in ed.playlist.rules.iter().enumerate() {
        let (field, op) = (rule.field, rule.op);
        let field_i = RuleField::ALL.iter().position(|f| *f == field).unwrap_or(0);
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(8.0))
            .child(Dropdown::new(
                ("rule-field", i),
                RuleField::ALL.iter().map(|f| f.label()),
                field_i,
                this.clone(),
                move |app, n, _, cx| edit(app, cx, |ed| ed.set_rule_field(i, n)),
            ));
        if field.is_choice() {
            // Only `is` / `is not` apply to a fixed set of choices.
            let ops = [RuleOp::Is, RuleOp::IsNot];
            let op_i = ops.iter().position(|o| *o == op).unwrap_or(0);
            row = row.child(Dropdown::new(
                ("rule-op", i),
                ops.iter().map(|o| o.label()),
                op_i,
                this.clone(),
                move |app, n, _, cx| {
                    if let Some(all) = RuleOp::ALL.iter().position(|o| *o == ops[n]) {
                        edit(app, cx, |ed| ed.set_rule_op(i, all));
                    }
                },
            ));
            let tier = QualityTier::from_code(rule.value.trim());
            let current = tier
                .and_then(|t| QualityTier::ALL.iter().position(|a| *a == t))
                .unwrap_or(0);
            row = row
                .child(Dropdown::new(
                    ("rule-value", i),
                    QualityTier::ALL.iter().map(|t| t.label()),
                    current,
                    this.clone(),
                    move |app, n, _, cx| {
                        edit(app, cx, |ed| {
                            ed.set_rule_value(i, QualityTier::ALL[n].code().to_owned());
                        });
                    },
                ))
                .child(div().flex_1());
        } else {
            let op_i = RuleOp::ALL.iter().position(|o| *o == op).unwrap_or(0);
            row = row.child(Dropdown::new(
                ("rule-op", i),
                RuleOp::ALL.iter().map(|o| o.label()),
                op_i,
                this.clone(),
                move |app, n, _, cx| edit(app, cx, |ed| ed.set_rule_op(i, n)),
            ));
            let value = &fields.rules[i].value.field;
            if op == RuleOp::Between {
                row = row
                    .child(div().flex_1().min_w_0().child(
                        TextField::new(value).placeholder(aulos_core::fl!("playlists-editor-from")),
                    ))
                    .child(label(aulos_core::fl!("playlists-editor-and"), pal.text_2))
                    .child(
                        div().flex_1().min_w_0().child(
                            TextField::new(&fields.rules[i].value2.field)
                                .placeholder(aulos_core::fl!("playlists-editor-to")),
                        ),
                    );
            } else {
                row = row.child(
                    div().flex_1().min_w_0().child(
                        TextField::new(value)
                            .placeholder(aulos_core::fl!("smart-playlist-value-placeholder")),
                    ),
                );
            }
        }
        let remove_this = this.clone();
        row = row.child(
            IconButton::new(("rule-remove", i), Icon::MinusCircle, pal.text_3, pal.hover)
                .size(28.0, 16.0)
                .tip(aulos_core::fl!("remove-rule-tooltip"))
                .on_click(move |_, _, cx| {
                    remove_this.update(cx, |app, cx| {
                        if let Some(f) = app.views.playlists.fields.as_mut()
                            && i < f.rules.len()
                        {
                            f.rules.remove(i);
                        }
                        edit(app, cx, |ed| ed.remove_rule(i));
                    });
                }),
        );
        rules = rules.child(row);
    }

    let add = Pill::new("add-rule", aulos_core::fl!("add-rule"), PillKind::Ghost)
        .icon(Icon::Plus)
        .height(30.0)
        .on_click(cx.listener(|app, _, _, cx| edit(app, cx, EditorState::add_rule)));

    let limit_on = ed.limit_enabled;
    let limit_field = div()
        .relative()
        .flex_none()
        .w(dp(56.0))
        .opacity(if limit_on { 1.0 } else { 0.4 })
        .child(TextField::new(&fields.limit.field).placeholder("50"))
        .children((!limit_on).then(|| div().absolute().size_full().occlude()));
    let orders = order_choices();
    let current = orders
        .iter()
        .position(|(f, desc)| {
            *f == ed.playlist.order_by
                && (*f == OrderField::Random || *desc == ed.playlist.order_desc)
        })
        .unwrap_or(0);
    let picked = {
        let orders = orders.clone();
        let labels: Vec<String> = orders.iter().map(|o| order_label(*o)).collect();
        Dropdown::new(
            "order-pick",
            labels,
            current,
            this.clone(),
            move |app, n, _, cx| {
                let (field, desc) = orders[n];
                edit(app, cx, |ed| {
                    if let Some(i) = OrderField::ALL.iter().position(|f| *f == field) {
                        ed.set_order_by(i);
                    }
                    ed.set_order_desc(desc);
                });
            },
        )
    };
    let limit_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(8.0))
        .child(Toggle::new("limit-toggle", limit_on).on_change({
            let this = this.clone();
            move |on, _, cx| {
                this.update(cx, |app, cx| edit(app, cx, |ed| ed.set_limit_enabled(on)));
            }
        }))
        .child(label(aulos_core::fl!("smart-playlist-limit"), pal.text))
        .child(limit_field)
        .child(label(aulos_core::fl!("playlists-editor-songs"), pal.text))
        .child(label(aulos_core::fl!("playlists-editor-picked"), pal.text))
        .child(picked);

    // "N songs match", or what is wrong with the rules.
    let rule_error = !ed.playlist.rule_errors().is_empty();
    let status = div().flex().flex_row().items_center().gap(dp(4.0));
    let status = match (ed.match_count, ed.errors.first()) {
        (_, Some(err)) if rule_error => status.child(
            div()
                .text_size(dp(12.5))
                .text_color(pal.danger)
                .child(err.clone()),
        ),
        (Some(n), err) => {
            let tail = aulos_core::fl!(
                "playlists-editor-matches-tail",
                count = i64::try_from(n).unwrap_or(i64::MAX)
            );
            status
                .child(
                    div()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(n.to_string()),
                )
                .child(label(tail, pal.text_2))
                .children(err.map(|err| {
                    div()
                        .ml(dp(8.0))
                        .text_size(dp(12.5))
                        .text_color(pal.danger)
                        .child(err.clone())
                }))
        }
        (None, err) => {
            let (text, color) = match err {
                Some(err) => (err.clone(), pal.danger),
                None => (aulos_core::fl!("playlists-editor-counting"), pal.text_3),
            };
            status.child(div().text_size(dp(12.5)).text_color(color).child(text))
        }
    };
    let valid = ed.errors.is_empty();
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(div().flex_1().min_w_0().child(status))
        .child(
            Pill::new(
                "editor-cancel",
                aulos_core::fl!("playlists-cancel"),
                PillKind::Ghost,
            )
            .height(30.0)
            .on_click(cx.listener(|app, _, _, cx| {
                app.session.playlists.cancel_smart_editor();
                cx.notify();
            })),
        )
        .child(
            Pill::new(
                "editor-save",
                aulos_core::fl!("playlists-editor-save"),
                PillKind::Primary,
            )
            .height(30.0)
            .enabled(valid)
            .on_click(cx.listener(|app, _, _, cx| save_rules(app, cx))),
        );

    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .p(dp(16.0))
        .rounded(dp(12.0))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .child(name_row)
        .child(match_row)
        .child(rules)
        .child(div().flex().child(add))
        .child(div().h(dp(1.0)).bg(pal.stroke))
        .child(limit_row)
        .child(footer)
        .into_any_element()
}
