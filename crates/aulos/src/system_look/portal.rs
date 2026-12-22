//! Reads the Settings portal and follows its `SettingChanged` signal.

use ashpd::desktop::settings::Settings;
use ashpd::zbus::Variant;
use aulos_core::task::Spawner;
use futures::StreamExt;
use futures::channel::mpsc::UnboundedSender;
use gpui::Rgba;

use super::{SystemLook, SystemPalette};
use crate::app::Incoming;

const APPEARANCE: &str = "org.freedesktop.appearance";
const INTERFACE: &str = "org.gnome.desktop.interface";
const PALETTE: &str = "io.github.m0rf30.Palette";

/// Starts following the portal; every change comes back as an [`Incoming::Look`] holding the
/// whole look. Without a portal (or with smoke runs) it does nothing.
pub fn start(spawner: &Spawner, tx: UnboundedSender<Incoming>) {
    if std::env::var_os("AULOS_SMOKE").is_some() {
        return;
    }
    spawner.spawn(async move {
        if let Err(error) = follow(tx).await {
            log::debug!("not following the desktop's look: {error}");
        }
    });
}

async fn follow(tx: UnboundedSender<Incoming>) -> ashpd::Result<()> {
    let settings = Settings::new().await?;
    // Subscribed before the read so no change slips between the two.
    let mut changes = settings.receive_setting_changed().await?;
    let mut look = SystemLook::default();
    for (namespace, keys) in settings.read_all(&[APPEARANCE, INTERFACE, PALETTE]).await? {
        for (key, value) in &keys {
            apply(&mut look, &namespace, key, value);
        }
    }
    if tx.unbounded_send(Incoming::Look(look.clone())).is_err() {
        return Ok(());
    }
    while let Some(change) = changes.next().await {
        if apply(&mut look, change.namespace(), change.key(), change.value())
            && tx.unbounded_send(Incoming::Look(look.clone())).is_err()
        {
            break;
        }
    }
    Ok(())
}

/// Takes one setting into `look`; whether it changed anything.
fn apply(look: &mut SystemLook, namespace: &str, key: &str, value: &Variant<'_>) -> bool {
    let before = look.clone();
    match (namespace, key) {
        (APPEARANCE, "accent-color") => look.accent = accent_color(value),
        (INTERFACE, "text-scaling-factor") => look.text_scale = text_scale(value),
        (INTERFACE, "font-name") => look.ui_font = font_family(value),
        (INTERFACE, "monospace-font-name") => look.mono_font = font_family(value),
        (PALETTE, key) => {
            let palette = look.palette.get_or_insert_default();
            let color = hex_color(value);
            match key {
                "bg" => palette.bg = color,
                "fg" => palette.fg = color,
                "panel" => palette.panel = color,
                "surface" => palette.surface = color,
                "surface-raised" => palette.surface_raised = color,
                "titlebar" => palette.titlebar = color,
                "border" => palette.border = color,
                "accent" => palette.accent = color,
                "accent-fg" => palette.accent_fg = color,
                "success" => palette.success = color,
                "warning" => palette.warning = color,
                "error" => palette.error = color,
                _ => {}
            }
            if *palette == SystemPalette::default() {
                look.palette = None;
            }
        }
        _ => {}
    }
    *look != before
}

/// The value inside any number of variant wrappers.
fn inner<'a, 'b>(value: &'a Variant<'b>) -> &'a Variant<'b> {
    match value {
        Variant::Variant(inner) => self::inner(inner),
        other => other,
    }
}

fn string(value: &Variant<'_>) -> Option<String> {
    match inner(value) {
        Variant::Str(s) => Some(s.as_str().to_owned()),
        _ => None,
    }
}

/// `(ddd)`, each component in 0..=1; anything else (the spec's out-of-range "no accent") is none.
fn accent_color(value: &Variant<'_>) -> Option<Rgba> {
    let Variant::Structure(fields) = inner(value) else {
        return None;
    };
    let [r, g, b] = fields.fields() else {
        return None;
    };
    let channel = |v: &Variant<'_>| match inner(v) {
        Variant::F64(c) if (0.0..=1.0).contains(c) => Some(*c as f32),
        _ => None,
    };
    Some(Rgba::new(channel(r)?, channel(g)?, channel(b)?, 1.0))
}

/// A sane text scale; 1.0 when the value is not one.
fn text_scale(value: &Variant<'_>) -> f32 {
    match inner(value) {
        Variant::F64(scale) if scale.is_finite() && *scale > 0.0 => (*scale as f32).clamp(0.5, 3.0),
        _ => 1.0,
    }
}

fn font_family(value: &Variant<'_>) -> Option<String> {
    string(value).and_then(|name| family_of(&name))
}

fn hex_color(value: &Variant<'_>) -> Option<Rgba> {
    parse_hex(&string(value)?)
}

