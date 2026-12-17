use super::*;
use crate::{content, shop::Shop};
#[derive(Default, sqlx::FromRow)]
pub struct Guide {
    pub slug: String,
    pub title: String,
    pub summary: String,
    body: String,
    product: String,
    published: bool,
    updated: String,
    first: String,
}
const SOURCE: &str = "SELECT slug,title,summary,body,coalesce(product,'') AS product,published,
 to_char(updated_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD') AS updated,
 coalesce(to_char(published_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD'),'') AS first FROM guides";
async fn find(app: &App, slug: &str, admin: bool) -> Web<Guide> {
    Ok(
        sqlx::query_as(&format!("{SOURCE} WHERE slug=$1 AND ($2 OR published)"))
            .bind(slug)
            .bind(admin)
            .fetch_one(&app.pool)
            .await?,
    )
}
async fn rows(app: &App, admin: bool, slug: Option<&str>) -> Web<Vec<Guide>> {
    Ok(sqlx::query_as(&format!("{SOURCE} WHERE ($1 OR published) AND ($2::text IS NULL OR product=$2) ORDER BY updated_at DESC LIMIT $3"))
    .bind(admin).bind(slug).bind(if slug.is_some(){Some(6_i64)}else{None}).fetch_all(&app.pool).await?)
}
pub async fn related(app: &App, slug: &str) -> Web<Vec<Guide>> {
    rows(app, false, Some(slug)).await
}
#[derive(Template)]
#[template(path = "admin/guides.html")]
struct List {
    items: Vec<Guide>,
}
pub async fn list(State(app): State<App>) -> Web {
    Ok(page(List {
        items: rows(&app, true, None).await?,
    }))
}
#[derive(Template)]
#[template(path = "admin/guide.html")]
struct Editor {
    item: Guide,
    products: Vec<Product>,
}
pub async fn edit(State(app): State<App>, Path(slug): Path<String>) -> Web {
    let item = if slug == "new" {
        Guide::default()
    } else {
        find(&app, &slug, true).await?
    };
    Ok(page(Editor {
        item,
        products: app.products(true).await?,
    }))
}
#[derive(Deserialize)]
pub struct Input {
    slug: String,
    title: String,
    summary: String,
    product: String,
    body: String,
    published: bool,
}
pub async fn save(State(app): State<App>, Path(slug): Path<String>, Form(f): Form<Input>) -> Web {
    if !manage::valid_slug(&f.slug) || f.slug == "new" || slug != "new" && slug != f.slug {
        return Err(invalid("文章标识无效或已更改"));
    }
    for (value, max) in [(&f.title, 100), (&f.summary, 300), (&f.body, 50000)] {
        if value.trim().is_empty() || value.chars().count() > max {
            return Err(invalid("请检查文章标题、摘要和正文长度"));
        }
    }
    let mut tx = app.pool.begin().await?;
    if !f.product.is_empty() {
        sqlx::query("SELECT slug FROM products WHERE slug=$1")
            .bind(&f.product)
            .fetch_one(&mut *tx)
            .await?;
    }
    let sql = if slug == "new" {
        "INSERT INTO guides(slug,title,summary,body,product,published,published_at) VALUES($1,$2,$3,$4,nullif($5,''),$6,CASE WHEN $6 THEN now() END) RETURNING slug"
    } else {
        "UPDATE guides SET title=$2,summary=$3,body=$4,product=nullif($5,''),published=$6,updated_at=now(),published_at=CASE WHEN $6 THEN coalesce(published_at,now()) ELSE published_at END WHERE slug=$1 RETURNING slug"
    };
    sqlx::query(sql)
        .bind(&f.slug)
        .bind(f.title.trim())
        .bind(f.summary.trim())
        .bind(f.body.trim())
        .bind(f.product)
        .bind(f.published)
        .fetch_one(&mut *tx)
        .await?;
    audit(
        &mut tx,
        if f.published {
            "发布文章"
        } else {
            "保存文章草稿"
        },
        &f.slug,
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/guides").into_response())
}
#[derive(Template)]
#[template(path = "guides.html")]
struct Index {
    shop: Shop,
    items: Vec<Guide>,
    origin: String,
}
pub async fn index(State(app): State<App>) -> Web {
    Ok(page(Index {
        shop: app.shop().await?,
        items: rows(&app, false, None).await?,
        origin: app.origin.to_string(),
    }))
}
#[derive(Template)]
#[template(path = "guide.html")]
struct Article {
    shop: Shop,
    item: Guide,
    product: Option<Product>,
    body: String,
    structured: String,
    canonical: String,
}
pub async fn read(State(app): State<App>, Path(slug): Path<String>) -> Web {
    let item = find(&app, &slug, false).await?;
    let product = app.product(&item.product).await?.filter(|p| p.published);
    let canonical = format!("{}/guides/{slug}", app.origin);
    let shop = app.shop().await?;
    let structured = content::script_json(
        serde_json::json!({"@context":"https://schema.org","@type":"Article","headline":item.title,"description":item.summary,"url":canonical,"datePublished":item.first,"dateModified":item.updated,"author":{"@type":"Organization","name":shop.shop_name}}),
    );
    Ok(page(Article {
        shop,
        body: content::rich(&item.body),
        item,
        product,
        structured,
        canonical,
    }))
}
