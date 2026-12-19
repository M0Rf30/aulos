// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Cover art of a release from the Cover Art Archive.
//!
//! The release's image index lists every image with its types and
//! thumbnails, so one request tells which front cover to fetch at the size
//! the settings ask for and which other images (back, booklet, medium…, any of
//! the archive's 18 types) are wanted next to it. A release with no front
//! cover falls back to its release group's.

use super::cancel::CancelToken;
use super::settings::CoverSettings;
use crate::fl;
use serde_json::Value;
use tagcore::http::{self, status_code};
use tagcore::image::mime_of;
use tagcore::{CoverImage, ImageType};

const CAA_BASE: &str = "https://coverartarchive.org";
/// The archive redirects to archive.org; this only guards against a broken server.
const MAX_COVER_BYTES: usize = 20 * 1024 * 1024;

/// The pictures fetched for a release.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Covers {
    pub front: Option<CoverImage>,
    /// The other wanted image types, in the archive's order.
    pub extras: Vec<CoverImage>,
}

/// One image to download.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    kind: ImageType,
    url: String,
    comment: String,
}

/// The image types the settings name; unknown names are ignored.
fn extra_kinds(settings: &CoverSettings) -> Vec<ImageType> {
    settings
        .extra_types
        .iter()
        .filter_map(|name| ImageType::from_name(name))
        .filter(|kind| *kind != ImageType::Front)
        .collect()
}

/// The URL of `image` at the size the settings ask for: the thumbnail when
/// there is one, else the original.
fn sized_url(image: &Value, settings: &CoverSettings) -> Option<String> {
    let original = image["image"].as_str();
    let thumbnail = settings.size.suffix().and_then(|px| {
        let thumbnails = &image["thumbnails"];
        thumbnails[px].as_str().or_else(|| match px {
            "250" => thumbnails["small"].as_str(),
            "500" => thumbnails["large"].as_str(),
            _ => None,
        })
    });
    thumbnail.or(original).map(str::to_owned)
}

