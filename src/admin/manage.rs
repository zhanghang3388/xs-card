use super::*;
use crate::content::Picture;
use crate::gallery;
use axum::extract::{FromRequest, Multipart, Request};
use serde::de::DeserializeOwned;

#[derive(Template)]
#[template(path = "admin/products.html")]
struct List {
    items: Vec<Product>,
    q: String,
    stock: bool,
}
async fn listing(app: App, search: Search, stock: bool) -> Web {
    let q = search.q.trim().to_owned();
    let needle = q.to_lowercase();
    let items = app
        .products(true)
        .await?
        .into_iter()
        .filter(|item| {
            [&item.name, &item.slug, &item.category_name]
                .iter()
                .any(|v| v.to_lowercase().contains(&needle))
        })
        .collect();
    Ok(page(List { items, q, stock }))
}
pub async fn list(State(app): State<App>, Query(search): Query<Search>) -> Web {
    listing(app, search, false).await
}
pub async fn stock(State(app): State<App>, Query(search): Query<Search>) -> Web {
    listing(app, search, true).await
}

#[derive(Default)]
struct Pictures {
    main: Option<Vec<u8>>,
    gallery: Vec<gallery::Upload>,
}

// Use the same typed form validation for browser uploads and plain form submissions.
async fn image_form<T: DeserializeOwned>(
    req: Request,
    key: &str,
    picture: Picture,
) -> Web<(T, Pictures)> {
    let multipart = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("multipart/form-data"));
    if !multipart {
        let Form(fields) = Form::from_request(req, &())
            .await
            .map_err(|_| invalid("请检查表单内容"))?;
        return Ok((fields, Pictures::default()));
    }
    let mut form = Multipart::from_request(req, &())
        .await
        .map_err(|_| invalid("无法读取表单"))?;
    let mut fields = Vec::new();
    let mut images = Pictures::default();
    while let Some(part) = form
        .next_field()
        .await
        .map_err(|_| invalid("无法读取表单"))?
    {
        let name = part.name().ok_or(invalid("表单字段无效"))?.to_owned();
        if name == key {
            if images.main.is_some() {
                return Err(invalid("只能上传一张图片"));
            }
            images.main = picture.read(part).await?.map(|file| file.content);
        } else if name == "gallery" && picture == Picture::ProductCover {
            if images.gallery.len() >= gallery::LIMIT {
                return Err(invalid("商品展示图最多 9 张"));
            }
            if let Some(file) = Picture::Gallery.read(part).await? {
                images.gallery.push(file);
            }
        } else {
            if part.file_name().is_some() || fields.len() >= 32 {
                return Err(invalid("表单字段无效"));
            }
            fields.push((
                name,
                part.text().await.map_err(|_| invalid("表单字段无效"))?,
            ));
        }
    }
    let encoded = serde_urlencoded::to_string(fields).map_err(|_| invalid("表单字段无效"))?;
    let fields =
        serde_urlencoded::from_str(&encoded).map_err(|_| invalid("请检查表单内容和顺序"))?;
    Ok((fields, images))
}

