use crate::{App, MISSING, Web, admin::audit, db::Product, invalid};
use axum::{
    extract::{Multipart, Path, State},
    http::header,
    response::{IntoResponse, Redirect},
};
use pulldown_cmark::{Event, Parser, Tag, TagEnd, html};
use serde_json::json;
use std::io::Cursor;

// Only render formatting. Do not pass through raw HTML, embedded resources or link targets.
pub fn rich(source: &str) -> String {
    let mut output = String::new();
    let events = Parser::new(source).filter(|e| {
        !matches!(
            e,
            Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::Link { .. } | Tag::Image { .. })
                | Event::End(TagEnd::Link | TagEnd::Image)
        )
    });
    html::push_html(&mut output, events);
    output
}
pub fn questions(source: &str) -> Vec<(&str, &str)> {
    source
        .lines()
        .filter_map(|s| s.split_once('|'))
        .map(|(q, a)| (q.trim(), a.trim()))
        .filter(|(q, a)| !q.is_empty() && !a.is_empty())
        .collect()
}
pub fn structured(item: &Product, origin: &str, available: bool) -> String {
    let url = format!("{origin}/products/{}", item.slug);
    let mut product = json!({"@type":"Product","name":item.name,"sku":item.slug,"url":url,"description":item.description(),
        "offers":{"@type":"Offer","url":url,"priceCurrency":"CNY","price":item.price(),"availability":if available {"https://schema.org/InStock"} else {"https://schema.org/OutOfStock"}}});
    if !item.revision.is_empty() {
        product["image"] = json!(format!("{origin}/covers/{}/{}", item.slug, item.revision));
    }
    let mut graph = vec![product];
    let faq = questions(&item.faq);
    if !faq.is_empty() {
        graph.push(json!({"@type":"FAQPage","mainEntity":faq.iter().map(|(q,a)|json!({"@type":"Question","name":q,"acceptedAnswer":{"@type":"Answer","text":a}})).collect::<Vec<_>>()}));
    }
    script_json(json!({"@context":"https://schema.org","@graph":graph}))
}
pub fn script_json(data: serde_json::Value) -> String {
    data.to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}
fn normalize(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(5000);
    limits.max_image_height = Some(5000);
    limits.max_alloc = Some(100 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let mut out = Cursor::new(Vec::new());
    image
        .thumbnail(1280, 1280)
        .to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some(out.into_inner())
}
pub async fn photo(mut form: Multipart) -> Web<Vec<u8>> {
    let field = form
        .next_field()
        .await
        .map_err(|_| invalid("无法读取封面"))?
        .ok_or(invalid("请选择图片"))?;
    let data = field.bytes().await.map_err(|_| invalid("图片过大"))?;
    if data.len() > 5 * 1024 * 1024 {
        return Err(invalid("图片不能超过 5 MiB"));
    }
    let image = tokio::task::spawn_blocking(move || normalize(&data))
        .await
        .ok()
        .flatten()
        .ok_or(invalid("请使用 5000 像素以内的 JPG、PNG 或 WebP 图片"))?;
    Ok(image)
}
pub async fn upload(State(app): State<App>, Path(slug): Path<String>, form: Multipart) -> Web {
    let image = photo(form).await?;
    let mut tx = app.pool.begin().await?;
    let changed = sqlx::query("INSERT INTO covers(slug,revision,content) SELECT slug,$2,$3 FROM products WHERE slug=$1 ON CONFLICT(slug) DO UPDATE SET revision=excluded.revision,content=excluded.content")
        .bind(&slug).bind(crate::security::token()).bind(image).execute(&mut *tx).await?.rows_affected();
    if changed == 0 {
        return Err(MISSING);
    }
    audit(&mut tx, "上传商品封面", &slug).await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/admin/products/{slug}#photo")).into_response())
}
pub async fn clear(State(app): State<App>, Path(slug): Path<String>) -> Web {
    let mut tx = app.pool.begin().await?;
    sqlx::query("DELETE FROM covers WHERE slug=$1")
        .bind(&slug)
        .execute(&mut *tx)
        .await?;
    audit(&mut tx, "恢复默认封面", &slug).await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/admin/products/{slug}#photo")).into_response())
}
pub async fn cover(State(app): State<App>, Path((slug, rev)): Path<(String, String)>) -> Web {
    let data:Vec<u8>=sqlx::query_scalar("SELECT content FROM covers JOIN products USING(slug) WHERE slug=$1 AND revision=$2 AND published").bind(slug).bind(rev).fetch_one(&app.pool).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}
pub async fn preview(State(app): State<App>, Path(slug): Path<String>) -> Web {
    let data: Vec<u8> = sqlx::query_scalar("SELECT content FROM covers WHERE slug=$1")
        .bind(slug)
        .fetch_one(&app.pool)
        .await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], data).into_response())
}
