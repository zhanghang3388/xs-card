//! EasyPay V2. The browser return never transitions an order. Only authenticated
//! platform messages can enter the real-money capture path.
use crate::{
    App, Problem, Web,
    checkout::{self, Checkout},
    db, private,
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, RawQuery, State},
    http::{Method, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    rand::SystemRandom,
    signature::{self, RsaKeyPair},
};
use rsa::{
    RsaPublicKey,
    pkcs1::{DecodeRsaPublicKey, EncodeRsaPublicKey},
    pkcs8::DecodePublicKey,
    traits::PublicKeyParts,
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub type Fields = BTreeMap<String, String>;
const REJECTED: Problem = Problem(StatusCode::BAD_REQUEST, "fail");
const GATEWAY_ERROR: Problem = Problem(StatusCode::BAD_GATEWAY, "暂时无法访问支付平台");
pub struct Keys {
    signer: RsaKeyPair,
    pub platform: Vec<u8>,
    paid_status: Option<String>,
    client: reqwest::Client,
}
fn der(s: &str) -> Result<Vec<u8>, db::Error> {
    let body: String = s
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .collect();
    STANDARD
        .decode(body)
        .map_err(|_| "Invalid payment key encoding".into())
}
impl Keys {
    pub fn load() -> Result<Option<Arc<Self>>, db::Error> {
        let private = Path::new(".local/epay-private.pem");
        let public = Path::new(".local/epay-platform.pem");
        if !private.exists() && !public.exists() {
            return Ok(None);
        }
        let status = std::env::var("XS_EPAY_QUERY_PAID_STATUS").ok();
        if status.as_deref().is_some_and(|s| !matches!(s, "1" | "2")) {
            return Err("Expected XS_EPAY_QUERY_PAID_STATUS=1 or 2".into());
        }
        let keys = Self::parse(
            &der(&std::fs::read_to_string(private)?)?,
            &der(&std::fs::read_to_string(public)?)?,
            status,
        )?;
        Ok(Some(Arc::new(keys)))
    }
    pub(super) fn parse(
        private: &[u8],
        public: &[u8],
        paid_status: Option<String>,
    ) -> Result<Self, db::Error> {
        let signer = RsaKeyPair::from_pkcs8(private)
            .or_else(|_| RsaKeyPair::from_der(private))
            .map_err(|_| "Invalid merchant private key")?;
        let key = RsaPublicKey::from_public_key_der(public)
            .or_else(|_| RsaPublicKey::from_pkcs1_der(public))
            .map_err(|_| "Invalid platform public key")?;
        if !(2048..=8192).contains(&key.n().bits()) {
            return Err("Invalid platform key size".into());
        }
        let platform = key.to_pkcs1_der()?.as_bytes().to_owned();
        if signer.public().as_ref() == platform {
            return Err("Merchant and platform keys must be distinct".into());
        }
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()?;
        Ok(Self {
            signer,
            platform,
            paid_status,
            client,
        })
    }
    pub(super) fn sign(&self, fields: &mut Fields) -> Web<()> {
        let mut signature = vec![0u8; self.signer.public().modulus_len()];
        self.signer
            .sign(
                &signature::RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                canonical(fields).as_bytes(),
                &mut signature,
            )
            .map_err(|_| GATEWAY_ERROR)?;
        fields.insert("sign_type".into(), "RSA".into());
        fields.insert("sign".into(), STANDARD.encode(signature));
        Ok(())
    }
    fn base(&self, order: &Checkout) -> Web<Fields> {
        if order.platform_key.as_ref() != Some(&self.platform) {
            return Err(GATEWAY_ERROR);
        }
        Ok(Fields::from([
            ("pid".into(), order.pid.clone()),
            ("out_trade_no".into(), order.number.clone()),
            ("timestamp".into(), now().to_string()),
        ]))
    }
    pub fn submit(&self, order: &Checkout, origin: &str) -> Web<Fields> {
        let mut fields = self.base(order)?;
        if !order.pay_type.is_empty() {
            fields.insert("type".into(), order.pay_type.clone());
        }
        fields.insert(
            "notify_url".into(),
            format!("{origin}/payments/epay/notify"),
        );
        fields.insert(
            "return_url".into(),
            format!("{origin}/orders/{}", order.number),
        );
        fields.insert(
            "name".into(),
            order
                .name
                .replace(['&', '=', '\r', '\n'], " ")
                .chars()
                .take(31)
                .collect(),
        );
        fields.insert("money".into(), order.price());
        self.sign(&mut fields)?;
        Ok(fields)
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn canonical(fields: &Fields) -> String {
    fields
        .iter()
        .filter(|(k, v)| !matches!(k.as_str(), "sign" | "sign_type") && !v.is_empty())
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}
fn field<'a>(fields: &'a Fields, k: &str) -> Web<&'a str> {
    fields
        .get(k)
        .filter(|v| !v.is_empty())
        .map(String::as_str)
        .ok_or(REJECTED)
}
fn verified<'a>(fields: &'a Fields, order: &Checkout) -> Web<&'a str> {
    let stamp: u64 = field(fields, "timestamp")?.parse().map_err(|_| REJECTED)?;
    if stamp.abs_diff(now()) > 300
        || field(fields, "sign_type")? != "RSA"
        || order.channel != "epay"
        || field(fields, "pid")? != order.pid
        || field(fields, "out_trade_no")? != order.number
        || db::cents(field(fields, "money")?) != Some(order.price_cents)
        || (!order.pay_type.is_empty() && field(fields, "type")? != order.pay_type)
    {
        return Err(REJECTED);
    }
    let trade = field(fields, "trade_no")?;
    if trade.len() > 100
        || !trade
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(REJECTED);
    }
    let sig = STANDARD
        .decode(field(fields, "sign")?)
        .map_err(|_| REJECTED)?;
    let key = order.platform_key.as_deref().ok_or(REJECTED)?;
    signature::UnparsedPublicKey::new(&signature::RSA_PKCS1_2048_8192_SHA256, key)
        .verify(canonical(fields).as_bytes(), &sig)
        .map_err(|_| REJECTED)?;
    Ok(trade)
}
pub fn routes() -> Router<App> {
    Router::new()
        .route("/payments/epay/notify", get(notify).post(notify))
        .layer(DefaultBodyLimit::max(16384))
        .layer(middleware::map_response(private))
}
async fn notify(
    State(app): State<App>,
    method: Method,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    let raw = if method == Method::GET {
        query.as_deref().unwrap_or_default().as_bytes()
    } else {
        &body
    };
    match process(&app, raw).await {
        Ok(()) => "success".into_response(),
        Err(_) => (StatusCode::BAD_REQUEST, "fail").into_response(),
    }
}
async fn process(app: &App, raw: &[u8]) -> Web<()> {
    if raw.len() > 16384 {
        return Err(REJECTED);
    }
    let pairs: Vec<(String, String)> = serde_urlencoded::from_bytes(raw).map_err(|_| REJECTED)?;
    let mut fields = Fields::new();
    for (k, v) in pairs {
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || v.contains('&')
            || fields.insert(k, v).is_some()
        {
            return Err(REJECTED);
        }
    }
    if field(&fields, "trade_status")? != "TRADE_SUCCESS" {
        return Err(REJECTED);
    }
    let number = field(&fields, "out_trade_no")?;
    let order = checkout::find(app, number).await?.ok_or(REJECTED)?;
    let trade = verified(&fields, &order)?;
    checkout::capture(app, number, trade, None).await
}
// Query status codes differ across compatible gateways. Only enable reconciliation
// after the operator has explicitly configured the provider's paid status.
async fn reconcile(app: &App, keys: &Keys, number: &str, status: &str) -> Web<()> {
    let order = checkout::find(app, number).await?.ok_or(REJECTED)?;
    let mut params = keys.base(&order)?;
    keys.sign(&mut params)?;
    let mut response = keys
        .client
        .post(format!("{}/api/pay/query", order.gateway))
        .form(&params)
        .send()
        .await
        .map_err(|_| GATEWAY_ERROR)?
        .error_for_status()
        .map_err(|_| GATEWAY_ERROR)?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| GATEWAY_ERROR)? {
        if body.len() + chunk.len() > 65536 {
            return Err(GATEWAY_ERROR);
        }
        body.extend_from_slice(&chunk);
    }
    let fields = query_fields(&body)?;
    if field(&fields, "code")? == "0" && field(&fields, "status")? == status {
        let trade = verified(&fields, &order)?;
        checkout::capture(app, number, trade, None).await?;
    }
    Ok(())
}
fn query_fields(body: &[u8]) -> Web<Fields> {
    let values: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(body).map_err(|_| REJECTED)?;
    let mut fields = Fields::new();
    for (key, value) in values {
        let s = match value {
            serde_json::Value::String(s) => s,
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Null => continue,
            _ => return Err(REJECTED),
        };
        fields.insert(key, s);
    }
    Ok(fields)
}
pub fn start(app: App) {
    let Some(keys) = app.epay.clone() else {
        return;
    };
    let Some(status) = keys.paid_status.clone() else {
        return;
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            let orders:Result<Vec<String>,_>=sqlx::query_scalar("UPDATE checkouts SET next_query=now()+CASE WHEN state='expired' THEN interval '20 minutes' ELSE interval '90 seconds' END
              WHERE number IN (SELECT number FROM checkouts WHERE channel='epay' AND state IN ('pending','expired') AND expires_at>now()-interval '24 hours' AND next_query<=now() ORDER BY next_query LIMIT 8 FOR UPDATE SKIP LOCKED) RETURNING number").fetch_all(&app.pool).await;
            if let Ok(orders) = orders {
                for number in orders {
                    if reconcile(&app, &keys, &number, &status).await.is_err() {
                        eprintln!("Payment status query failed");
                    }
                }
            }
        }
    });
}