#[derive(Template)]
#[template(path = "admin/edit.html")]
struct Edit {
    item: Product,
    groups: Vec<Category>,
    images: Vec<gallery::Image>,
    limit: usize,
}
pub async fn new_product(State(app): State<App>) -> Web {
    Ok(page(Edit {
        item: Product::default(),
        images: Vec::new(),
        limit: gallery::LIMIT,
        groups: app.groups().await?,
    }))
}
pub async fn edit(State(app): State<App>, Path(slug): Path<String>) -> Web {
    Ok(page(Edit {
        item: app.product(&slug).await?.ok_or(MISSING)?,
        images: gallery::list(&app, &slug).await?,
        limit: gallery::LIMIT,
        groups: app.groups().await?,
    }))
}
#[derive(Deserialize)]
struct ProductForm {
    name: String,
    kind: String,
    category: String,
    price: String,
    details: String,
    #[serde(default)]
    rich_text: String,
    #[serde(default)]
    terms: String,
    #[serde(default)]
    meta_title: String,
    #[serde(default)]
    meta_description: String,
    #[serde(default)]
    faq: String,
    #[serde(default)]
    clear_cover: bool,
    gallery_order: Option<String>,
    #[serde(default)]
    gallery_base: String,
    position: i32,
}
pub(super) fn valid_slug(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
}
fn field(value: &str, max: usize) -> Web<&str> {
    let v = value.trim();
    if v.is_empty() || v.chars().count() > max {
        Err(invalid("必填项为空或超出长度限制"))
    } else {
        Ok(v)
    }
}
pub async fn create(State(app): State<App>, req: Request) -> Web {
    save(app, None, req).await
}
pub async fn update(State(app): State<App>, Path(slug): Path<String>, req: Request) -> Web {
    save(app, Some(slug), req).await
}
async fn save(app: App, existing: Option<String>, req: Request) -> Web {
    let (f, images) = image_form::<ProductForm>(req, "photo", Picture::ProductCover).await?;
    let cover = images.main;
    if !matches!(f.kind.as_str(), "card" | "file") {
        return Err(invalid("商品交付方式不正确"));
    }
    let editing = existing.is_some();
    let slug = existing.unwrap_or_else(|| format!("p-{}", hex::encode(random::<12>())));
    if f.clear_cover && (!editing || cover.is_some()) {
        return Err(invalid("请选择上传封面或恢复默认封面"));
    }
    let amount = db::cents(&f.price).ok_or(invalid("价格必须大于零，最多两位小数"))?;
    let mut tx = app.pool.begin().await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM categories WHERE slug=$1)")
        .bind(&f.category)
        .fetch_one(&mut *tx)
        .await?;
    if !exists {
        return Err(invalid("分类不存在"));
    }
    let sql = if editing {
        "UPDATE products SET name=$2,category=$3,price_cents=$4,details=$5,position=$6,
         cover=CASE WHEN cover=left(name,12) THEN left($2,12) ELSE cover END WHERE slug=$1 AND kind=$7"
    } else {
        "INSERT INTO products(slug,name,category,price_cents,details,theme,cover,position,kind,icon) VALUES ($1,$2,$3,$4,$5,'azure',left($2,12),$6,$7,CASE WHEN $7='card' THEN 'key' ELSE 'file' END)"
    };
    let changed = sqlx::query(sql)
        .bind(&slug)
        .bind(field(&f.name, 100)?)
        .bind(&f.category)
        .bind(amount)
        .bind(field(&f.details, 4000)?)
        .bind(f.position)
        .bind(&f.kind)
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() != 1 {
        return Err(invalid("商品不存在或交付类型发生变化"));
    }
    if f.rich_text.chars().count() > 20000
        || f.terms.chars().count() > 2000
        || f.meta_title.chars().count() > 100
        || f.meta_description.chars().count() > 300
        || f.faq.chars().count() > 4000
        || crate::content::questions(&f.faq).len()
            != f.faq.lines().filter(|l| !l.trim().is_empty()).count()
    {
        return Err(invalid("内容过长或问答格式不正确，请按每行 问题|回答 填写"));
    }
    sqlx::query("UPDATE products SET rich_text=$2,terms=$3,meta_title=$4,meta_description=$5,faq=$6 WHERE slug=$1")
        .bind(&slug).bind(f.rich_text.trim()).bind(f.terms.trim()).bind(f.meta_title.trim()).bind(f.meta_description.trim()).bind(f.faq.trim()).execute(&mut *tx).await?;
    if let Some(image) = cover {
        crate::content::save_cover(&mut tx, &slug, image).await?;
    } else if f.clear_cover {
        sqlx::query("DELETE FROM covers WHERE slug=$1")
            .bind(&slug)
            .execute(&mut *tx)
            .await?;
    }
    gallery::save(
        &mut tx,
        &slug,
        f.gallery_order.as_deref(),
        &f.gallery_base,
        images.gallery,
    )
    .await?;
    audit(
        &mut tx,
        if editing {
            "编辑商品"
        } else {
            "创建商品"
        },
        &slug,
    )
    .await?;
    tx.commit().await?;
    Ok(if editing {
        Redirect::to("/admin/products")
    } else {
        Redirect::to(&format!("/admin/stock/{slug}"))
    }
    .into_response())
}
#[derive(Deserialize)]
pub struct Visibility {
    published: bool,
}
pub async fn publish(
    State(app): State<App>,
    Path(slug): Path<String>,
    Form(input): Form<Visibility>,
) -> Web {
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT slug FROM products WHERE slug=$1 FOR UPDATE")
        .bind(&slug)
        .fetch_one(&mut *tx)
        .await?;
    let item: Product = sqlx::query_as("SELECT * FROM storefront WHERE slug=$1")
        .bind(&slug)
        .fetch_one(&mut *tx)
        .await?;
    if input.published && !item.ready() {
        return Err(invalid("请先导入卡密或上传文件，再上架商品"));
    }
    sqlx::query("UPDATE products SET published=$2 WHERE slug=$1")
        .bind(&slug)
        .bind(input.published)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        if input.published {
            "上架商品"
        } else {
            "下架商品"
        },
        &slug,
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/products").into_response())
}

