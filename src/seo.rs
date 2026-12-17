use crate::{App, SHORTCUTS, Web, catalog, db};
use askama::Template;
use axum::{
    extract::State,
    http::{Uri, header},
    response::IntoResponse,
};
use std::collections::BTreeSet;

// A supplied Host or X-Forwarded-Host must never change published sitemap links.
pub fn public_origin() -> Result<String, db::Error> {
    match std::env::var("XS_PUBLIC_ORIGIN") {
        Err(std::env::VarError::NotPresent) => Ok("http://127.0.0.1:3080".into()),
        Err(err) => Err(err.into()),
        Ok(value) => validate_origin(&value)
            .ok_or("XS_PUBLIC_ORIGIN must be an HTTPS origin without a path".into()),
    }
}
pub fn validate_origin(value: &str) -> Option<String> {
    let uri = value.parse::<Uri>().ok()?;
    let authority = uri.authority()?.as_str();
    (uri.scheme_str() == Some("https")
        && !uri.host()?.is_empty()
        && uri.path() == "/"
        && uri.query().is_none()
        && !value.contains('#')
        && !authority.contains('@'))
    .then(|| format!("https://{authority}"))
}

pub async fn robots(State(app): State<App>) -> String {
    format!(
        "User-agent: *\nDisallow: /admin\nDisallow: /orders\nDisallow: /products/*/purchase\nSitemap: {}/sitemap.xml\n",
        app.origin
    )
}

#[derive(Template)]
#[template(path = "sitemap.xml")]
struct Sitemap<'a> {
    origin: &'a str,
    paths: BTreeSet<String>,
}

pub async fn sitemap(State(app): State<App>) -> Web {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT slug,category FROM products WHERE published")
            .fetch_all(&app.pool)
            .await?;
    let mut paths = BTreeSet::from(["/".to_owned(), "/help".to_owned()]);
    for (slug, group) in &rows {
        paths.insert(format!("/products/{slug}"));
        if catalog::collection(group).is_none() {
            paths.insert(format!("/categories/{group}"));
        }
    }
    for shortcut in SHORTCUTS {
        if let Some(keys) = catalog::collection(shortcut.target)
            && rows.iter().any(|(slug, _)| keys.contains(&slug.as_str()))
        {
            paths.insert(format!("/categories/{}", shortcut.target));
        }
    }
    let articles: Vec<String> = sqlx::query_scalar("SELECT slug FROM guides WHERE published")
        .fetch_all(&app.pool)
        .await?;
    if !articles.is_empty() {
        paths.insert("/guides".into());
    }
    paths.extend(articles.into_iter().map(|slug| format!("/guides/{slug}")));
    let xml = Sitemap {
        origin: &app.origin,
        paths,
    }
    .render()
    .map_err(|_| {
        crate::Problem(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "站点地图暂时不可用",
        )
    })?;
    Ok((
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

#[cfg(test)]
#[test]
fn reject_untrusted_origins() {
    assert_eq!(
        validate_origin("https://shop.example.org/").as_deref(),
        Some("https://shop.example.org")
    );
    for bad in [
        "https://user@example.com",
        "https://shop.example.org/path",
        "https://shop.example.org?bad",
        "http://example.org",
        "//foo.example.org",
    ] {
        assert!(validate_origin(bad).is_none());
    }
}
