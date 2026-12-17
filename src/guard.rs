use crate::{App, Problem, Web, page, security, shop::Shop};
use askama::Template;
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use sqlx::{Postgres, Transaction};
use std::net::{IpAddr, SocketAddr};
#[derive(Clone)]
pub struct Client(pub Vec<u8>);
const BUSY: Problem = Problem(StatusCode::TOO_MANY_REQUESTS, "操作过于频繁，请稍后再试。");
pub async fn limit(State(app): State<App>, mut req: Request, next: Next) -> Web {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|p| p.0.ip());
    let ip = match peer {
        Some(ip) if Some(ip) == app.trusted_proxy => req
            .headers()
            .get("x-xs-client-ip")
            .and_then(|s| s.to_str().ok())
            .and_then(|s| s.parse::<IpAddr>().ok())
            .ok_or(crate::FORBIDDEN)?,
        Some(ip) => ip,
        None => return Err(crate::FORBIDDEN),
    };
    let network = match ip.to_canonical() {
        IpAddr::V4(v) => v.to_string(),
        IpAddr::V6(v) => hex::encode(&v.octets()[..8]),
    };
    let client = Client(app.keys.fingerprint(&format!("client:{network}")));
    let (bucket, max) = if req.method() == Method::GET {
        ("read", 180)
    } else if req.uri().path().ends_with("/purchase") {
        ("buy", 20)
    } else {
        ("form", 40)
    };
    let hits:i32=sqlx::query_scalar("INSERT INTO traffic(client,bucket,started,hits) VALUES($1,$2,now(),1)
    ON CONFLICT(client,bucket) DO UPDATE SET hits=CASE WHEN traffic.started<=now()-interval '1 minute' THEN 1 ELSE traffic.hits+1 END,
    started=CASE WHEN traffic.started<=now()-interval '1 minute' THEN now() ELSE traffic.started END RETURNING hits")
    .bind(&client.0).bind(bucket).fetch_one(&app.pool).await?;
    if hits > max {
        return Err(BUSY);
    }
    req.extensions_mut().insert(client);
    Ok(next.run(req).await)
}
// Check both limits under transaction locks, including simultaneous requests for different products.
pub async fn reserve(
    tx: &mut Transaction<'_, Postgres>,
    client: &Client,
    owner: &[u8],
    card: bool,
    verified: bool,
) -> Web<()> {
    for (namespace, key) in [(9041, &client.0[..]), (9042, owner)] {
        sqlx::query("SELECT pg_advisory_xact_lock($1,$2)")
            .bind(namespace)
            .bind(i32::from_be_bytes(key[..4].try_into().unwrap()))
            .execute(&mut **tx)
            .await?;
    }
    let (recent,holds,owned):(i64,i64,i64)=sqlx::query_as("SELECT count(*) FILTER(WHERE created_at>now()-interval '10 minutes' AND client_hash=$1),
   count(*) FILTER(WHERE client_hash=$1 AND file_id IS NULL AND state='pending' AND expires_at>now()),
   count(*) FILTER(WHERE owner_hash=$2 AND file_id IS NULL AND state='pending' AND expires_at>now())
   FROM checkouts WHERE (client_hash=$1 OR owner_hash=$2) AND created_at>=now()-interval '1 hour'").bind(&client.0).bind(owner).fetch_one(&mut **tx).await?;
    if card && (holds >= 6 || owned >= 3) {
        return Err(Problem(
            StatusCode::TOO_MANY_REQUESTS,
            "待付款卡密订单过多，请先完成付款或等待订单过期。",
        ));
    }
    if recent >= 2 && !verified {
        return Err(Problem(StatusCode::PRECONDITION_REQUIRED, "请完成验证"));
    }
    Ok(())
}
fn proof(app: &App, ticket: &str, answer: &str) -> Vec<u8> {
    app.keys.fingerprint(&format!("captcha:{ticket}:{answer}"))
}
pub async fn consume(
    app: &App,
    client: &Client,
    slug: &str,
    ticket: &str,
    answer: &str,
) -> Web<bool> {
    if ticket.len() != 32 {
        return Ok(false);
    }
    let row:Option<Vec<u8>>=sqlx::query_scalar("DELETE FROM challenges WHERE ticket=$1 AND client=$2 AND slug=$3 AND expires_at>now() RETURNING answer").bind(security::digest(ticket)).bind(&client.0).bind(slug).fetch_optional(&app.pool).await?;
    Ok(row.is_some_and(|v| v == proof(app, ticket, answer.trim())))
}
#[derive(Template)]
#[template(path = "challenge.html")]
struct Challenge {
    shop: Shop,
    slug: String,
    ticket: String,
    coupon: String,
    png: String,
    failed: bool,
}
pub async fn challenge(
    app: &App,
    client: &Client,
    slug: String,
    coupon: String,
    failed: bool,
) -> Web {
    let ticket = security::token();
    let answer = format!("{:05}", u32::from_be_bytes(security::random()) % 100000);
    let png = draw(&answer)?;
    sqlx::query("INSERT INTO challenges(ticket,client,slug,answer,expires_at) VALUES($1,$2,$3,$4,now()+interval '3 minutes')").bind(security::digest(&ticket)).bind(&client.0).bind(&slug).bind(proof(app,&ticket,&answer)).execute(&app.pool).await?;
    Ok(page(Challenge {
        shop: app.shop().await?,
        slug,
        ticket,
        coupon,
        png,
        failed,
    }))
}
fn draw(code: &str) -> Web<String> {
    use image::{Rgb, RgbImage};
    let mut img = RgbImage::from_pixel(200, 62, Rgb([236u8, 243, 254]));
    let masks = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111];
    let segments = [
        (0, 0, 22, 4),
        (18, 0, 4, 22),
        (18, 20, 4, 22),
        (0, 38, 22, 4),
        (0, 20, 4, 22),
        (0, 0, 4, 22),
        (0, 19, 22, 4),
    ];
    for (i, d) in code.bytes().enumerate() {
        let [x, y, tint] = security::random();
        let left = 9 + i as u32 * 38 + (x % 6) as u32;
        let top = 4 + (y % 12) as u32;
        for (bit, (a, b, w, h)) in segments.iter().enumerate() {
            if masks[(d - b'0') as usize] & (1 << bit) != 0 {
                for dy in *b..b + h {
                    for dx in *a..a + w {
                        img.put_pixel(
                            left + dx + dy / 12,
                            top + dy,
                            Rgb([28, tint % 70 + 43, 130]),
                        );
                    }
                }
            }
        }
    }
    for pair in security::random::<700>().chunks_exact(2) {
        img.put_pixel(
            pair[0] as u32 % 200,
            pair[1] as u32 % 62,
            Rgb([159, 183, 212]),
        );
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    img.write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|_| BUSY)?;
    Ok(STANDARD.encode(bytes.into_inner()))
}
pub async fn cleanup(app: &App) -> Web<()> {
    for sql in [
        "DELETE FROM traffic WHERE started<now()-interval '1 hour'",
        "DELETE FROM challenges WHERE expires_at<now()",
        "DELETE FROM totp_setup WHERE expires_at<now()",
        "UPDATE checkouts SET client_hash=NULL WHERE client_hash IS NOT NULL AND created_at<now()-interval '2 hours'",
    ] {
        sqlx::query(sql).execute(&app.pool).await?;
    }
    Ok(())
}