#[derive(Template)]
#[template(path = "admin/categories.html")]
struct Categories {
    groups: Vec<Category>,
}
pub async fn categories(State(app): State<App>) -> Web {
    Ok(page(Categories {
        groups: app.groups().await?,
    }))
}
#[derive(Deserialize)]
struct GroupForm {
    slug: String,
    name: String,
    summary: String,
    position: i32,
    create: bool,
    #[serde(default)]
    clear_icon: bool,
}

pub async fn save_category(State(app): State<App>, req: Request) -> Web {
    let (f, images) = image_form::<GroupForm>(req, "icon", Picture::CategoryIcon).await?;
    let icon = images.main;
    let slug = f.slug.as_str();
    let name = field(&f.name, 50)?;
    let GroupForm {
        summary,
        position,
        create,
        clear_icon: clear,
        ..
    } = f;
    if clear && (create || icon.is_some()) {
        return Err(invalid("请分别执行上传或移除图标"));
    }
    if !valid_slug(slug) || summary.chars().count() > 150 {
        return Err(invalid("分类标识或描述不正确"));
    }
    if create && crate::catalog::SHORTCUTS.iter().any(|c| c.target == slug) {
        return Err(invalid("该标识已用于快捷分类"));
    }
    let mut tx = app.pool.begin().await?;
    let sql = if create {
        "INSERT INTO categories(slug,name,summary,position) VALUES ($1,$2,$3,$4)"
    } else {
        "UPDATE categories SET name=$2,summary=$3,position=$4 WHERE slug=$1"
    };
    if sqlx::query(sql)
        .bind(slug)
        .bind(name)
        .bind(summary.trim())
        .bind(position)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(MISSING);
    }
    if let Some(png) = icon {
        sqlx::query(
            "INSERT INTO category_icons(slug,revision,content) VALUES ($1,$2,$3)
             ON CONFLICT(slug) DO UPDATE SET revision=EXCLUDED.revision,content=EXCLUDED.content",
        )
        .bind(slug)
        .bind(token())
        .bind(png)
        .execute(&mut *tx)
        .await?;
    } else if clear {
        sqlx::query("DELETE FROM category_icons WHERE slug=$1")
            .bind(slug)
            .execute(&mut *tx)
            .await?;
    }
    audit(
        &mut tx,
        if create {
            "新增分类"
        } else {
            "修改分类"
        },
        slug,
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/categories").into_response())
}

