use crate::{App, Web, content, invalid, security::token};
use axum::{
    extract::{Path, State},
    http::header,
    response::IntoResponse,
};
use sqlx::{Postgres, Transaction};

pub const LIMIT: usize = 9;
pub const FORM_LIMIT: usize = ((LIMIT + 1) * 5 + 1) * 1024 * 1024;

#[derive(sqlx::FromRow)]
pub struct Image {
    // Markdown refers to the number, which stays with the image when it moves.
    pub number: i32,
    pub revision: String,
}

async fn images(conn: &mut sqlx::PgConnection, slug: &str) -> sqlx::Result<Vec<Image>> {
    sqlx::query_as("SELECT number,revision FROM product_images WHERE slug=$1 ORDER BY position")
        .bind(slug)
        .fetch_all(conn)
        .await
}

pub async fn list(app: &App, slug: &str) -> Web<Vec<Image>> {
    let mut conn = app.pool.acquire().await?;
    Ok(images(&mut conn, slug).await?)
}

pub struct Upload {
    pub content: Vec<u8>,
    pub thumbnail: Vec<u8>,
}

// The product row is already locked by the parent save. Only an explicit order
// can remove photos. A plain file input appends to the existing list.
pub async fn save(
    tx: &mut Transaction<'_, Postgres>,
    slug: &str,
    order: Option<&str>,
    base: &str,
    uploads: Vec<Upload>,
) -> Web<()> {
    if order.is_none() && uploads.is_empty() {
        return Ok(());
    }
    let saved = images(tx, slug).await?;
    let current: Vec<_> = saved.iter().map(|img| img.number).collect();
    let mut numbers = Vec::new();
    if let Some(order) = order {
        let revisions = saved
            .iter()
            .map(|img| img.revision.as_str())
            .collect::<Vec<_>>();
        if base != revisions.join(",") {
            return Err(invalid("商品图片已在其他窗口修改，请刷新后重试"));
        }
        for value in order.split(',').filter(|v| !v.is_empty()) {
            let number = value.parse::<i32>().map_err(|_| invalid("图片编号无效"))?;
            if number <= 0 || numbers.contains(&number) || numbers.len() >= LIMIT {
                return Err(invalid("商品图片数量或编号不正确"));
            }
            numbers.push(number);
        }
    } else {
        numbers.clone_from(&current);
        for _ in &uploads {
            let next = numbers
                .iter()
                .max()
                .copied()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or(invalid("图片编号无效"))?;
            numbers.push(next);
        }
    }
    if numbers.len() > LIMIT
        || numbers.iter().filter(|n| !current.contains(n)).count() != uploads.len()
    {
        return Err(invalid("请检查商品图片的数量和顺序"));
    }
    if current == numbers {
        return Ok(());
    }
    sqlx::query("DELETE FROM product_images WHERE slug=$1 AND NOT (number=ANY($2))")
        .bind(slug)
        .bind(&numbers)
        .execute(&mut **tx)
        .await?;
    let mut files = uploads.into_iter();
    for (pos, number) in numbers.into_iter().enumerate() {
        if current.contains(&number) {
            sqlx::query("UPDATE product_images SET position=$3 WHERE slug=$1 AND number=$2")
                .bind(slug)
                .bind(number)
                .bind(pos as i32)
                .execute(&mut **tx)
                .await?;
        } else {
            let file = files.next().ok_or(invalid("缺少商品图片"))?;
            sqlx::query("INSERT INTO product_images(slug,number,revision,position,content,thumbnail) VALUES ($1,$2,$3,$4,$5,$6)")
                .bind(slug).bind(number).bind(token()).bind(pos as i32)
                .bind(file.content).bind(file.thumbnail).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

async fn serve(app: App, revision: String, admin: bool, small: bool) -> Web {
    let bytes: Vec<u8> = sqlx::query_scalar(
        "SELECT CASE WHEN $3 THEN thumbnail ELSE content END
         FROM product_images i JOIN products p USING(slug)
         WHERE i.revision=$1 AND ($2 OR p.published)",
    )
    .bind(revision)
    .bind(admin)
    .bind(small)
    .fetch_one(&app.pool)
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, content::cover_type(&bytes)),
            (
                header::CACHE_CONTROL,
                if admin {
                    "private, no-store"
                } else {
                    "public, max-age=3600"
                },
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

pub async fn photo(State(app): State<App>, Path(rev): Path<String>) -> Web {
    serve(app, rev, false, false).await
}

pub async fn thumb(State(app): State<App>, Path(rev): Path<String>) -> Web {
    serve(app, rev, false, true).await
}

pub async fn preview(State(app): State<App>, Path(rev): Path<String>) -> Web {
    serve(app, rev, true, false).await
}
