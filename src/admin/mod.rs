use crate::{
    App, FORBIDDEN, MISSING, Web, check_origin, cookie,
    db::{self, Category, Product},
    invalid, page, private,
    security::*,
};
use askama::Template;
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
mod cards;
pub(crate) mod design;
pub(crate) mod guides;
mod manage;
mod promotions;
mod reports;
mod settings;
pub(crate) mod twofactor;

pub fn routes(app: App) -> Router<App> {
    Router::new()
        .route("/admin", get(dashboard))
        .route(
            "/admin/markdown/preview",
            post(crate::content::markdown_preview),
        )
        .route(
            "/admin/product-images/{revision}",
            get(crate::gallery::preview),
        )
        .route("/admin/guides", get(guides::list))
        .route("/admin/guides/{slug}", get(guides::edit).post(guides::save))
        .route("/admin/design", get(design::list).post(design::save))
        .route("/admin/design/shortcuts", post(design::save_shortcuts))
        .route("/admin/design/{id}", post(design::action))
        .route(
            "/admin/design/{id}/photo",
            post(design::upload).layer(DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route("/admin/reports", get(reports::view))
        .route(
            "/admin/promotions",
            get(promotions::list).post(promotions::create),
        )
        .route("/admin/promotions/{id}", post(promotions::toggle))
        .route(
            "/admin/settings",
            get(settings::settings).post(settings::save),
        )
        .route("/admin/logout", post(logout))
        .route("/admin/account/totp", post(twofactor::configure))
        .route("/admin/account", get(account).post(change_password))
        .route("/admin/products", get(manage::list))
        .route(
            "/admin/products/new",
            get(manage::new_product)
                .post(manage::create)
                .layer(DefaultBodyLimit::max(crate::gallery::FORM_LIMIT)),
        )
        .route(
            "/admin/products/{slug}",
            get(manage::edit)
                .post(manage::update)
                .layer(DefaultBodyLimit::max(crate::gallery::FORM_LIMIT)),
        )
        .route("/admin/products/{slug}/publish", post(manage::publish))
        .route(
            "/admin/products/{slug}/cover",
            get(crate::content::preview)
                .post(crate::content::upload)
                .layer(DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route(
            "/admin/products/{slug}/cover/clear",
            post(crate::content::clear),
        )
        .route(
            "/admin/categories",
            get(manage::categories).post(manage::save_category),
        )
        .route("/admin/stock", get(manage::stock))
        .route(
            "/admin/stock/{slug}/cards",
            get(cards::list).post(cards::adjust),
        )
        .route(
            "/admin/stock/{slug}",
            get(manage::supply).post(manage::import),
        )
        .route(
            "/admin/stock/{slug}/file",
            post(manage::upload).layer(DefaultBodyLimit::max(crate::storage::LIMIT + 64 * 1024)),
        )
        .route("/admin/orders", get(orders))
        .route("/admin/log", get(log))
        .route_layer(middleware::from_fn_with_state(app, authorize))
        .route("/admin/login", get(login_form).post(login))
        .layer(middleware::from_fn(check_origin))
        .layer(middleware::map_response(private))
}

async fn authorize(State(app): State<App>, req: axum::extract::Request, next: Next) -> Web {
    if let Some(session) = cookie(req.headers(), "xs_admin") {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM admin_sessions WHERE digest=$1 AND expires_at>now())",
        )
        .bind(digest(&session))
        .fetch_one(&app.pool)
        .await?;
        if valid {
            return Ok(next.run(req).await);
        }
    }
    Ok(Redirect::to("/admin/login").into_response())
}
pub(super) async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    action: &str,
    subject: &str,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO audit_log(action,subject) VALUES ($1,$2)")
        .bind(action)
        .bind(subject)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
const LOGIN_COOKIE: &str = "; Path=/admin; HttpOnly; SameSite=Strict; Max-Age=28800";
fn signed_out() -> Response {
    (
        [(
            header::SET_COOKIE,
            "xs_admin=; Path=/admin; HttpOnly; SameSite=Strict; Max-Age=0",
        )],
        Redirect::to("/admin/login"),
    )
        .into_response()
}
#[derive(Template)]
#[template(path = "admin/login.html")]
struct Login {
    error: &'static str,
}
async fn login_form() -> Response {
    page(Login { error: "" })
}
#[derive(Deserialize)]
struct Credentials {
    #[serde(default)]
    code: String,
    password: String,
}
async fn login(State(app): State<App>, Form(creds): Form<Credentials>) -> Web {
    let mut tx = app.pool.begin().await?;
    if let Err(problem) = twofactor::verify(&app, &mut tx, creds.password, &creds.code, true).await
    {
        if matches!(
            problem.0,
            StatusCode::UNAUTHORIZED | StatusCode::TOO_MANY_REQUESTS
        ) {
            tx.commit().await?;
            return Ok((problem.0, page(Login { error: problem.1 })).into_response());
        }
        return Err(problem);
    }
    let sid = token();
    sqlx::query("UPDATE settings SET failures=0,locked_until=NULL")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM admin_sessions WHERE expires_at<=now()")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO admin_sessions VALUES ($1,now()+interval '8 hours')")
        .bind(digest(&sid))
        .execute(&mut *tx)
        .await?;
    audit(&mut tx, "登录后台", "管理员").await?;
    tx.commit().await?;
    Ok((
        [(header::SET_COOKIE, format!("xs_admin={sid}{LOGIN_COOKIE}"))],
        Redirect::to("/admin"),
    )
        .into_response())
}
async fn logout(State(app): State<App>, headers: HeaderMap) -> Web {
    let sid = cookie(&headers, "xs_admin").ok_or(FORBIDDEN)?;
    sqlx::query("DELETE FROM admin_sessions WHERE digest=$1")
        .bind(digest(&sid))
        .execute(&app.pool)
        .await?;
    Ok(signed_out())
}
#[derive(Template)]
#[template(path = "admin/account.html")]
struct Account {
    enabled: bool,
    error: &'static str,
}
async fn account(State(app): State<App>) -> Web {
    account_page(&app, "").await
}
async fn account_page(app: &App, error: &'static str) -> Web {
    let enabled = sqlx::query_scalar("SELECT totp_key IS NOT NULL FROM settings")
        .fetch_one(&app.pool)
        .await?;
    Ok(page(Account { enabled, error }))
}
#[derive(Deserialize)]
struct Password {
    #[serde(default)]
    code: String,
    current: String,
    password: String,
    confirm: String,
}
async fn change_password(State(app): State<App>, Form(input): Form<Password>) -> Web {
    if input.password != input.confirm
        || input.password == input.current
        || input.password.chars().count() < 12
        || input.password.len() > 256
    {
        return account_page(
            &app,
            "新密码需至少 12 个字符，不能与旧密码相同，两次输入需一致。",
        )
        .await;
    }
    let mut tx = app.pool.begin().await?;
    if let Err(problem) = twofactor::verify(&app, &mut tx, input.current, &input.code, false).await
    {
        tx.commit().await?;
        return Err(problem);
    }
    let next = tokio::task::spawn_blocking(move || password_hash(&input.password))
        .await
        .map_err(|_| FORBIDDEN)?;
    sqlx::query("UPDATE settings SET password_hash=$1, failures=0,locked_until=NULL")
        .bind(next)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM admin_sessions")
        .execute(&mut *tx)
        .await?;
    audit(&mut tx, "修改密码并注销所有会话", "管理员").await?;
    tx.commit().await?;
    Ok(signed_out())
}

#[derive(sqlx::FromRow)]
struct Sale {
    number: String,
    name: String,
    amount: i32,
    kind: String,
    created: String,
    reference: String,
    state: String,
    channel: String,
    trade: String,
}
impl Sale {
    fn label(&self) -> &'static str {
        crate::checkout::label(&self.state)
    }
    fn price(&self) -> String {
        db::price(self.amount)
    }
}
async fn sales(
    app: &App,
    term: &str,
    state: &str,
    limit: i64,
    offset: i64,
) -> sqlx::Result<Vec<Sale>> {
    sqlx::query_as("SELECT number,name,price_cents AS amount,state,channel,coalesce(trade_no,'') AS trade,
        CASE WHEN is_card THEN '卡密' ELSE '文件' END AS kind,
        CASE WHEN card_id IS NOT NULL THEN '#'||card_id WHEN file_id IS NOT NULL THEN '版本 #'||file_id
             WHEN state='delivered' THEN '历史订单' ELSE '' END AS reference,
        to_char(created_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI') AS created
        FROM order_overview WHERE ($2='' OR state=$2) AND (number ILIKE '%'||$1||'%' OR name ILIKE '%'||$1||'%' OR trade_no ILIKE '%'||$1||'%')
        ORDER BY created_at DESC,number LIMIT $3 OFFSET $4")
        .bind(term).bind(state).bind(limit).bind(offset).fetch_all(&app.pool).await
}
#[derive(Template)]
#[template(path = "admin/dashboard.html")]
struct Dashboard {
    live: usize,
    total: usize,
    low: Vec<Product>,
    available: i64,
    orders: i64,
    amount: String,
    waiting: i64,
    pending: i64,
    mode: String,
    rows: Vec<Sale>,
}
async fn dashboard(State(app): State<App>) -> Web {
    let products = app.products(true).await?;
    let live = products.iter().filter(|p| p.published).count();
    let total = products.len();
    let available = products.iter().filter_map(|p| p.stock).sum();
    let mut low: Vec<_> = products.into_iter().filter(|p| p.kind == "card").collect();
    low.sort_by_key(|p| p.stock);
    low.truncate(5);
    let (orders, sum, pending,waiting): (i64, i64,i64,i64) = sqlx::query_as(
        "SELECT count(*) FILTER(WHERE state='delivered'),
           coalesce(sum(price_cents) FILTER(WHERE state IN ('paid','delivered') AND channel='epay'),0),
           count(*) FILTER(WHERE state='pending'),count(*) FILTER(WHERE state='paid') FROM order_overview",
    )
    .fetch_one(&app.pool)
    .await?;
    Ok(page(Dashboard {
        live,
        total,
        low,
        available,
        orders,
        amount: format!("{}.{:02}", sum / 100, sum % 100),
        rows: sales(&app, "", "", 5, 0).await?,
        waiting,
        pending,
        mode: app.shop().await?.mode,
    }))
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Search {
    state: String,
    q: String,
    p: i64,
}
#[derive(Template)]
#[template(path = "admin/orders.html")]
struct Sales {
    state: String,
    rows: Vec<Sale>,
    q: String,
    p: i64,
    more: bool,
}
async fn orders(State(app): State<App>, Query(search): Query<Search>) -> Web {
    let p = search.p.clamp(1, 1_000_000);
    let q = search.q.trim().to_owned();
    let state = search.state;
    let mut rows = sales(&app, &q, &state, 31, (p - 1) * 30).await?;
    let more = rows.len() > 30;
    rows.truncate(30);
    Ok(page(Sales {
        rows,
        q,
        p,
        more,
        state,
    }))
}
#[derive(sqlx::FromRow)]
struct Event {
    action: String,
    subject: String,
    created: String,
}
#[derive(Template)]
#[template(path = "admin/log.html")]
struct Log {
    events: Vec<Event>,
}
async fn log(State(app): State<App>) -> Web {
    let events=sqlx::query_as("SELECT action,subject,to_char(created_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI:SS') AS created FROM audit_log ORDER BY id DESC LIMIT 100").fetch_all(&app.pool).await?;
    Ok(page(Log { events }))
}
