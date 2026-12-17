use super::*;
use chrono::NaiveDateTime;

#[derive(sqlx::FromRow)]
struct Discount {
    id: i64,
    name: String,
    code: Option<String>,
    discount: i32,
    starts: String,
    ends: String,
    enabled: bool,
    state: String,
    uses: i64,
}
impl Discount {
    fn amount(&self) -> String {
        db::price(self.discount)
    }
}
#[derive(Template)]
#[template(path = "admin/promotions.html")]
struct Promotions {
    items: Vec<Product>,
    rows: Vec<Discount>,
    start: String,
    end: String,
}
pub async fn list(State(app): State<App>) -> Web {
    let rows=sqlx::query_as("SELECT d.id,coalesce(p.name,'全部商品') AS name,d.code,d.discount,d.enabled,
        to_char(d.starts AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI') AS starts,
        to_char(d.ends AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI') AS ends,
        CASE WHEN NOT d.enabled THEN '已停用' WHEN ends<=now() THEN '已结束' WHEN starts>now() THEN '未开始' ELSE '进行中' END AS state,
        (SELECT count(*) FROM checkouts WHERE promo_id=d.id AND state IN ('paid','delivered')) AS uses
        FROM promotions d LEFT JOIN products p ON p.slug=d.slug ORDER BY d.id DESC").fetch_all(&app.pool).await?;
    let now = chrono::Utc::now() + chrono::Duration::hours(8);
    let fmt = "%Y-%m-%dT%H:%M";
    Ok(page(Promotions {
        items: app.products(true).await?,
        rows,
        start: now.format(fmt).to_string(),
        end: (now + chrono::Duration::days(7)).format(fmt).to_string(),
    }))
}
#[derive(Deserialize)]
pub struct Offer {
    slug: String,
    code: String,
    amount: String,
    starts: String,
    ends: String,
}
fn local(value: &str) -> Web<i64> {
    let time = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
        .map_err(|_| invalid("请输入有效的北京时间"))?;
    Ok(time.and_utc().timestamp() - 8 * 3600)
}
pub async fn create(State(app): State<App>, Form(form): Form<Offer>) -> Web {
    let code = form.code.trim().to_ascii_uppercase();
    if !(code.is_empty()
        || (3..=32).contains(&code.len())
            && code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
    {
        return Err(invalid("优惠码需为 3 至 32 位字母、数字或短横线"));
    }
    let amount = db::cents(&form.amount).ok_or(invalid("请输入有效的减免金额"))?;
    let start = local(&form.starts)?;
    let end = local(&form.ends)?;
    if end <= start {
        return Err(invalid("结束时间应晚于开始时间"));
    }
    let slug = (!form.slug.is_empty()).then_some(form.slug);
    if let Some(slug) = &slug {
        let product = app.product(slug).await?.ok_or(MISSING)?;
        if amount >= product.price_cents {
            return Err(invalid("减免金额必须小于原价"));
        }
    } else if code.is_empty() {
        return Err(invalid("限时促销需要指定商品"));
    }
    let mut tx = app.pool.begin().await?;
    let id:i64=sqlx::query_scalar("INSERT INTO promotions(slug,code,discount,starts,ends) VALUES($1,nullif($2,''),$3,to_timestamp($4::bigint),to_timestamp($5::bigint)) RETURNING id")
        .bind(slug).bind(&code).bind(amount).bind(start).bind(end).fetch_one(&mut *tx).await?;
    audit(
        &mut tx,
        if code.is_empty() {
            "新增限时促销"
        } else {
            "新增优惠码"
        },
        &format!("#{id}"),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/promotions").into_response())
}
#[derive(Deserialize)]
pub struct Toggle {
    enabled: bool,
}
pub async fn toggle(State(app): State<App>, Path(id): Path<i64>, Form(input): Form<Toggle>) -> Web {
    let mut tx = app.pool.begin().await?;
    sqlx::query("UPDATE promotions SET enabled=$2 WHERE id=$1 RETURNING id")
        .bind(id)
        .bind(input.enabled)
        .fetch_one(&mut *tx)
        .await?;
    audit(
        &mut tx,
        if input.enabled {
            "启用促销"
        } else {
            "停用促销"
        },
        &format!("#{id}"),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/promotions").into_response())
}
