use super::*;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Filter {
    days: i32,
    channel: String,
}
#[derive(sqlx::FromRow)]
struct Day {
    date: String,
    orders: i64,
    amount: i64,
}
#[derive(sqlx::FromRow)]
struct Rank {
    slug: String,
    name: String,
    orders: i64,
    amount: i64,
}
fn yuan(n: &i64) -> String {
    format!("{}.{:02}", n / 100, n % 100)
}
#[derive(Template)]
#[template(path = "admin/reports.html")]
struct Reports {
    days: i32,
    channel: String,
    trend: Vec<Day>,
    rank: Vec<Rank>,
    orders: i64,
    total: i64,
    peak: i64,
    average: i64,
}
impl Reports {
    fn bar(&self, n: &i64) -> i64 {
        if *n == 0 {
            0
        } else {
            (*n as f64 * 100.0 / self.peak as f64).round().max(2.) as i64
        }
    }
}
pub async fn view(State(app): State<App>, Query(q): Query<Filter>) -> Web {
    let days = match q.days {
        7 | 30 | 90 => q.days,
        _ => 30,
    };
    let channel = if q.channel == "demo" { "demo" } else { "epay" };
    let mut tx = app.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let trend:Vec<Day>=sqlx::query_as("WITH dates AS (SELECT (now() AT TIME ZONE 'Asia/Shanghai')::date-i AS day FROM generate_series(0,$1::integer-1) i)
  SELECT to_char(day,'YYYY-MM-DD') AS date,count(c.number) AS orders,coalesce(sum(c.price_cents),0) AS amount
  FROM dates LEFT JOIN checkouts c ON c.channel=$2 AND c.paid_at>=day::timestamp AT TIME ZONE 'Asia/Shanghai'
    AND c.paid_at<(day+1)::timestamp AT TIME ZONE 'Asia/Shanghai' GROUP BY day ORDER BY day")
    .bind(days).bind(channel).fetch_all(&mut *tx).await?;
    let rank=sqlx::query_as("SELECT c.slug,p.name,count(*) AS orders,sum(c.price_cents) AS amount FROM checkouts c JOIN products p USING(slug)
    WHERE channel=$2 AND paid_at>=((now() AT TIME ZONE 'Asia/Shanghai')::date-($1::integer-1))::timestamp AT TIME ZONE 'Asia/Shanghai'
    AND paid_at<((now() AT TIME ZONE 'Asia/Shanghai')::date+1)::timestamp AT TIME ZONE 'Asia/Shanghai'
    GROUP BY c.slug,p.name ORDER BY orders DESC,amount DESC,c.slug LIMIT 10").bind(days).bind(channel).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let total: i64 = trend.iter().map(|d| d.amount).sum();
    let orders: i64 = trend.iter().map(|d| d.orders).sum();
    let peak = trend.iter().map(|d| d.amount).max().unwrap_or(0);
    Ok(page(Reports {
        days,
        channel: channel.into(),
        trend,
        rank,
        orders,
        total,
        peak,
        average: if orders > 0 {
            (total + orders / 2) / orders
        } else {
            0
        },
    }))
}