/// `Inter Variable 11` is the family `Inter Variable`: GNOME font names end in a size.
fn family_of(name: &str) -> Option<String> {
    let name = name.trim();
    let family = match name.rsplit_once(char::is_whitespace) {
        Some((family, size)) if size.parse::<f32>().is_ok() => family,
        _ => name,
    };
    let family = family.trim();
    (!family.is_empty()).then(|| family.to_owned())
}

/// `#rrggbb` or `#rrggbbaa`; the alpha is dropped.
fn parse_hex(text: &str) -> Option<Rgba> {
    let digits = text.trim().strip_prefix('#')?;
    if !matches!(digits.len(), 6 | 8) || !digits.is_ascii() {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some(Rgba::new(
        f32::from(channel(0)?) / 255.0,
        f32::from(channel(2)?) / 255.0,
        f32::from(channel(4)?) / 255.0,
        1.0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Variant<'_> {
        Variant::from(text)
    }

    #[test]
    fn hex_colours_parse_with_or_without_alpha() {
        let red = parse_hex("#ff0000").unwrap();
        assert_eq!(
            (red.color.red, red.color.green, red.color.blue),
            (1.0, 0.0, 0.0)
        );
        let translucent = parse_hex("#00ff0080").unwrap();
        assert_eq!(translucent.color.green, 1.0);
        assert_eq!(translucent.alpha, 1.0);
        for bad in [
            "ff0000",
            "#ff00",
            "#gg0000",
            "#ff00000",
            "rgba(1, 2, 3, 1)",
            "#ééé",
        ] {
            assert!(parse_hex(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn font_names_lose_their_size() {
        assert_eq!(
            family_of("Inter Variable 11").as_deref(),
            Some("Inter Variable")
        );
        assert_eq!(family_of("Cantarell 10.5").as_deref(), Some("Cantarell"));
        assert_eq!(family_of("Noto Sans").as_deref(), Some("Noto Sans"));
        assert_eq!(
            family_of("  JetBrains Mono  12 ").as_deref(),
            Some("JetBrains Mono")
        );
        assert_eq!(family_of("11"), Some("11".to_owned()));
        assert_eq!(family_of("  "), None);
    }

    #[test]
    fn settings_land_in_the_look_and_report_changes() {
        let mut look = SystemLook::default();
        assert!(apply(&mut look, PALETTE, "bg", &s("#101010")));
        assert!(!apply(&mut look, PALETTE, "bg", &s("#101010")));
        assert!(apply(&mut look, PALETTE, "accent", &s("#8899aa")));
        assert!(!apply(&mut look, PALETTE, "unknown", &s("#8899aa")));
        assert_eq!(look.accent_fill(), parse_hex("#8899aa"));
        assert!(apply(
            &mut look,
            INTERFACE,
            "text-scaling-factor",
            &Variant::from(1.25_f64)
        ));
        assert_eq!(look.text_scale, 1.25);
        assert!(apply(&mut look, INTERFACE, "font-name", &s("Inter 11")));
        assert_eq!(look.ui_font.as_deref(), Some("Inter"));
        // A key that stops parsing clears it; an emptied palette is no palette.
        assert!(apply(&mut look, PALETTE, "accent", &s("nonsense")));
        assert!(apply(&mut look, PALETTE, "bg", &s("")));
        assert_eq!(look.palette, None);
        assert_eq!(look.accent_fill(), None);
    }

    #[test]
    fn the_palette_accent_wins_over_the_appearance_accent() {
        let mut look = SystemLook::default();
        let accent = Variant::from(
            ashpd::zbus::wire::StructureBuilder::new()
                .add_field(0.0_f64)
                .add_field(0.5_f64)
                .add_field(1.0_f64)
                .build()
                .unwrap(),
        );
        assert!(apply(&mut look, APPEARANCE, "accent-color", &accent));
        let appearance = look.accent_fill().unwrap();
        assert_eq!(appearance.color.blue, 1.0);
        assert!(apply(&mut look, PALETTE, "accent", &s("#ff0000")));
        assert_eq!(look.accent_fill(), parse_hex("#ff0000"));
        // The spec's "no accent" is out of range.
        let none = Variant::from(
            ashpd::zbus::wire::StructureBuilder::new()
                .add_field(-1.0_f64)
                .add_field(-1.0_f64)
                .add_field(-1.0_f64)
                .build()
                .unwrap(),
        );
        assert!(apply(&mut look, APPEARANCE, "accent-color", &none));
        assert_eq!(look.accent, None);
    }

    #[test]
    fn absurd_text_scales_are_clamped_or_ignored() {
        assert_eq!(text_scale(&Variant::from(10.0_f64)), 3.0);
        assert_eq!(text_scale(&Variant::from(0.1_f64)), 0.5);
        assert_eq!(text_scale(&Variant::from(-2.0_f64)), 1.0);
        assert_eq!(text_scale(&Variant::from(f64::NAN)), 1.0);
        assert_eq!(text_scale(&s("big")), 1.0);
    }
}
