use crate::{App, Problem, Web, db, security, shop::Shop};
use axum::http::StatusCode;
use sqlx::{FromRow, Postgres, Transaction};

const EMPTY: Problem = Problem(StatusCode::CONFLICT, "库存不足，请刷新商品页后重试");
const CLOSED: Problem = Problem(StatusCode::CONFLICT, "当前订单暂时无法支付，请刷新订单状态");

#[derive(FromRow)]
pub struct Checkout {
    pub number: String,
    pub slug: String,
    pub name: String,
    pub price_cents: i32,
    pub sale_cents: i32,
    pub coupon_cents: i32,
    pub state: String,
    pub channel: String,
    pub gateway: String,
    pub pid: String,
    pub pay_type: String,
    pub platform_key: Option<Vec<u8>>,
    pub trade_no: Option<String>,
    pub file_id: Option<i64>,
    pub owner_hash: Vec<u8>,
    pub deadline: String,
    pub past_due: bool,
}
impl Checkout {
    pub fn saving(&self) -> String {
        db::price(self.sale_cents + self.coupon_cents)
    }
    pub fn price(&self) -> String {
        db::price(self.price_cents)
    }
    pub fn title(&self) -> &'static str {
        label(&self.state)
    }
    pub fn payable(&self, shop: &Shop) -> bool {
        self.state == "pending"
            && !self.past_due
            && self.channel == shop.mode
            && (self.channel == "demo" || (self.gateway == shop.gateway && self.pid == shop.pid))
    }
}
pub fn label(state: &str) -> &'static str {
    match state {
        "pending" => "待付款",
        "paid" => "已付款，待发货",
        "expired" => "已过期",
        "delivered" => "已交付",
        _ => "未知状态",
    }
}
const SELECT: &str = "SELECT *,to_char(expires_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI:SS') AS deadline,expires_at<=now() AS past_due FROM checkouts WHERE number=$1";
pub async fn find(app: &App, number: &str) -> Web<Option<Checkout>> {
    Ok(sqlx::query_as(SELECT)
        .bind(number)
        .fetch_optional(&app.pool)
        .await?)
}
async fn lock(tx: &mut Transaction<'_, Postgres>, number: &str) -> Web<Checkout> {
    Ok(sqlx::query_as(&format!("{SELECT} FOR UPDATE"))
        .bind(number)
        .fetch_one(&mut **tx)
        .await?)
}

// A checkout reserves one card or pins an immutable file version. No delivery record exists yet.
pub async fn create(
    app: &App,
    slug: &str,
    owner: &[u8],
    coupon: &str,
    client: &crate::guard::Client,
    verified: bool,
) -> Web<String> {
    let mut tx = app.pool.begin().await?;
    let mut shop: Shop = sqlx::query_as("SELECT * FROM settings FOR SHARE")
        .fetch_one(&mut *tx)
        .await?;
    shop.resolve(app);
    if shop.mode == "off" {
        return Err(Problem(StatusCode::SERVICE_UNAVAILABLE, "暂未开放交易"));
    }
    let (name, base, kind): (String, i32, String) = sqlx::query_as(
        "SELECT name,price_cents,kind FROM products WHERE slug=$1 AND published FOR UPDATE",
    )
    .bind(slug)
    .fetch_one(&mut *tx)
    .await?;
    let code = coupon.trim().to_ascii_uppercase();
    let existing:Option<(String,String)>=sqlx::query_as("SELECT c.number,coalesce(d.code,'') FROM checkouts c LEFT JOIN promotions d ON d.id=c.promo_id WHERE c.state='pending' AND c.expires_at>now() AND c.owner_hash=$1 AND c.slug=$2 AND c.channel=$3 AND (c.channel='demo' OR (c.gateway=$4 AND c.pid=$5)) LIMIT 1")
        .bind(owner).bind(slug).bind(&shop.mode).bind(&shop.gateway).bind(&shop.pid).fetch_optional(&mut *tx).await?;
    if let Some((number, previous)) = existing {
        if !code.is_empty() && code != previous {
            return Err(crate::invalid(
                "已有待付款订单，价格已锁定。请在我的订单中查看，或等待过期后重新下单。",
            ));
        }
        return Ok(number);
    }
    let sale: i32 = sqlx::query_scalar("SELECT sale_cents FROM storefront WHERE slug=$1")
        .bind(slug)
        .fetch_one(&mut *tx)
        .await?;
    let (promo, extra) = if code.is_empty() {
        (None, 0)
    } else {
        let (id,extra):(i64,i32)=sqlx::query_as("SELECT id,discount FROM promotions WHERE code=$1 AND (slug IS NULL OR slug=$2) AND enabled AND starts<=now() AND ends>now() FOR SHARE")
            .bind(code).bind(slug).fetch_optional(&mut *tx).await?.ok_or(crate::invalid("优惠码无效、已过期或不适用于此商品"))?;
        if extra >= base - sale {
            return Err(crate::invalid(
                "减免金额超过可用额度，订单需至少支付 0.01 元",
            ));
        }
        (Some(id), extra)
    };
    crate::guard::reserve(&mut tx, client, owner, kind == "card", verified).await?;
    let amount = base - sale - extra;
    let number = format!("XS{}", &security::token()[..16]);
    let file_id: Option<i64> = if kind == "file" {
        Some(
            sqlx::query_scalar("SELECT id FROM files WHERE slug=$1 ORDER BY id DESC LIMIT 1")
                .bind(slug)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(EMPTY)?,
        )
    } else {
        None
    };
    let platform = if shop.mode == "epay" {
        Some(&app.epay.as_ref().ok_or(CLOSED)?.platform)
    } else {
        shop.gateway.clear();
        shop.pid.clear();
        shop.pay_type.clear();
        None
    };
    sqlx::query("INSERT INTO checkouts(number,owner_hash,slug,name,price_cents,file_id,channel,gateway,pid,pay_type,platform_key,expires_at,base_cents,sale_cents,coupon_cents,promo_id,client_hash)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,now()+make_interval(mins=>$12),$13,$14,$15,$16,$17)")
        .bind(&number).bind(owner).bind(slug).bind(name).bind(amount).bind(file_id).bind(shop.mode).bind(shop.gateway).bind(shop.pid).bind(shop.pay_type).bind(platform).bind(shop.ttl).bind(base).bind(sale).bind(extra).bind(promo).bind(&client.0).execute(&mut *tx).await?;
    if file_id.is_none() {
        let count=sqlx::query("UPDATE cards SET reserved_for=$2 WHERE id=(SELECT id FROM cards WHERE slug=$1 AND sold_at IS NULL AND disabled_at IS NULL AND reserved_for IS NULL ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED)")
            .bind(slug).bind(&number).execute(&mut *tx).await?.rows_affected();
        if count == 0 {
            return Err(EMPTY);
        }
    }
    tx.commit().await?;
    Ok(number)
}

