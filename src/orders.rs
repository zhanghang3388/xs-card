use crate::{
    MISSING, Problem, Web, check_origin, cookie,
    db::{App, price},
    page, private,
    security::{digest, token},
};
use crate::{
    checkout::{self, Checkout},
    epay, guard, mail,
    shop::Shop,
};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    middleware,
    response::{IntoResponse, Redirect},
    routing::{get, post},
};
use serde::Deserialize;

pub fn routes(app: App) -> Router<App> {
    Router::new()
        .route("/products/{slug}/purchase", post(purchase))
        .route("/orders", get(history).post(lookup))
        .route("/orders/email", get(mail::start_form).post(mail::request))
        .route("/orders/verify", get(mail::verify_form).post(mail::verify))
        .route("/orders/{number}", get(details))
        .route("/orders/{number}/download", get(download))
        .route("/orders/{number}/pay", post(pay))
        .route("/orders/{number}/status", get(status))
        .layer(middleware::from_fn_with_state(app.clone(), guard::limit))
        .layer(middleware::from_fn_with_state(app, buyer_origin))
        .layer(middleware::map_response(private))
}
fn buyer(headers: &HeaderMap) -> Option<Vec<u8>> {
    cookie(headers, "xs_buyer").map(|v| digest(&v))
}
async fn buyer_origin(
    State(app): State<App>,
    req: axum::extract::Request,
    next: middleware::Next,
) -> Web {
    if app.origin.starts_with("https://") {
        let host = req
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok());
        let origin = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        if host != app.origin.strip_prefix("https://")
            || req.method() == axum::http::Method::POST && origin != Some(&app.origin)
        {
            return Err(crate::FORBIDDEN);
        }
        return Ok(next.run(req).await);
    }
    check_origin(req, next).await
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Purchase {
    ticket: String,
    answer: String,
    coupon: String,
}
async fn purchase(
    State(app): State<App>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    axum::Extension(client): axum::Extension<guard::Client>,
    body: axum::body::Bytes,
) -> Web {
    let data: Purchase =
        serde_urlencoded::from_bytes(&body).map_err(|_| crate::invalid("请检查优惠码"))?;
    let owner = cookie(&headers, "xs_buyer").unwrap_or_else(token);
    if data.coupon.trim().len() > 32 {
        return Err(crate::invalid("优惠码最多 32 位"));
    }
    let verified = guard::consume(&app, &client, &slug, &data.ticket, &data.answer).await?;
    let number = match checkout::create(
        &app,
        &slug,
        &digest(&owner),
        &data.coupon,
        &client,
        verified,
    )
    .await
    {
        Err(Problem(StatusCode::PRECONDITION_REQUIRED, _)) => {
            return guard::challenge(&app, &client, slug, data.coupon, !data.ticket.is_empty())
                .await;
        }
        Ok(number) => number,
        Err(Problem(StatusCode::BAD_REQUEST, message)) if !data.coupon.is_empty() => {
            let response = crate::product_page(&app, &slug, data.coupon, message).await?;
            return Ok((StatusCode::BAD_REQUEST, response).into_response());
        }
        Err(err) => return Err(err),
    };
    let secure = if app.origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let mut response = Redirect::to(&format!("/orders/{number}")).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        format!("xs_buyer={owner}; HttpOnly; SameSite=Lax; Path=/; Max-Age=15552000{secure}")
            .parse()
            .unwrap(),
    );
    Ok(response)
}
#[derive(Deserialize)]
struct Lookup {
    number: String,
}
async fn lookup(Form(query): Form<Lookup>) -> Redirect {
    let number = query.number.trim().to_ascii_uppercase();
    if number
        .strip_prefix("XS")
        .is_some_and(|s| matches!(s.len(), 6 | 16) && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        Redirect::to(&format!("/orders/{number}"))
    } else {
        Redirect::to("/orders/unknown")
    }
}
#[derive(Template)]
#[template(path = "order.html")]
struct Order {
    bind_email: bool,
    email_bound: bool,
    shop: Shop,
    simulated: bool,
    number: String,
    slug: String,
    name: String,
    price: String,
    card: Option<String>,
    filename: String,
}
#[derive(sqlx::FromRow)]
struct Delivery {
    owner: bool,
    email_bound: bool,
    simulated: bool,
    slug: String,
    name: String,
    price_cents: i32,
    sealed: Option<Vec<u8>>,
    filename: Option<String>,
}
async fn details(State(app): State<App>, Path(number): Path<String>, headers: HeaderMap) -> Web {
    let order: Option<Delivery> = sqlx::query_as(
        "SELECT NOT EXISTS(SELECT 1 FROM checkouts x WHERE x.number=o.number AND x.channel='epay') AS simulated,o.slug,o.name,o.price_cents,coalesce(c.ciphertext,o.legacy_card) AS sealed,f.filename,
            (NOT o.public_sample AND o.owner_hash=$2) AS owner,
            EXISTS(SELECT 1 FROM order_contacts oc WHERE oc.number=o.number) AS email_bound
         FROM orders o LEFT JOIN cards c ON c.id=o.card_id LEFT JOIN files f ON f.id=o.file_id
         WHERE o.number=$1 AND (o.owner_hash=$2 OR o.public_sample OR EXISTS (
              SELECT 1 FROM order_access a WHERE a.number=o.number AND a.viewer=$2 AND a.expires_at>now()))",
    )
    .bind(&number)
    .bind(buyer(&headers))
    .fetch_optional(&app.pool)
    .await?;
    let shop = app.shop().await?;
    let Some(order) = order else {
        if let Some(mut pending) = checkout::find(&app, &number).await?
            && buyer(&headers).as_ref() == Some(&pending.owner_hash)
        {
            if pending.state == "pending" && pending.past_due {
                checkout::expire(&app).await?;
                pending = checkout::find(&app, &number).await?.ok_or(MISSING)?;
            }
            if pending.state == "delivered" {
                return Ok(Redirect::to(&format!("/orders/{number}")).into_response());
            }
            let email_enabled = app.mail.enabled() && pending.state != "expired";
            let email_bound = email_enabled
                && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM order_contacts WHERE number=$1)",
                )
                .bind(&number)
                .fetch_one(&app.pool)
                .await?;
            return Ok(page(Pending {
                bind_email: email_enabled && !email_bound,
                email_bound,
                order: pending,
                shop,
            }));
        }
        return Ok((
            StatusCode::NOT_FOUND,
            page(History {
                shop,
                email_enabled: app.mail.enabled(),
                missing: true,
                items: vec![],
            }),
        )
            .into_response());
    };
    let card = order
        .sealed
        .map(|b| {
            app.keys
                .open(&order.slug, &b)
                .ok_or(Problem(StatusCode::INTERNAL_SERVER_ERROR, "卡密读取失败"))
        })
        .transpose()?;
    let filename = order
        .filename
        .unwrap_or_else(|| format!("{}-sample.zip", order.slug));
    Ok(page(Order {
        bind_email: app.mail.enabled() && order.owner && !order.email_bound,
        email_bound: app.mail.enabled() && order.email_bound,
        shop,
        simulated: order.simulated,
        number,
        slug: order.slug,
        name: order.name,
        price: price(order.price_cents),
        card,
        filename,
    }))
}
async fn download(State(app): State<App>, Path(number): Path<String>, headers: HeaderMap) -> Web {
    #[derive(sqlx::FromRow)]
    struct File {
        filename: String,
        content: Option<Vec<u8>>,
        object_path: Option<String>,
        store_id: Option<String>,
        byte_size: Option<i64>,
    }
    let file:File=sqlx::query_as(
        "SELECT coalesce(f.filename,o.slug||'-sample.zip') AS filename,coalesce(f.content,o.legacy_file) AS content,f.object_path,f.store_id,f.byte_size
         FROM orders o LEFT JOIN files f ON f.id=o.file_id
         WHERE o.number=$1 AND (o.owner_hash=$2 OR o.public_sample OR EXISTS (
              SELECT 1 FROM order_access a WHERE a.number=o.number AND a.viewer=$2 AND a.expires_at>now())) AND (o.file_id IS NOT NULL OR o.legacy_file IS NOT NULL)",
    ).bind(number).bind(buyer(&headers)).fetch_optional(&app.pool).await?.ok_or(MISSING)?;
    let filename = file.filename;
    let (body, size) = if let Some(bytes) = file.content {
        let len = bytes.len() as i64;
        (axum::body::Body::from(bytes), len)
    } else {
        let size = file.byte_size.ok_or(MISSING)?;
        (
            app.storage
                .read(
                    &file.store_id.ok_or(MISSING)?,
                    &file.object_path.ok_or(MISSING)?,
                    size,
                )
                .await?,
            size,
        )
    };
    let disposition = if filename
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-_ .()".contains(&c))
    {
        format!("attachment; filename=\"{filename}\"")
    } else {
        let encoded =
            percent_encoding::utf8_percent_encode(&filename, percent_encoding::NON_ALPHANUMERIC);
        format!("attachment; filename=\"download.zip\"; filename*=UTF-8''{encoded}")
    };
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_LENGTH, size.to_string()),
        ],
        body,
    )
        .into_response())
}
#[derive(sqlx::FromRow)]
struct Summary {
    number: String,
    name: String,
    is_card: bool,
    state: String,
}
impl Summary {
    fn label(&self) -> &'static str {
        checkout::label(&self.state)
    }
}
#[derive(Template)]
#[template(path = "history.html")]
struct History {
    email_enabled: bool,
    shop: Shop,
    items: Vec<Summary>,
    missing: bool,
}
async fn history(State(app): State<App>, headers: HeaderMap) -> Web {
    let items=sqlx::query_as("SELECT number,name,is_card,state FROM order_overview o
        WHERE o.owner_hash=$1 OR EXISTS(SELECT 1 FROM order_access a WHERE a.number=o.number AND a.viewer=$1 AND a.expires_at>now())
        ORDER BY o.created_at DESC").bind(buyer(&headers)).fetch_all(&app.pool).await?;
    Ok(page(History {
        shop: app.shop().await?,
        items,
        email_enabled: app.mail.enabled(),
        missing: false,
    }))
}

#[derive(Template)]
#[template(path = "checkout.html")]
struct Pending {
    bind_email: bool,
    email_bound: bool,
    order: Checkout,
    shop: Shop,
}
#[derive(Template)]
#[template(path = "gateway.html")]
struct Cashier {
    url: String,
    fields: epay::Fields,
}
async fn pay(State(app): State<App>, Path(number): Path<String>, headers: HeaderMap) -> Web {
    let owner = buyer(&headers).ok_or(MISSING)?;
    let order = checkout::find(&app, &number)
        .await?
        .filter(|o| o.owner_hash == owner)
        .ok_or(MISSING)?;
    let back = Redirect::to(&format!("/orders/{number}"));
    if !order.payable(&app.shop().await?) {
        return Ok(back.into_response());
    }
    if order.channel == "demo" {
        checkout::capture(&app, &number, &format!("TEST-{number}"), Some(&owner)).await?;
        return Ok(back.into_response());
    }
    let fields = app
        .epay
        .as_ref()
        .ok_or(MISSING)?
        .submit(&order, &app.origin)?;
    Ok(page(Cashier {
        url: order.gateway,
        fields,
    }))
}
#[derive(Deserialize)]
struct Seen {
    seen: String,
}
async fn status(
    State(app): State<App>,
    Path(number): Path<String>,
    axum::extract::Query(query): axum::extract::Query<Seen>,
    headers: HeaderMap,
) -> Web {
    let (state, due): (String, bool) = sqlx::query_as(
        "SELECT state,expires_at<=now() FROM checkouts WHERE number=$1 AND owner_hash=$2",
    )
    .bind(number)
    .bind(buyer(&headers))
    .fetch_one(&app.pool)
    .await?;
    if query.seen != state || state == "pending" && due {
        return Ok([("HX-Refresh", "true")].into_response());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}
