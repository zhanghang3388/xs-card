use super::*;
use crate::Problem;
const DENIED: Problem = Problem(
    StatusCode::UNAUTHORIZED,
    "管理密码或动态验证码错误，请重新输入。",
);
const LOCKED: Problem = Problem(
    StatusCode::TOO_MANY_REQUESTS,
    "尝试次数过多，请在 5 分钟后重试。",
);
// 160-bit authenticator secrets are exactly 32 unpadded Base32 symbols.
fn base32(secret: &[u8; 20]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    secret
        .chunks_exact(5)
        .flat_map(|chunk| {
            let n = chunk.iter().fold(0u64, |acc, &v| acc << 8 | v as u64);
            (0..8)
                .rev()
                .map(move |k| ABC[((n >> (k * 5)) & 31) as usize] as char)
        })
        .collect()
}
pub(crate) fn otp(secret: &[u8], step: i64) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let result = ring::hmac::sign(&key, &step.to_be_bytes());
    let bytes = result.as_ref();
    let offset = (bytes[19] & 15) as usize;
    let n = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", n % 1_000_000)
}
fn step(app: &App, sealed: &[u8], code: &str, last: Option<i64>) -> Option<i64> {
    let secret = hex::decode(app.keys.open("admin:totp", sealed)?).ok()?;
    let now = chrono::Utc::now().timestamp() / 30;
    (now - 1..=now + 1).find(|s| last.is_none_or(|v| *s > v) && otp(&secret, *s) == code.trim())
}
#[derive(sqlx::FromRow)]
struct Auth {
    password_hash: String,
    locked: bool,
    totp_key: Option<Vec<u8>>,
    totp_last: Option<i64>,
    recovery_hash: Option<Vec<u8>>,
}
async fn failure<T>(tx: &mut Transaction<'_, Postgres>) -> Web<T> {
    sqlx::query("UPDATE settings SET failures=(failures+1)%5,locked_until=CASE WHEN failures>=4 THEN now()+interval '5 minutes' END").execute(&mut **tx).await?;
    Err(DENIED)
}
pub(super) async fn verify(
    app: &App,
    tx: &mut Transaction<'_, Postgres>,
    password: String,
    code: &str,
    login: bool,
) -> Web<()> {
    let auth:Auth=sqlx::query_as("SELECT password_hash,coalesce(locked_until>now(),false) AS locked,totp_key,totp_last,recovery_hash FROM settings FOR UPDATE").fetch_one(&mut **tx).await?;
    if auth.locked {
        return Err(LOCKED);
    }
    let ok = tokio::task::spawn_blocking(move || {
        password.len() <= 256 && verify_password(&auth.password_hash, &password)
    })
    .await
    .unwrap_or(false);
    if !ok {
        return failure(tx).await;
    }
    if let Some(key) = auth.totp_key {
        if let Some(counter) = step(app, &key, code, auth.totp_last) {
            sqlx::query("UPDATE settings SET totp_last=$1")
                .bind(counter)
                .execute(&mut **tx)
                .await?;
        } else if login && auth.recovery_hash == Some(digest(code.trim())) {
            disable(tx).await?;
            audit(tx, "使用恢复码并关闭两步验证", "管理员").await?;
        } else {
            return failure(tx).await;
        }
    }
    Ok(())
}
async fn disable(tx: &mut Transaction<'_, Postgres>) -> Web<()> {
    sqlx::query("UPDATE settings SET totp_key=NULL,totp_last=NULL,recovery_hash=NULL")
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM admin_sessions")
        .execute(&mut **tx)
        .await?;
    Ok(())
}
#[derive(Deserialize)]
pub struct Setup {
    current: String,
    op: String,
    #[serde(default)]
    code: String,
}
#[derive(Template)]
#[template(path = "admin/totp.html")]
struct Enroll {
    secret: String,
    recovery: String,
}
pub async fn configure(State(app): State<App>, headers: HeaderMap, Form(f): Form<Setup>) -> Web {
    let sid = digest(&cookie(&headers, "xs_admin").ok_or(FORBIDDEN)?);
    let mut tx = app.pool.begin().await?;
    if let Err(problem) = verify(&app, &mut tx, f.current, &f.code, false).await {
        tx.commit().await?;
        return Err(problem);
    }
    sqlx::query(
        "SELECT digest FROM admin_sessions WHERE digest=$1 AND expires_at>now() FOR UPDATE",
    )
    .bind(&sid)
    .fetch_one(&mut *tx)
    .await?;
    let enabled: bool = sqlx::query_scalar("SELECT totp_key IS NOT NULL FROM settings")
        .fetch_one(&mut *tx)
        .await?;
    match (enabled, f.op.as_str()) {
        (false, "start") => {
            let secret = random::<20>();
            let recovery = token();
            sqlx::query("INSERT INTO totp_setup(session,secret,recovery_hash,expires_at) VALUES($1,$2,$3,now()+interval '10 minutes') ON CONFLICT(session) DO UPDATE SET secret=excluded.secret,recovery_hash=excluded.recovery_hash,expires_at=excluded.expires_at")
       .bind(sid).bind(app.keys.seal("admin:totp",&hex::encode(secret))).bind(digest(&recovery)).execute(&mut *tx).await?;
            tx.commit().await?;
            return Ok(page(Enroll {
                secret: base32(&secret),
                recovery,
            }));
        }
        (false, "enable") => {
            let (sealed,recovery):(Vec<u8>,Vec<u8>)=sqlx::query_as("SELECT secret,recovery_hash FROM totp_setup WHERE session=$1 AND expires_at>now() FOR UPDATE").bind(&sid).fetch_one(&mut *tx).await?;
            let Some(counter) = step(&app, &sealed, &f.code, None) else {
                let result = failure(&mut tx).await;
                tx.commit().await?;
                return result;
            };
            sqlx::query("UPDATE settings SET totp_key=$1,totp_last=$2,recovery_hash=$3,failures=0")
                .bind(sealed)
                .bind(counter)
                .bind(recovery)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM admin_sessions")
                .execute(&mut *tx)
                .await?;
            audit(&mut tx, "启用两步验证", "管理员").await?;
        }
        (true, "disable") => {
            disable(&mut tx).await?;
            audit(&mut tx, "关闭两步验证", "管理员").await?;
        }
        _ => return Err(FORBIDDEN),
    }
    tx.commit().await?;
    Ok(signed_out())
}
#[test]
fn authenticator_vector() {
    let key = b"12345678901234567890";
    assert_eq!(base32(key), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
    assert_eq!(otp(key, 1), "287082");
}
