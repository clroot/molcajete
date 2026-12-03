//! Embedded web UI bundle (`--features embed-web`).
//!
//! Used by standalone native and container builds so `molcajete-gateway` can
//! serve the React/wasm client without an external `web/dist` directory.

use axum::body::Body;
use axum::http::{Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct Assets;

/// Serves an asset from the embedded `web/dist` bundle.
pub async fn serve(method: Method, uri: Uri) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let raw = uri.path().trim_start_matches('/');
    if raw.split('/').any(|seg| seg == "..") {
        return StatusCode::NOT_FOUND.into_response();
    }

    let (lookup, asset) = if raw.is_empty() || raw.ends_with('/') {
        let candidate = format!("{raw}index.html");
        let asset = Assets::get(&candidate);
        (candidate, asset)
    } else if let Some(asset) = Assets::get(raw) {
        (raw.to_owned(), Some(asset))
    } else {
        let candidate = format!("{raw}/index.html");
        let asset = Assets::get(&candidate);
        (candidate, asset)
    };

    let Some(asset) = asset else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let mime = match lookup.rsplit('.').next() {
        Some("wasm") => "application/wasm".to_owned(),
        Some("webmanifest") => "application/manifest+json".to_owned(),
        _ => mime_guess::from_path(&lookup)
            .first_or_octet_stream()
            .essence_str()
            .to_owned(),
    };

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(asset.data)
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn serves_index_wasm_manifest_and_head() {
        let res = serve(Method::GET, "/".parse().unwrap()).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            res.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );

        let head = serve(Method::HEAD, "/".parse().unwrap()).await;
        assert_eq!(head.status(), StatusCode::OK);
        assert!(to_bytes(head.into_body(), 1024).await.unwrap().is_empty());

        let wasm = serve(
            Method::GET,
            "/pkg/molcajete_client_bg.wasm".parse().unwrap(),
        )
        .await;
        assert_eq!(wasm.status(), StatusCode::OK);
        assert_eq!(wasm.headers()[header::CONTENT_TYPE], "application/wasm");

        let manifest = serve(Method::GET, "/manifest.webmanifest".parse().unwrap()).await;
        assert_eq!(manifest.status(), StatusCode::OK);
        assert_eq!(
            manifest.headers()[header::CONTENT_TYPE],
            "application/manifest+json"
        );

        let missing = serve(Method::GET, "/does-not-exist".parse().unwrap()).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let traversal = serve(Method::GET, "/../Cargo.toml".parse().unwrap()).await;
        assert_eq!(traversal.status(), StatusCode::NOT_FOUND);
    }
}
