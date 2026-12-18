mod admin;
mod checkout;
mod content;
mod epay;
mod gallery;
mod shop;
mod storage;
use shop::Shop;
mod catalog;
mod db;
mod guard;
mod mail;
mod orders;
mod security;
mod seo;
#[cfg(test)]
mod tests;
use askama::Template;
use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
    routing::get,
};
use catalog::{CategoryShortcut, SHORTCUTS};
use db::{App, Product};
use tower_http::services::ServeDir;

#[tokio::main]
async fn main() -> Result<(), db::Error> {
    let app = db::connect().await?;
    let address = if std::env::var("XS_CONTAINER").as_deref() == Ok("1") {
        if !app.origin.starts_with("https://") || app.demo {
            return Err("Container service requires a non-demo HTTPS origin".into());
        }
        "0.0.0.0:3080"
    } else {
        "127.0.0.1:3080"
    };
    let server = tokio::net::TcpListener::bind(address).await?;
    println!("XS CARD  http://{}  |  /admin", server.local_addr()?);
    checkout::start(app.clone());
    epay::start(app.clone());
    mail::start(app.clone());
    axum::serve(
        server,
        router(app).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
fn router(app: App) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/categories/{key}", get(category))
        .route(
            "/category-icons/{slug}/{revision}",
            get(content::category_icon),
        )
        .route("/products/{slug}", get(product))
        .route("/product-images/{revision}", get(gallery::photo))
        .route("/product-images/{revision}/thumb", get(gallery::thumb))
        .route("/guides", get(admin::guides::index))
        .route("/guides/{slug}", get(admin::guides::read))
        .route("/banners/{id}/{revision}", get(admin::design::photo))
        .route("/help", get(help))
        .route("/covers/{slug}/{revision}", get(content::cover))
        .route("/sitemap.xml", get(seo::sitemap))
        .route("/robots.txt", get(seo::robots))
        .merge(orders::routes(app.clone()))
        .merge(epay::routes())
        .merge(admin::routes(app.clone()))
        .nest_service("/static", ServeDir::new("static"))
        .with_state(app)
}
fn page(template: impl Template) -> Response {
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "页面暂时无法加载").into_response(),
    }
}
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .find_map(|(k, v)| {
            (k == name && v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| v.to_owned())
        })
}
// Require a local host and an exact browser origin for private forms, including uploads.
async fn check_origin(req: axum::extract::Request, next: Next) -> Web {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !matches!(host, "localhost:3080" | "127.0.0.1:3080") {
        return Err(FORBIDDEN);
    }
    if req.method() == Method::POST
        && req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            != Some(&format!("http://{host}"))
    {
        return Err(FORBIDDEN);
    }
    Ok(next.run(req).await)
}
async fn private(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "same-origin".parse().unwrap());
    headers.insert("x-robots-tag", "noindex, nofollow".parse().unwrap());
    headers.insert("x-content-type-options", "nosniff".parse().unwrap());
    headers.insert("x-frame-options", "DENY".parse().unwrap());
    response
}
#[derive(Debug)]
struct Problem(StatusCode, &'static str);
type Web<T = Response> = Result<T, Problem>;
const MISSING: Problem = Problem(StatusCode::NOT_FOUND, "内容不存在或已下架");
const FORBIDDEN: Problem = Problem(StatusCode::FORBIDDEN, "请求已失效，请刷新页面并重试");
fn invalid(message: &'static str) -> Problem {
    Problem(StatusCode::BAD_REQUEST, message)
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}
impl From<sqlx::Error> for Problem {
    fn from(err: sqlx::Error) -> Self {
        if matches!(err, sqlx::Error::RowNotFound) {
            return MISSING;
        }
        if err
            .as_database_error()
            .is_some_and(|db| db.is_unique_violation())
        {
            return invalid("标识已存在，请更换后重试");
        }
        eprintln!(
            "Database error: {}",
            err.as_database_error()
                .map(|d| d.message())
                .unwrap_or("operation failed")
        );
        Self(StatusCode::INTERNAL_SERVER_ERROR, "数据库暂时不可用")
    }
}
struct Section {
    slug: String,
    name: String,
    icon_url: Option<String>,
    summary: String,
    items: Vec<Product>,
}
#[derive(Template)]
#[template(path = "home.html")]
struct Home {
    slides: Vec<admin::design::Block>,
    picks: Vec<Product>,
    shop: Shop,
    sections: Vec<Section>,
    shortcuts: Vec<CategoryShortcut>,
}
async fn home(State(app): State<App>) -> Web {
    let products = app.products(false).await?;
    let groups = app.groups().await?;
    let shortcuts = app.shortcuts(&groups).await?;
    let sections = groups
        .into_iter()
        .filter_map(|c| {
            let items: Vec<_> = products
                .iter()
                .filter(|item| item.category == c.slug)
                .cloned()
                .collect();
            (!items.is_empty()).then_some(Section {
                slug: c.slug,
                name: c.name,
                icon_url: c.icon_url,
                summary: c.summary,
                items,
            })
        })
        .collect();
    let picks = admin::design::live(&app, "pick")
        .await?
        .iter()
        .filter_map(|row| {
            products
                .iter()
                .find(|p| row.destination.strip_prefix("/products/") == Some(&p.slug))
                .cloned()
        })
        .collect();
    Ok(page(Home {
        slides: admin::design::live(&app, "slide").await?,
        picks,
        shop: app.shop().await?,
        sections,
        shortcuts: shortcuts.into_iter().filter(|link| link.enabled).collect(),
    }))
}
#[derive(Template)]
#[template(path = "category.html")]
struct Category {
    shop: Shop,
    name: String,
    icon_url: Option<String>,
    items: Vec<Product>,
    shortcuts: Vec<CategoryShortcut>,
}
async fn category(State(app): State<App>, Path(key): Path<String>) -> Web {
    let shortcuts = app.shortcuts(&app.groups().await?).await?;
    let group = shortcuts.iter().find(|c| c.target == key).ok_or(MISSING)?;
    let items = app
        .products(false)
        .await?
        .into_iter()
        .filter(|p| match catalog::collection(&key) {
            Some(coll) => coll.contains(&p.slug.as_str()),
            None => p.category == key,
        })
        .collect();
    Ok(page(Category {
        shop: app.shop().await?,
        name: group.category.clone(),
        icon_url: group.icon_url.clone(),
        items,
        shortcuts: shortcuts.into_iter().filter(|link| link.enabled).collect(),
    }))
}
#[derive(Template)]
#[template(path = "product.html")]
struct Details {
    images: Vec<gallery::Image>,
    related: Vec<admin::guides::Guide>,
    coupon: String,
    coupon_error: &'static str,
    canonical: String,
    structured: String,
    rich: String,
    shop: Shop,
    item: Product,
}
async fn product(State(app): State<App>, Path(slug): Path<String>) -> Web {
    product_page(&app, &slug, String::new(), "").await
}
async fn product_page(app: &App, slug: &str, coupon: String, coupon_error: &'static str) -> Web {
    let shop = app.shop().await?;
    let item = app
        .product(slug)
        .await?
        .filter(|p| p.published)
        .ok_or(MISSING)?;
    let images = gallery::list(app, slug).await?;
    let rich = content::markdown(&item.rich_text, |number| {
        images
            .iter()
            .find(|img| img.number == number)
            .map(|img| format!("/product-images/{}", img.revision))
    });
    Ok(page(Details {
        images,
        related: admin::guides::related(app, slug).await?,
        coupon,
        coupon_error,
        canonical: format!("{}/products/{slug}", app.origin),
        structured: content::structured(&item, &app.origin, item.ready() && shop.mode != "off"),
        rich,
        shop,
        item,
    }))
}
#[derive(Template)]
#[template(path = "help.html")]
struct Help {
    email_enabled: bool,
    shop: Shop,
}
async fn help(State(app): State<App>) -> Web {
    Ok(page(Help {
        email_enabled: app.mail.enabled(),
        shop: app.shop().await?,
    }))
}
