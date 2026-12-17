use crate::{App, MISSING, Problem, Web, cookie, db, invalid, page, security, shop::Shop};
use askama::Template;
use axum::{
    Form,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect},
};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor, message::Mailbox,
    transport::smtp::authentication::Credentials,
};
use serde::Deserialize;
use std::{env, sync::Arc, time::Duration};

pub enum Mail {
    Off,
    Local,
    Smtp {
        sender: Mailbox,
        client: Box<AsyncSmtpTransport<Tokio1Executor>>,
    },
    #[cfg(test)]
    Test(std::sync::Mutex<Vec<String>>),
}
impl Mail {
    pub fn load(demo: bool) -> Result<Arc<Self>, db::Error> {
        if demo {
            std::fs::create_dir_all(".local/mail-preview")?;
            return Ok(Arc::new(Self::Local));
        }
        let Ok(host) = env::var("XS_SMTP_HOST") else {
            return Ok(Arc::new(Self::Off));
        };
        let client = AsyncSmtpTransport::<Tokio1Executor>::relay(&host)?
            .credentials(Credentials::new(
                env::var("XS_SMTP_USER")?,
                env::var("XS_SMTP_PASSWORD")?,
            ))
            .timeout(Some(Duration::from_secs(12)))
            .build();
        Ok(Arc::new(Self::Smtp {
            sender: env::var("XS_SMTP_FROM")?.parse()?,
            client: Box::new(client),
        }))
    }
    pub fn enabled(&self) -> bool {
        !matches!(self, Self::Off)
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Off => "未配置 SMTP",
            Self::Smtp { .. } => "SMTP 已配置",
            _ => "本地邮件预览",
        }
    }
    async fn send(&self, address: &str, title: &str, body: String) -> Result<(), db::Error> {
        match self {
            Self::Off => return Err("mail disabled".into()),
            Self::Local => {
                let filename = format!(
                    ".local/mail-preview/{}-{}.txt",
                    chrono::Utc::now().timestamp_millis(),
                    security::token()
                );
                security::write_secret(
                    std::path::Path::new(&filename),
                    &format!("{title}\n{body}"),
                )?;
            }
            Self::Smtp { sender, client } => {
                let message = Message::builder()
                    .from(sender.clone())
                    .to(address.parse()?)
                    .subject(title)
                    .body(body)?;
                client.send(message).await?;
            }
            #[cfg(test)]
            Self::Test(out) => out.lock().unwrap().push(body),
        }
        Ok(())
    }
}
#[derive(Template)]
#[template(path = "email.html")]
struct EmailPage {
    shop: Shop,
    number: String,
    verify: bool,
    preview: bool,
    error: &'static str,
}
async fn form(app: &App, number: String, verify: bool, error: &'static str) -> Web {
    if !app.mail.enabled() {
        return Err(MISSING);
    }
    Ok(page(EmailPage {
        shop: app.shop().await?,
        number,
        verify,
        preview: app.demo,
        error,
    }))
}
#[derive(Deserialize)]
pub struct Link {
    #[serde(default)]
    number: String,
}
pub async fn start_form(State(app): State<App>, Query(q): Query<Link>) -> Web {
    form(&app, q.number, false, "").await
}
pub async fn verify_form(State(app): State<App>) -> Web {
    form(&app, String::new(), true, "").await
}
#[derive(Deserialize)]
pub struct Request {
    number: String,
    email: String,
}
fn secure(app: &App) -> &'static str {
    if app.origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    }
}
fn address_hash(app: &App, email: &str) -> Vec<u8> {
    app.keys.fingerprint(&format!("mail:{email}"))
}
fn otp_hash(app: &App, ticket: &str, code: &str) -> Vec<u8> {
    app.keys.fingerprint(&format!("otp:{ticket}:{code}"))
}
fn scope(number: &str) -> String {
    format!("mail:{number}")
}