// Record confirmed funds durably before attempting fulfillment. An expired real payment
// may arrive after the card was released. It must remain visible even if stock is empty.
pub async fn capture(app: &App, number: &str, trade: &str, demo_owner: Option<&[u8]>) -> Web<()> {
    let mut tx = app.pool.begin().await?;
    let order = lock(&mut tx, number).await?;
    match demo_owner {
        Some(owner) if app.demo && order.channel == "demo" && owner == order.owner_hash => {
            if order.state == "expired" || order.state == "pending" && order.past_due {
                return Err(CLOSED);
            }
            let mode: String = sqlx::query_scalar("SELECT mode FROM settings")
                .fetch_one(&mut *tx)
                .await?;
            if !matches!(mode.as_str(), "auto" | "demo") {
                return Err(CLOSED);
            }
        }
        None if order.channel == "epay" => {}
        _ => return Err(crate::FORBIDDEN),
    }
    if let Some(previous) = order.trade_no {
        if previous != trade {
            return Err(CLOSED);
        }
    } else {
        sqlx::query("UPDATE checkouts SET state='paid',paid_at=now(),trade_no=$2 WHERE number=$1")
            .bind(number)
            .bind(trade)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    deliver(app, number).await
}

pub async fn deliver(app: &App, number: &str) -> Web<()> {
    let mut tx = app.pool.begin().await?;
    let order = lock(&mut tx, number).await?;
    if order.state != "paid" {
        return Ok(());
    }
    let card: Option<i64> = if order.file_id.is_none() {
        let id=sqlx::query_scalar("UPDATE cards SET sold_at=now(),reserved_for=NULL WHERE id=(
             SELECT id FROM cards WHERE slug=$1 AND sold_at IS NULL AND disabled_at IS NULL AND (reserved_for=$2 OR reserved_for IS NULL)
             ORDER BY reserved_for NULLS LAST,id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id")
             .bind(&order.slug).bind(number).fetch_optional(&mut *tx).await?;
        if id.is_none() {
            return Ok(());
        }
        id
    } else {
        None
    };
    sqlx::query("INSERT INTO orders(number,owner_hash,slug,name,price_cents,card_id,file_id) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(number).bind(order.owner_hash).bind(order.slug).bind(order.name).bind(order.price_cents).bind(card).bind(order.file_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE checkouts SET state='delivered',delivered_at=now() WHERE number=$1")
        .bind(number)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn expire(app: &App) -> Web<()> {
    sqlx::query("WITH stale AS (
        UPDATE checkouts SET state='expired' WHERE number IN (
          SELECT number FROM checkouts WHERE state='pending' AND expires_at<=now() ORDER BY expires_at LIMIT 500 FOR UPDATE SKIP LOCKED
        ) RETURNING number)
        UPDATE cards SET reserved_for=NULL FROM stale WHERE reserved_for=stale.number")
        .execute(&app.pool).await?;
    Ok(())
}
pub(super) async fn recover(app: &App) -> Web<()> {
    expire(app).await?;
    crate::guard::cleanup(app).await?;
    let paid:Vec<String>=sqlx::query_scalar("SELECT c.number FROM checkouts c WHERE c.state='paid' AND
        (file_id IS NOT NULL OR EXISTS (SELECT 1 FROM cards WHERE slug=c.slug AND sold_at IS NULL AND disabled_at IS NULL AND (reserved_for IS NULL OR reserved_for=c.number)))
        ORDER BY paid_at LIMIT 100").fetch_all(&app.pool).await?;
    for number in paid {
        if deliver(app, &number).await.is_err() {
            eprintln!("Delivery retry failed");
        }
    }
    Ok(())
}
pub fn start(app: App) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            tick.tick().await;
            if recover(&app).await.is_err() {
                eprintln!("Order maintenance failed");
            }
        }
    });
}
