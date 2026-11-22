// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Images from indexed repositories: `/p/{project}/{version}/raw/{path}`.
//!
//! Repository content is hostile, and this route serves it from the
//! server's own origin. It therefore serves images only:
//!
//! * raster formats are recognised by their content (magic bytes), never
//!   by the file name, and served with that exact type;
//! * SVG (which can contain scripts) is served only for `.svg` files that
//!   look like SVG, and like every other answer of this route with
//!   `Content-Security-Policy: default-src 'none'; style-src
//!   'unsafe-inline'; sandbox`: opened directly, it runs no script and has
//!   no access to the server's origin;
//! * everything else is refused with `415`, so the route cannot be used to
//!   host HTML or scripts under the server's name.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lutshark_auth::Permission;
use lutshark_git::GitError;
use lutshark_model::RepoPath;

use super::url_encode;
use crate::{AppState, access};

/// MIME type of SVG, the only image type recognised by name.
pub(super) const SVG: &str = "image/svg+xml";

/// How long browsers may reuse an image (`latest` can move).
const MAX_AGE: &str = "private, max-age=300";

/// The image type of a file, from its content (SVG: from its name and a
/// look at the start of the text). `None` for anything that is not an
/// image this route serves.
#[must_use]
pub(super) fn image_type(path: &str, bytes: &[u8]) -> Option<&'static str> {
    let head = |n: usize| bytes.get(..n);
    if head(8) == Some(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if head(3) == Some(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if head(6) == Some(b"GIF87a") || head(6) == Some(b"GIF89a") {
        return Some("image/gif");
    }
    if head(4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    if ext.as_deref() == Some("bmp") && head(2) == Some(b"BM") {
        return Some("image/bmp");
    }
    if ext.as_deref() == Some("svg") {
        let start =
            String::from_utf8_lossy(bytes.get(..4096).unwrap_or(bytes)).to_ascii_lowercase();
        if start.contains("<svg") {
            return Some(SVG);
        }
    }
    None
}

/// Whether a file name looks like an image (for Markdown, before reading
/// the file; the raw route still checks the content).
#[must_use]
pub(crate) fn has_image_extension(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg"
        )
    })
}

/// URL of a file through the raw route.
#[must_use]
pub(super) fn raw_url(project: &str, version: &str, path: &str) -> String {
    let encoded: Vec<String> = path.split('/').map(url_encode).collect();
    format!(
        "/p/{}/{}/raw/{}",
        url_encode(project),
        url_encode(version),
        encoded.join("/")
    )
}

fn plain(status: StatusCode, text: &'static str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        text,
    )
        .into_response()
}

/// `GET /p/{project}/{version}/raw/{path}`: the image, or `415`.
pub(super) async fn raw_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, version, path)): Path<(String, String, String)>,
) -> Response {
    if let Err(d) = access(&state, &headers, Some(Permission::Browse)) {
        return super::page_denied(&state, &headers, &d);
    }
    let Some(info) = state.catalog.project(&project) else {
        return plain(StatusCode::NOT_FOUND, "no such project");
    };
    let Some(v) = info.version(&version) else {
        return plain(StatusCode::NOT_FOUND, "no such version");
    };
    let Ok(path) = RepoPath::new(path.trim_end_matches('/')) else {
        return plain(StatusCode::NOT_FOUND, "invalid path");
    };
    let p = path.clone();
    let catalog = std::sync::Arc::clone(&state.catalog);
    let read = tokio::task::spawn_blocking(move || {
        crate::submodules::read_file(&catalog, &info, &v.commit, &p)
    })
    .await;
    let bytes = match read {
        Ok(Ok(b)) => b,
        Ok(Err(GitError::NotFound(_))) => return plain(StatusCode::NOT_FOUND, "no such file"),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "raw file not readable");
            return plain(StatusCode::NOT_FOUND, "file not readable");
        }
        Err(e) => {
            tracing::error!(error = %e, "raw file task failed");
            return plain(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };
    let Some(mime) = image_type(path.as_str(), &bytes) else {
        return plain(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "only images are served raw; open the file in the source browser",
        );
    };
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(MAX_AGE));
    res
}

/// The file view of an image: the picture on a checkerboard, linking to
/// the raw file.
#[must_use]
pub(super) fn preview(project: &str, version: &str, path: &str, alt: &str) -> String {
    let url = crate::html::escape(&raw_url(project, version, path));
    format!(
        "<div class=\"card imageview\"><a href=\"{url}\"><img src=\"{url}\" alt=\"{}\"></a></div>",
        crate::html::escape(alt)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_recognised_by_content() {
        assert_eq!(
            image_type("a.txt", b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(
            image_type("x", &[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(image_type("x", b"GIF89a...."), Some("image/gif"));
        assert_eq!(image_type("x", b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type("a.bmp", b"BM...."), Some("image/bmp"));
        // A name is not enough.
        assert_eq!(image_type("logo.png", b"<html><script>x</script>"), None);
        assert_eq!(image_type("a.bmp.html", b"BM...."), None);
    }

    #[test]
    fn svg_needs_the_extension_and_an_svg_element() {
        assert_eq!(
            image_type("d.svg", b"<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>"),
            Some(SVG)
        );
        assert_eq!(image_type("d.html", b"<svg/>"), None);
        assert_eq!(image_type("d.svg", b"<html></html>"), None);
    }

    #[test]
    fn raw_urls_encode_every_segment() {
        assert_eq!(
            raw_url("p", "v1.0", "doc/my pic.png"),
            "/p/p/v1.0/raw/doc/my%20pic.png"
        );
        assert!(has_image_extension("a/B.PNG"));
        assert!(!has_image_extension("a/b.v"));
    }
}
