use super::*;
use crate::catalog::{CategoryShortcut, SHORTCUT_ICONS};
use std::collections::HashMap;
#[derive(sqlx::FromRow, Clone)]
pub struct Block {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub caption: String,
    pub button: String,
    pub destination: String,
    pub position: i32,
    pub enabled: bool,
    pub revision: String,
}
impl Block {
    fn name(&self) -> &str {
        match self.kind.as_str() {
            "pick" => "推荐商品",
            "slide" => "轮播图",
            _ => "导航",
        }
    }
}
const SOURCE: &str =
    "SELECT id,kind,title,caption,button,destination,position,enabled,revision FROM homepage";
pub async fn live(app: &App, kind: &str) -> Web<Vec<Block>> {
    Ok(sqlx::query_as(&format!("{SOURCE} WHERE kind=$1 AND enabled AND (destination IN ('/','/help','/orders','/guides')
 OR EXISTS(SELECT 1 FROM products WHERE published AND '/products/'||slug=destination)
 OR EXISTS(SELECT 1 FROM guides WHERE published AND '/guides/'||slug=destination)
 OR EXISTS(SELECT 1 FROM categories WHERE '/categories/'||slug=destination)) ORDER BY position,id LIMIT 5"))
 .bind(kind).fetch_all(&app.pool).await?)
}
#[derive(Template)]
#[template(path = "admin/design.html")]
struct Design {
    rows: Vec<Block>,
    products: Vec<Product>,
    links: Vec<(String, String)>,
    notice: String,
    shortcuts: Vec<CategoryShortcut>,
    icons: &'static [(&'static str, &'static str)],
}
pub async fn list(State(app): State<App>) -> Web {
    let links=sqlx::query_as("SELECT '/categories/'||slug,name FROM categories UNION ALL SELECT '/guides/'||slug,title FROM guides WHERE published ORDER BY 1").fetch_all(&app.pool).await?;
    Ok(page(Design {
        rows: sqlx::query_as(&format!("{SOURCE} ORDER BY kind,position,id"))
            .fetch_all(&app.pool)
            .await?,
        products: app.products(false).await?,
        links,
        notice: app.shop().await?.notice,
        shortcuts: app.shortcuts(&app.groups().await?).await?,
        icons: SHORTCUT_ICONS,
    }))
}

pub async fn save_shortcuts(
    State(app): State<App>,
    Form(mut fields): Form<HashMap<String, String>>,
) -> Web {
    let mut links = app.shortcuts(&app.groups().await?).await?;
    for link in &mut links {
        let target = &link.target;
        let mut take = |field: &str| {
            fields
                .remove(&format!("{field}.{target}"))
                .ok_or_else(|| invalid("分类列表已变化，请刷新页面后重试"))
        };
        link.title = take("title")?.trim().to_owned();
        link.icon = take("icon")?;
        link.position = take("position")?
            .parse()
            .map_err(|_| invalid("快捷分类顺序必须是整数"))?;
        link.enabled = fields.remove(&format!("enabled.{target}")).is_some();
        if link.title.chars().count() > 16
            || link.title.chars().any(char::is_control)
            || !SHORTCUT_ICONS.iter().any(|(id, _)| *id == link.icon)
        {
            return Err(invalid("请检查快捷分类名称和图标"));
        }
    }
    if !fields.is_empty() {
        return Err(invalid("存在未知分类，请刷新页面后重试"));
    }
    let mut tx = app.pool.begin().await?;
    let mut query = sqlx::QueryBuilder::new(
        "INSERT INTO category_shortcuts (target, title, icon, position, enabled) ",
    );
    query.push_values(&links, |mut row, link| {
        row.push_bind(&link.target)
            .push_bind(&link.title)
            .push_bind(&link.icon)
            .push_bind(link.position)
            .push_bind(link.enabled);
    });
    query.push(" ON CONFLICT (target) DO UPDATE SET title=EXCLUDED.title, icon=EXCLUDED.icon, position=EXCLUDED.position, enabled=EXCLUDED.enabled")
        .build().execute(&mut *tx).await?;
    let count = links.iter().filter(|link| link.enabled).count();
    audit(&mut tx, "更新快捷分类", &format!("显示 {count} 项")).await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/design#shortcuts").into_response())
}
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Input {
    id: i64,
    kind: String,
    title: String,
    caption: String,
    button: String,
    destination: String,
    position: i32,
}
pub async fn save(State(app): State<App>, Form(mut f): Form<Input>) -> Web {
    let mut tx = app.pool.begin().await?;
    if f.kind == "notice" {
        if f.caption.chars().count() > 200 || f.caption.chars().any(char::is_control) {
            return Err(invalid("请检查公告内容"));
        }
        sqlx::query("UPDATE settings SET notice=$1")
            .bind(f.caption.trim())
            .execute(&mut *tx)
            .await?;
    } else {
        let product: Option<String> = sqlx::query_scalar(
            "SELECT name FROM products WHERE published AND '/products/'||slug=$1",
        )
        .bind(&f.destination)
        .fetch_optional(&mut *tx)
        .await?;
        if f.kind=="pick" {f.title=product.ok_or(invalid("请选择已上架商品"))?;}
    else if !matches!(f.kind.as_str(),"slide"|"nav") || product.is_none() && !matches!(f.destination.as_str(),"/"|"/help"|"/guides"|"/orders") && !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM categories WHERE '/categories/'||slug=$1 UNION ALL SELECT 1 FROM guides WHERE published AND '/guides/'||slug=$1)").bind(&f.destination).fetch_one(&mut *tx).await?{return Err(invalid("请选择有效的站内页面"));}
        if f.title.trim().is_empty()
            || f.kind == "nav" && f.title.chars().count() > 6
            || f.kind == "slide"
                && (f.title.chars().count() > 30
                    || f.caption.chars().count() > 90
                    || f.button.trim().is_empty()
                    || f.button.chars().count() > 10)
        {
            return Err(invalid("请检查标题、说明和按钮文案"));
        }
        let sql = if f.id == 0 {
            "INSERT INTO homepage(kind,title,caption,button,destination,position) VALUES($1,$2,$3,$4,$5,$6) RETURNING id"
        } else {
            "UPDATE homepage SET title=$2,caption=$3,button=$4,destination=$5,position=$6 WHERE kind=$1 AND id=$7 RETURNING id"
        };
        let query = sqlx::query(sql)
            .bind(&f.kind)
            .bind(f.title.trim())
            .bind(f.caption.trim())
            .bind(f.button.trim())
            .bind(&f.destination)
            .bind(f.position);
        let query = if f.id == 0 { query } else { query.bind(f.id) };
        query.fetch_one(&mut *tx).await?;
    }
    finish(tx, "更新首页", &f.kind).await
}
async fn finish(mut tx: Transaction<'_, Postgres>, event: &str, subject: &str) -> Web {
    audit(&mut tx, event, subject).await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/design").into_response())
}
#[derive(Deserialize)]
pub struct Action {
    op: String,
}
pub async fn action(State(app): State<App>, Path(id): Path<i64>, Form(f): Form<Action>) -> Web {
    let mut tx = app.pool.begin().await?;
    let (sql, label) = match f.op.as_str() {
        "toggle" => (
            "UPDATE homepage SET enabled=NOT enabled WHERE id=$1 RETURNING id",
            "切换首页展示",
        ),
        "delete" => (
            "DELETE FROM homepage WHERE id=$1 RETURNING id",
            "移除首页内容",
        ),
        _ => return Err(MISSING),
    };
    sqlx::query(sql).bind(id).fetch_one(&mut *tx).await?;
    finish(tx, label, &id.to_string()).await
}
pub async fn upload(
    State(app): State<App>,
    Path(id): Path<i64>,
    form: axum::extract::Multipart,
) -> Web {
    let bytes = crate::content::Picture::Banner.required(form).await?;
    let mut tx = app.pool.begin().await?;
    sqlx::query(
        "UPDATE homepage SET photo=$2,revision=$3 WHERE id=$1 AND kind='slide' RETURNING id",
    )
    .bind(id)
    .bind(bytes)
    .bind(token())
    .fetch_one(&mut *tx)
    .await?;
    finish(tx, "上传轮播图", &id.to_string()).await
}
pub async fn photo(State(app): State<App>, Path((id, revision)): Path<(i64, String)>) -> Web {
    if !live(&app, "slide")
        .await?
        .iter()
        .any(|b| b.id == id && b.revision == revision)
    {
        return Err(MISSING);
    }
    let data: Vec<u8> = sqlx::query_scalar(
        "SELECT photo FROM homepage WHERE id=$1 AND enabled AND revision=$2 AND photo IS NOT NULL",
    )
    .bind(id)
    .bind(revision)
    .fetch_one(&app.pool)
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}