fn types_of(image: &Value) -> Vec<ImageType> {
    image["types"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(ImageType::from_name)
        .collect()
}

/// What to download from an image index: the front cover (when `front`) and
/// the first image of each wanted extra type.
fn select(index: &Value, settings: &CoverSettings, front: bool) -> (Option<Wanted>, Vec<Wanted>) {
    let images = index["images"].as_array().map_or(&[][..], Vec::as_slice);
    let comment = |image: &Value| image["comment"].as_str().unwrap_or_default().to_owned();
    let front_image = front
        .then(|| {
            images.iter().find(|image| {
                image["front"].as_bool().unwrap_or(false)
                    || types_of(image).contains(&ImageType::Front)
            })
        })
        .flatten()
        .and_then(|image| {
            Some(Wanted {
                kind: ImageType::Front,
                url: sized_url(image, settings)?,
                comment: comment(image),
            })
        });
    let mut extras: Vec<Wanted> = Vec::new();
    for kind in extra_kinds(settings) {
        if extras.iter().any(|w| w.kind == kind) {
            continue;
        }
        let found = images
            .iter()
            .find(|image| types_of(image).contains(&kind))
            .and_then(|image| {
                Some(Wanted {
                    kind,
                    url: sized_url(image, settings)?,
                    comment: comment(image),
                })
            });
        extras.extend(found);
    }
    (front_image, extras)
}

fn index(kind: &str, id: &str) -> Result<Option<Value>, String> {
    let url = format!("{CAA_BASE}/{kind}/{}", http::encode_query(id));
    match http::get_json(&url, &[]) {
        Ok(json) => Ok(Some(json)),
        Err(e) if status_code(&e) == Some(404) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn download(
    wanted: &Wanted,
    origin: &str,
    headers: http::Headers<'_>,
) -> Result<CoverImage, String> {
    let (data, content_type) = http::get_bytes(&wanted.url, headers).map_err(|e| e.to_string())?;
    if data.len() > MAX_COVER_BYTES {
        return Err(fl!("tagger-cover-too-large"));
    }
    let mime = mime_of(&content_type, &data);
    if !mime.starts_with("image/") {
        return Err(fl!("tagger-cover-not-an-image"));
    }
    let mut image = CoverImage::new(data, mime, wanted.kind, wanted.comment.clone());
    image.is_front = wanted.kind == ImageType::Front;
    image.source = format!("{origin}: {}", wanted.url);
    Ok(image)
}

fn check(cancel: &CancelToken) -> Result<(), String> {
    if cancel.is_cancelled() {
        Err(fl!("tagger-cancelled"))
    } else {
        Ok(())
    }
}

/// Fetches the cover art `settings` ask for. The release group's front cover
/// stands in when the release has none and the settings allow it.
pub fn fetch(
    release_id: &str,
    release_group_id: Option<&str>,
    settings: &CoverSettings,
    cancel: &CancelToken,
) -> Result<Covers, String> {
    check(cancel)?;
    let (mut front, extras) = match index("release", release_id)? {
        Some(json) => select(&json, settings, true),
        None => (None, Vec::new()),
    };
    if front.is_none()
        && settings.release_group_fallback
        && let Some(group) = release_group_id
    {
        check(cancel)?;
        if let Some(json) = index("release-group", group)? {
            front = select(&json, settings, true).0;
        }
    }
    let mut covers = Covers::default();
    for (wanted, slot) in front
        .iter()
        .map(|w| (w, true))
        .chain(extras.iter().map(|w| (w, false)))
    {
        check(cancel)?;
        let image = download(wanted, "CAA", &[])?;
        if slot {
            covers.front = Some(image);
        } else {
            covers.extras.push(image);
        }
    }
    Ok(covers)
}

/// Downloads the image of a Discogs release at `url` as its front cover. A token
/// is sent along: Discogs serves its images to authenticated requests.
pub fn fetch_discogs(
    url: &str,
    token: Option<&str>,
    cancel: &CancelToken,
) -> Result<Covers, String> {
    check(cancel)?;
    let wanted = Wanted {
        kind: ImageType::Front,
        url: url.to_owned(),
        comment: String::new(),
    };
    let auth = token
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| format!("Discogs token={t}"));
    let headers: Vec<(&str, &str)> = auth
        .iter()
        .map(|auth| ("Authorization", auth.as_str()))
        .collect();
    Ok(Covers {
        front: Some(download(&wanted, "Discogs", &headers)?),
        extras: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tagger::settings::CoverSize;
    use serde_json::json;

    fn settings(size: CoverSize, extras: &[&str]) -> CoverSettings {
        CoverSettings {
            size,
            release_group_fallback: true,
            extra_types: extras.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn index_json() -> Value {
        json!({"images": [
            {"types": ["Back"], "front": false, "image": "http://x/back.jpg",
             "comment": "rear", "thumbnails": {"250": "http://x/back-250.jpg"}},
            {"types": ["Front", "Booklet"], "front": true, "image": "http://x/front.jpg",
             "comment": "", "thumbnails": {"250": "http://x/front-250.jpg",
              "500": "http://x/front-500.jpg", "1200": "http://x/front-1200.jpg"}},
            {"types": ["Medium"], "front": false, "image": "http://x/cd.png", "thumbnails": {}},
        ]})
    }

    #[test]
    fn a_cancelled_discogs_download_never_reaches_the_network() {
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(fetch_discogs("https://i.discogs.com/x", Some("t"), &cancel).is_err());
    }

    #[test]
    fn the_front_cover_comes_at_the_configured_size() {
        let wanted = |size| {
            select(&index_json(), &settings(size, &[]), true)
                .0
                .unwrap()
                .url
        };
        assert_eq!(wanted(CoverSize::Small), "http://x/front-250.jpg");
        assert_eq!(wanted(CoverSize::Medium), "http://x/front-500.jpg");
        assert_eq!(wanted(CoverSize::Large), "http://x/front-1200.jpg");
        assert_eq!(wanted(CoverSize::Original), "http://x/front.jpg");
    }

    #[test]
    fn extra_types_are_picked_by_name_and_fall_back_to_the_original() {
        let (front, extras) = select(
            &index_json(),
            &settings(
                CoverSize::Small,
                &["back", "Medium", "booklet", "spine", "nonsense"],
            ),
            true,
        );
        assert_eq!(front.unwrap().kind, ImageType::Front);
        let got: Vec<(ImageType, &str, &str)> = extras
            .iter()
            .map(|w| (w.kind, w.url.as_str(), w.comment.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (ImageType::Back, "http://x/back-250.jpg", "rear"),
                // No thumbnail of that size: the original image.
                (ImageType::Medium, "http://x/cd.png", ""),
                // The front cover doubles as a booklet page.
                (ImageType::Booklet, "http://x/front-250.jpg", ""),
            ]
        );
    }

    #[test]
    fn an_index_without_a_front_has_none() {
        let index = json!({"images": [{"types": ["Back"], "front": false, "image": "http://x/b"}]});
        assert_eq!(
            select(&index, &settings(CoverSize::Medium, &[]), true).0,
            None
        );
        assert_eq!(
            select(&json!({}), &settings(CoverSize::Medium, &[]), true).0,
            None
        );
    }
}
