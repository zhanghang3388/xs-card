use super::*;
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Filter {
    batch: String,
    status: String,
    p: i64,
}
#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    batch: String,
    status: String,
    created: String,
    reference: String,
}
#[derive(sqlx::FromRow)]
struct Batch {
    batch: String,
    total: i64,
    available: i64,
    disabled: i64,
}
#[derive(Template)]
#[template(path = "admin/cards.html")]
struct Inventory {
    item: Product,
    rows: Vec<Row>,
    batches: Vec<Batch>,
    filter: Filter,
    more: bool,
}
pub async fn list(
    State(app): State<App>,
    Path(slug): Path<String>,
    Query(mut filter): Query<Filter>,
) -> Web {
    let item = app
        .product(&slug)
        .await?
        .filter(|p| p.kind == "card")
        .ok_or(MISSING)?;
    filter.p = filter.p.clamp(1, 1000000);
    let batches=sqlx::query_as("SELECT batch,count(*) AS total,count(*) FILTER(WHERE sold_at IS NULL AND reserved_for IS NULL AND disabled_at IS NULL) AS available,count(disabled_at) AS disabled FROM cards WHERE slug=$1 GROUP BY batch ORDER BY max(id) DESC").bind(&slug).fetch_all(&app.pool).await?;
    let mut rows=sqlx::query_as("SELECT * FROM (SELECT c.id,c.batch,coalesce(o.number,c.reserved_for,'') AS reference,to_char(c.created_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI') AS created,
        CASE WHEN c.sold_at IS NOT NULL THEN '已交付' WHEN c.reserved_for IS NOT NULL THEN '已预留' WHEN c.disabled_at IS NOT NULL THEN '已停用' ELSE '可用' END AS status
        FROM cards c LEFT JOIN orders o ON o.card_id=c.id WHERE c.slug=$1 AND ($2='' OR c.batch=$2)) r WHERE ($3='' OR status=$3) ORDER BY id DESC LIMIT 31 OFFSET $4")
        .bind(&slug).bind(&filter.batch).bind(&filter.status).bind((filter.p-1)*30).fetch_all(&app.pool).await?;
    let more = rows.len() > 30;
    rows.truncate(30);
    Ok(page(Inventory {
        item,
        rows,
        batches,
        filter,
        more,
    }))
}
#[derive(Deserialize)]
pub struct Action {
    id: Option<i64>,
    batch: Option<String>,
    disabled: bool,
}
pub async fn adjust(
    State(app): State<App>,
    Path(slug): Path<String>,
    Form(action): Form<Action>,
) -> Web {
    let target = match (&action.id, &action.batch) {
        (Some(id), None) => format!("卡密 #{id}"),
        (None, Some(batch)) if !batch.is_empty() => format!("批次 {batch}"),
        _ => return Err(invalid("请指定卡密或批次")),
    };
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT slug FROM products WHERE slug=$1 AND kind='card' FOR UPDATE")
        .bind(&slug)
        .fetch_one(&mut *tx)
        .await?;
    let n=sqlx::query("UPDATE cards SET disabled_at=CASE WHEN $4 THEN now() END WHERE slug=$1 AND (id=$2 OR batch=$3) AND sold_at IS NULL AND reserved_for IS NULL AND (disabled_at IS NULL)=$4")
        .bind(&slug).bind(action.id).bind(action.batch).bind(action.disabled).execute(&mut *tx).await?.rows_affected();
    if n == 0 {
        return Err(invalid("无可操作库存，已预留或已交付的卡密不能修改"));
    }
    audit(
        &mut tx,
        &format!("{} {n} 张", if action.disabled { "停用" } else { "恢复" }),
        &format!("{slug} · {target}"),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/admin/stock/{slug}/cards")).into_response())
}
