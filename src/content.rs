use crate::{App, MISSING, Web, admin::audit, db::Product, invalid};
use axum::{
    extract::{Multipart, Path, State},
    http::header,
    response::{IntoResponse, Redirect},
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use serde_json::json;
use std::io::Cursor;

pub fn rich(source: &str) -> String {
    markdown(source, |_| None)
}

// Only the caller can supply an image URL. Raw HTML and external targets are stripped.
pub fn markdown(source: &str, resolve: impl Fn(i32) -> Option<String>) -> String {
    let mut output = String::new();
    let mut images = Vec::new();
    let parser = Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    );
    let events = parser.filter_map(|mut event| {
        match &mut event {
            Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Start(Tag::Link { .. })
            | Event::End(TagEnd::Link) => return None,
            Event::Start(Tag::Image { dest_url, .. }) => {
                let src = dest_url
                    .strip_prefix('图')
                    .and_then(|n| n.parse::<i32>().ok())
                    .filter(|n| *n > 0)
                    .and_then(&resolve);
                images.push(src.is_some());
                *dest_url = src?.into();
            }
            Event::End(TagEnd::Image) if !images.pop().unwrap_or(false) => return None,
            _ => {}
        }
        Some(event)
    });
    html::push_html(&mut output, events);
    output
}
pub async fn markdown_preview(source: String) -> Web {
    if source.chars().count() > 50000 {
        return Err(invalid("预览内容过长"));
    }
    // The editor resolves these placeholders against its local selection, including unsaved files.
    Ok(axum::response::Html(markdown(&source, |n| Some(format!("photo:{n}")))).into_response())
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

#[derive(Clone, Copy, PartialEq)]
pub enum Picture {
    CategoryIcon,
    ProductCover,
    Gallery,
    Banner,
}

impl Picture {
    fn normalize(self, bytes: &[u8]) -> Option<crate::gallery::Upload> {
        use image::ImageFormat::{Jpeg, Png, WebP};
        let mut reader = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let format = reader.format()?;
        let (max_side, thumbnail) = match self {
            Self::CategoryIcon if format == Png => (2048, 128),
            Self::ProductCover | Self::Gallery | Self::Banner
                if matches!(format, Jpeg | Png | WebP) =>
            {
                (5000, 1280)
            }
            _ => return None,
        };
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(max_side);
        limits.max_image_height = Some(max_side);
        limits.max_alloc = Some(100 * 1024 * 1024);
        reader.limits(limits);
        let mut image = reader.decode().ok()?;
        if image.width().max(image.height()) > thumbnail {
            image = image.thumbnail(thumbnail, thumbnail);
        }
        let png = self != Self::Banner && (format == Png || image.color().has_alpha());
        let encode = |img: &image::DynamicImage| {
            let mut out = Cursor::new(Vec::new());
            if png {
                img.to_rgba8().write_to(&mut out, Png).ok()?;
            } else {
                img.to_rgb8().write_to(&mut out, Jpeg).ok()?;
            }
            Some(out.into_inner())
        };
        let content = encode(&image)?;
        let thumbnail = if self == Self::Gallery {
            if image.width().max(image.height()) > 180 {
                encode(&image.thumbnail(180, 180))?
            } else {
                content.clone()
            }
        } else {
            Vec::new()
        };
        Some(crate::gallery::Upload { content, thumbnail })
    }

    pub async fn read(
        self,
        field: axum::extract::multipart::Field<'_>,
    ) -> Web<Option<crate::gallery::Upload>> {
        let empty_input = field.file_name() == Some("");
        let (limit, size_error, format_error) = match self {
            Self::CategoryIcon => (
                1024 * 1024,
                "图标不能超过 1 MiB",
                "请上传宽高均不超过 2048 像素的有效 PNG 图标",
            ),
            _ => (
                5 * 1024 * 1024,
                "图片不能超过 5 MiB",
                "请使用宽高均不超过 5000 像素的 JPG、PNG 或 WebP 图片",
            ),
        };
        let bytes = field.bytes().await.map_err(|_| invalid(size_error))?;
        if empty_input && bytes.is_empty() {
            return Ok(None);
        }
        if bytes.len() > limit {
            return Err(invalid(size_error));
        }
        let image = tokio::task::spawn_blocking(move || self.normalize(&bytes))
            .await
            .ok()
            .flatten()
            .ok_or(invalid(format_error))?;
        Ok(Some(image))
    }

    pub async fn required(self, mut form: Multipart) -> Web<Vec<u8>> {
        let field = form
            .next_field()
            .await
            .map_err(|_| invalid("无法读取图片"))?
            .ok_or(invalid("请选择图片"))?;
        Ok(self
            .read(field)
            .await?
            .ok_or(invalid("请选择图片"))?
            .content)
    }
}

pub async fn category_icon(
    State(app): State<App>,
    Path((slug, rev)): Path<(String, String)>,
) -> Web {
    let data: Vec<u8> =
        sqlx::query_scalar("SELECT content FROM category_icons WHERE slug=$1 AND revision=$2")
            .bind(slug)
            .bind(rev)
            .fetch_one(&app.pool)
            .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}

pub async fn save_cover(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    slug: &str,
    image: Vec<u8>,
) -> Web<()> {
    let changed = sqlx::query(
        "INSERT INTO covers(slug,revision,content) SELECT slug,$2,$3 FROM products WHERE slug=$1
         ON CONFLICT(slug) DO UPDATE SET revision=excluded.revision,content=excluded.content",
    )
    .bind(slug)
    .bind(crate::security::token())
    .bind(image)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(MISSING);
    }
    Ok(())
}

pub fn cover_type(data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else {
        "image/jpeg"
    }
}

pub async fn upload(State(app): State<App>, Path(slug): Path<String>, form: Multipart) -> Web {
    let image = Picture::ProductCover.required(form).await?;
    let mut tx = app.pool.begin().await?;
    save_cover(&mut tx, &slug, image).await?;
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
            (header::CONTENT_TYPE, cover_type(&data)),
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
    Ok((
        [
            (header::CONTENT_TYPE, cover_type(&data)),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}