// Authorization for first binding requires the original buyer. Existing contacts are
// immutable. Recovery only grants this specific order, never the owner's other purchases.
pub async fn request(
    State(app): State<App>,
    headers: HeaderMap,
    Form(input): Form<Request>,
) -> Web {
    if !app.mail.enabled() {
        return Err(MISSING);
    }
    let number = input.number.trim().to_ascii_uppercase();
    let email = input.email.trim();
    if email.len() > 254
        || email.parse::<lettre::Address>().is_err()
        || !email.is_ascii()
        || number.len() > 32
    {
        return Err(invalid("请检查订单号和邮箱格式"));
    }
    let (local, domain) = email.rsplit_once('@').ok_or(invalid("请检查邮箱格式"))?;
    let email = format!("{local}@{}", domain.to_ascii_lowercase());
    let viewer = cookie(&headers, "xs_buyer").map(|v| security::digest(&v));
    let contact = address_hash(&app, &email);
    let mut ticket = security::token();
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(833462)")
        .execute(&mut *tx)
        .await?;
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM order_overview o LEFT JOIN order_contacts c ON c.number=o.number
        WHERE o.number=$1 AND ((c.number IS NULL AND o.owner_hash=$2 AND o.state<>'expired') OR (c.address_hash=$3 AND o.state='delivered')))
        AND NOT EXISTS(SELECT 1 FROM mail_challenges WHERE created_at>now()-interval '60 seconds' AND (number=$1 OR address_hash=$3))
        AND (SELECT count(*) FROM mail_challenges WHERE created_at>now()-interval '1 hour' AND (number=$1 OR address_hash=$3))<6
        AND (SELECT count(*) FROM mail_challenges WHERE created_at>now()-interval '1 minute')<60")
        .bind(&number).bind(viewer).bind(&contact).fetch_one(&mut *tx).await?;
    if allowed {
        let code = format!("{:06}", u32::from_be_bytes(security::random()) % 1_000_000);
        sqlx::query("UPDATE mail_challenges SET consumed=true WHERE number=$1 AND NOT consumed")
            .bind(&number)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO mail_challenges(ticket,number,mailbox,address_hash,code_hash) VALUES($1,$2,$3,$4,$5)")
            .bind(security::digest(&ticket)).bind(&number).bind(app.keys.seal(&scope(&number),&email)).bind(contact).bind(otp_hash(&app,&ticket,&code)).execute(&mut *tx).await?;
        tx.commit().await?;
        let mail = app.mail.clone();
        tokio::spawn(async move {
            let body = format!(
                "验证码 {code}\n订单号 {number}\n10 分钟内有效，请勿转发。若非本人操作，请忽略本邮件。"
            );
            if mail.send(&email, "订单邮箱验证", body).await.is_err() {
                eprintln!("Verification message delivery failed");
            }
        });
    } else {
        // A quick resubmission must not replace the ticket for the code already in flight.
        if let Some(previous)=cookie(&headers,"xs_verify") && sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT 1 FROM mail_challenges WHERE ticket=$1 AND number=$2 AND address_hash=$3 AND NOT consumed AND attempts<5 AND created_at>now()-interval '10 minutes')"
        ).bind(security::digest(&previous)).bind(&number).bind(&contact).fetch_one(&mut *tx).await? {
            ticket=previous;
        }
        tx.commit().await?;
    }
    Ok((
        [(
            header::SET_COOKIE,
            format!(
                "xs_verify={ticket}; Path=/orders; Max-Age=600; HttpOnly; SameSite=Strict{}",
                secure(&app)
            ),
        )],
        Redirect::to("/orders/verify"),
    )
        .into_response())
}
#[derive(Deserialize)]
pub struct Code {
    code: String,
}
#[derive(sqlx::FromRow)]
struct Challenge {
    number: String,
    mailbox: Vec<u8>,
    address_hash: Vec<u8>,
    code_hash: Vec<u8>,
}
const FAILED: &str = "验证码错误或已失效，请检查订单号和邮箱后重试。";
pub async fn verify(State(app): State<App>, headers: HeaderMap, Form(input): Form<Code>) -> Web {
    if !app.mail.enabled() {
        return Err(MISSING);
    }
    let ticket = cookie(&headers, "xs_verify").unwrap_or_default();
    let mut tx = app.pool.begin().await?;
    let challenge:Option<Challenge>=sqlx::query_as("UPDATE mail_challenges SET attempts=attempts+1 WHERE ticket=$1 AND created_at>now()-interval '10 minutes' AND attempts<5 AND NOT consumed RETURNING number,mailbox,address_hash,code_hash")
        .bind(security::digest(&ticket)).fetch_optional(&mut *tx).await?;
    let Some(c) = challenge.filter(|v| v.code_hash == otp_hash(&app, &ticket, input.code.trim()))
    else {
        tx.commit().await?;
        return form(&app, String::new(), true, FAILED).await;
    };
    sqlx::query("UPDATE mail_challenges SET consumed=true WHERE ticket=$1")
        .bind(security::digest(&ticket))
        .execute(&mut *tx)
        .await?;
    let viewer = cookie(&headers, "xs_buyer").unwrap_or_else(security::token);
    let hash = security::digest(&viewer);
    let attached=sqlx::query("INSERT INTO order_contacts(number,mailbox,address_hash) SELECT number,$2,$3 FROM order_overview WHERE number=$1 AND owner_hash=$4 AND state<>'expired' ON CONFLICT DO NOTHING")
        .bind(&c.number).bind(c.mailbox).bind(&c.address_hash).bind(&hash).execute(&mut *tx).await?.rows_affected();
    if attached == 0 {
        let granted=sqlx::query("INSERT INTO order_access(number,viewer) SELECT o.number,$2 FROM orders o JOIN order_contacts c ON c.number=o.number WHERE o.number=$1 AND c.address_hash=$3 AND NOT o.public_sample ON CONFLICT(number,viewer) DO UPDATE SET expires_at=now()+interval '30 days'")
            .bind(&c.number).bind(hash).bind(c.address_hash).execute(&mut *tx).await?.rows_affected();
        if granted == 0 {
            tx.commit().await?;
            return form(&app, String::new(), true, FAILED).await;
        }
    }
    tx.commit().await?;
    let mut response = Redirect::to(&format!("/orders/{}", c.number)).into_response();
    for value in [
        format!(
            "xs_buyer={viewer}; Path=/; Max-Age=15552000; HttpOnly; SameSite=Lax{}",
            secure(&app)
        ),
        format!(
            "xs_verify=; Path=/orders; Max-Age=0; HttpOnly; SameSite=Strict{}",
            secure(&app)
        ),
    ] {
        response
            .headers_mut()
            .append(header::SET_COOKIE, value.parse().unwrap());
    }
    Ok(response)
}
// Orders are the durable notification trigger. Retry after network failures or restarts.
pub(super) async fn notify(app: &App) -> Web<()> {
    let rows:Vec<(String,Vec<u8>)>=sqlx::query_as("UPDATE order_contacts SET next_try=now()+interval '5 minutes',attempts=attempts+1 WHERE number IN (
        SELECT c.number FROM order_contacts c JOIN orders o ON o.number=c.number WHERE notified_at IS NULL AND next_try<=now() AND attempts<8 ORDER BY next_try LIMIT 8 FOR UPDATE OF c SKIP LOCKED) RETURNING number,mailbox").fetch_all(&app.pool).await?;
    for (number, mailbox) in rows {
        let email = app
            .keys
            .open(&scope(&number), &mailbox)
            .ok_or(Problem(StatusCode::INTERNAL_SERVER_ERROR, "邮箱读取失败"))?;
        let body = format!(
            "订单 {number} 已交付。\n请在原浏览器访问 {0}/orders/{number} 领取。\n换设备后可在 {0}/orders/email 用订单号和已验证的邮箱找回。",
            app.origin
        );
        if app.mail.send(&email, "订单已交付", body).await.is_ok() {
            sqlx::query("UPDATE order_contacts SET notified_at=now() WHERE number=$1")
                .bind(number)
                .execute(&app.pool)
                .await?;
        } else {
            eprintln!("Delivery notification failed");
        }
    }
    sqlx::query("DELETE FROM mail_challenges WHERE created_at<now()-interval '1 hour'")
        .execute(&app.pool)
        .await?;
    sqlx::query("DELETE FROM order_access WHERE expires_at<now()")
        .execute(&app.pool)
        .await?;
    Ok(())
}
pub fn start(app: App) {
    if !app.mail.enabled() {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        loop {
            tick.tick().await;
            if notify(&app).await.is_err() {
                eprintln!("Mail maintenance failed");
            }
        }
    });
}