#[derive(sqlx::FromRow)]
struct Version {
    id: i64,
    filename: String,
    bytes: i64,
    created: String,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Notice {
    added: Option<usize>,
    skipped: usize,
    uploaded: bool,
}
#[derive(Template)]
#[template(path = "admin/supply.html")]
struct Supply {
    item: Product,
    notice: Notice,
    versions: Vec<Version>,
    sold: i64,
}
pub async fn supply(
    State(app): State<App>,
    Path(slug): Path<String>,
    Query(notice): Query<Notice>,
) -> Web {
    let item = app.product(&slug).await?.ok_or(MISSING)?;
    let versions=sqlx::query_as("SELECT id,filename,coalesce(byte_size,octet_length(content)::bigint) AS bytes,to_char(created_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI') AS created FROM files WHERE slug=$1 ORDER BY id DESC").bind(&slug).fetch_all(&app.pool).await?;
    let sold =
        sqlx::query_scalar("SELECT count(*) FROM cards WHERE slug=$1 AND sold_at IS NOT NULL")
            .bind(&slug)
            .fetch_one(&app.pool)
            .await?;
    Ok(page(Supply {
        item,
        notice,
        versions,
        sold,
    }))
}
#[derive(Deserialize)]
pub struct Codes {
    #[serde(default)]
    batch: String,
    codes: String,
}
pub async fn import(
    State(app): State<App>,
    Path(slug): Path<String>,
    Form(form): Form<Codes>,
) -> Web {
    let codes: Vec<_> = form
        .codes
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if codes.is_empty() || codes.len() > 1000 || codes.iter().any(|s| s.len() > 512) {
        return Err(invalid("一次可导入 1 至 1000 行，每行最多 512 字节"));
    }
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT slug FROM products WHERE slug=$1 AND kind='card' FOR UPDATE")
        .bind(&slug)
        .fetch_one(&mut *tx)
        .await?;
    let batch = if form.batch.trim().is_empty() {
        format!("B-{}", &token()[..10])
    } else {
        field(&form.batch, 40)?.to_owned()
    };
    let mut added = 0;
    for code in &codes {
        added += db::add_card(&mut tx, &app.keys, &slug, code, &batch).await?;
    }
    audit(&mut tx, &format!("导入 {added} 张卡密"), &slug).await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!(
        "/admin/stock/{slug}?added={added}&skipped={}",
        codes.len() - added as usize
    ))
    .into_response())
}
pub async fn upload(
    State(app): State<App>,
    Path(slug): Path<String>,
    mut multipart: Multipart,
) -> Web {
    let field = multipart
        .next_field()
        .await
        .map_err(|_| invalid("无法读取上传内容"))?
        .ok_or(invalid("请选择 ZIP 文件"))?;
    let name = field.file_name().unwrap_or_default().to_owned();
    if !name.to_ascii_lowercase().ends_with(".zip") {
        return Err(invalid("请上传 ZIP 格式文件"));
    }
    if app.product(&slug).await?.is_none_or(|p| p.kind != "file") {
        return Err(MISSING);
    }
    let uploaded = app.storage.upload(field).await?;
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT slug FROM products WHERE slug=$1 AND kind='file' FOR UPDATE")
        .bind(&slug)
        .fetch_one(&mut *tx)
        .await?;
    let filename = if name.len() <= 180
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_ .()（）".contains(c))
    {
        name
    } else {
        format!("{slug}.zip")
    };
    sqlx::query("INSERT INTO files(slug,filename,object_path,store_id,byte_size,sha256) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(&slug)
        .bind(&filename)
        .bind(uploaded.path).bind(uploaded.store).bind(uploaded.size).bind(uploaded.sha)
        .execute(&mut *tx)
        .await?;
    audit(&mut tx, "上传文件版本", &slug).await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/admin/stock/{slug}?uploaded=true")).into_response())
}
