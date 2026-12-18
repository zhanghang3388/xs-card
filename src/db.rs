use crate::{
    catalog,
    security::{self, Keys},
};
use sqlx::{
    PgPool, Postgres, Transaction,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{path::PathBuf, sync::Arc};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
#[derive(Clone)]
pub struct App {
    pub pool: PgPool,
    pub keys: Arc<Keys>,
    pub demo: bool,
    pub trusted_proxy: Option<std::net::IpAddr>,
    pub mail: Arc<crate::mail::Mail>,
    pub origin: Arc<str>,
    pub storage: crate::storage::Storage,
    pub epay: Option<Arc<crate::epay::Keys>>,
}

pub fn cents(value: &str) -> Option<i32> {
    let (main, fraction) = value.trim().split_once('.').unwrap_or((value.trim(), ""));
    if main.is_empty()
        || fraction.len() > 2
        || !main
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let total = main
        .parse::<i32>()
        .ok()?
        .checked_mul(100)?
        .checked_add(format!("{fraction:0<2}").parse().ok()?)?;
    (total > 0).then_some(total)
}
pub fn price(value: i32) -> String {
    format!("{}.{:02}", value / 100, value % 100)
}

pub(super) fn local_options() -> Result<PgConnectOptions, Error> {
    let pw = std::fs::read_to_string(".local/pg-password")
        .map_err(|_| "Run scripts/dev-db.ps1 first or set DATABASE_URL")?;
    Ok(PgConnectOptions::new()
        .host("127.0.0.1")
        .port(55439)
        .username("xsdev")
        .database("postgres")
        .password(pw.trim()))
}

pub async fn connect() -> Result<App, Error> {
    let origin: Arc<str> = crate::seo::public_origin()?.into();
    let epay = crate::epay::Keys::load()?;
    let storage = crate::storage::Storage::load()?;
    let root = PathBuf::from(".local");
    std::fs::create_dir_all(&root)?;
    let (options, local) = match std::env::var("DATABASE_URL") {
        Ok(url) => (url.parse::<PgConnectOptions>()?, false),
        Err(std::env::VarError::NotPresent) => (local_options()?, true),
        Err(err) => return Err(err.into()),
    };
    // Never silently enable free fulfillment on an explicitly configured database.
    let demo = match std::env::var("XS_DEMO") {
        Ok(value) => value == "1",
        Err(std::env::VarError::NotPresent) => local,
        Err(err) => return Err(err.into()),
    };
    let demo = demo && !origin.starts_with("https://");
    let trusted_proxy = std::env::var("XS_PROXY_IP")
        .ok()
        .map(|value| value.parse())
        .transpose()?;
    let mail = crate::mail::Mail::load(demo)?;
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(833451)")
        .execute(&mut *tx)
        .await?;
    let expected: Option<Vec<u8>> = sqlx::query_scalar("SELECT key_check FROM settings")
        .fetch_optional(&mut *tx)
        .await?;
    let keys = Keys::load(&root.join("store.key"), expected.is_none())?;
    let check = keys.seal("settings", "XS CARD");
    if let Some(expected) = expected {
        if keys.open("settings", &expected).as_deref() != Some("XS CARD") {
            return Err("Invalid .local/store.key".into());
        }
    } else {
        let password_path = root.join("admin-initial.txt");
        if !password_path.exists() {
            security::write_secret(&password_path, &security::token())?;
        }
        let password = std::fs::read_to_string(password_path)?;
        if password.trim().len() < 12 {
            return Err("Invalid initial admin password".into());
        }
        sqlx::query("INSERT INTO settings (password_hash,key_check) VALUES ($1,$2)")
            .bind(security::password_hash(password.trim()))
            .bind(check)
            .execute(&mut *tx)
            .await?;
        if demo {
            seed(&mut tx, &keys, local).await?;
        }
    }
    tx.commit().await?;
    Ok(App {
        pool,
        keys: Arc::new(keys),
        demo,
        trusted_proxy,
        mail,
        origin,
        storage,
        epay,
    })
}

pub async fn add_card(
    tx: &mut Transaction<'_, Postgres>,
    keys: &Keys,
    slug: &str,
    code: &str,
    batch: &str,
) -> sqlx::Result<u64> {
    Ok(sqlx::query("INSERT INTO cards(slug,ciphertext,fingerprint,batch) VALUES ($1,$2,$3,$4) ON CONFLICT(fingerprint) DO NOTHING")
        .bind(slug).bind(keys.seal(slug,code)).bind(keys.fingerprint(code)).bind(batch).execute(&mut **tx).await?.rows_affected())
}

async fn seed(tx: &mut Transaction<'_, Postgres>, keys: &Keys, local: bool) -> Result<(), Error> {
    // New installations have an empty catalogue. Local demo assets are optional.
    let path = std::path::Path::new("samples/catalog.json");
    if path.is_file() {
        let groups = serde_json::from_slice(&std::fs::read(path)?)?;
        import_catalog(tx, keys, groups, |slug| {
            std::fs::read(format!("samples/{slug}.zip"))
        })
        .await?;
    }
    if local && std::path::Path::new(".local/demo-orders.sqlite3").is_file() {
        for order in legacy_orders()? {
            sqlx::query("INSERT INTO orders(number,owner_hash,slug,name,price_cents,legacy_card,legacy_file) VALUES ($1,$2,$3,$4,$5,$6,$7)")
                .bind(order.number).bind(security::digest(&order.buyer)).bind(&order.slug).bind(order.name).bind(cents(&order.price).ok_or("Bad legacy price")?).bind(order.card.map(|v|keys.seal(&order.slug,&v))).bind(order.file).execute(&mut **tx).await?;
        }
    }
    Ok(())
}
pub(super) async fn import_catalog(
    tx: &mut Transaction<'_, Postgres>,
    keys: &Keys,
    groups: Vec<catalog::Section>,
    load_file: impl Fn(&str) -> std::io::Result<Vec<u8>>,
) -> Result<(), Error> {
    let mut number = 100000;
    for (group_pos, group) in groups.into_iter().enumerate() {
        sqlx::query("INSERT INTO categories VALUES ($1,$2,$3,$4)")
            .bind(&group.slug)
            .bind(group.name)
            .bind(group.summary)
            .bind(group_pos as i32 * 10)
            .execute(&mut **tx)
            .await?;
        for (pos, item) in group.items.into_iter().enumerate() {
            number += 1;
            let amount = cents(&item.price).ok_or("Bad seed price")?;
            sqlx::query("INSERT INTO products(slug,category,name,cover,icon,theme,price_cents,details,kind,published,position) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,true,$10)")
                .bind(&item.slug).bind(&group.slug).bind(&item.name).bind(item.cover).bind(item.icon).bind(item.theme).bind(amount).bind(item.details).bind(if item.stock.is_some(){"card"}else{"file"}).bind(pos as i32*10).execute(&mut **tx).await?;
            let mut file_id: Option<i64> = None;
            let mut sample_card = None;
            if let Some(count) = item.stock {
                for _ in 0..count {
                    let code = security::token();
                    add_card(
                        tx,
                        keys,
                        &item.slug,
                        &format!(
                            "DEMO-{}-{}-{}-{}",
                            &code[..4],
                            &code[4..8],
                            &code[8..12],
                            &code[12..16]
                        ),
                        "初始库存",
                    )
                    .await?;
                }
                sample_card = Some(keys.seal(&item.slug, &format!("DEMO-XS{number}-TEST")));
            } else {
                if item.slug.is_empty()
                    || !item
                        .slug
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                {
                    return Err("Invalid local file slug".into());
                }
                let bytes = load_file(&item.slug)?;
                file_id = Some(
                    sqlx::query_scalar(
                        "INSERT INTO files(slug,filename,content) VALUES ($1,$2,$3) RETURNING id",
                    )
                    .bind(&item.slug)
                    .bind(format!("{}-sample.zip", item.slug))
                    .bind(bytes)
                    .fetch_one(&mut **tx)
                    .await?,
                );
            }
            sqlx::query("INSERT INTO orders(number,public_sample,slug,name,price_cents,file_id,legacy_card) VALUES($1,true,$2,$3,$4,$5,$6)")
                .bind(format!("XS{number}")).bind(&item.slug).bind(&item.name).bind(amount).bind(file_id).bind(sample_card).execute(&mut **tx).await?;
        }
    }
    Ok(())
}
struct Legacy {
    number: String,
    buyer: String,
    slug: String,
    name: String,
    price: String,
    card: Option<String>,
    file: Option<Vec<u8>>,
}
fn legacy_orders() -> rusqlite::Result<Vec<Legacy>> {
    let conn = rusqlite::Connection::open_with_flags(
        ".local/demo-orders.sqlite3",
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let mut stmt=conn.prepare("SELECT number,buyer,slug,name,price,card,file FROM demo_orders WHERE buyer<>'public-sample' ORDER BY rowid")?;
    stmt.query_map([], |row| {
        Ok(Legacy {
            number: row.get(0)?,
            buyer: row.get(1)?,
            slug: row.get(2)?,
            name: row.get(3)?,
            price: row.get(4)?,
            card: row.get(5)?,
            file: row.get(6)?,
        })
    })?
    .collect()
}

#[derive(sqlx::FromRow, Clone, Default)]
pub struct Product {
    pub slug: String,
    pub category: String,
    pub name: String,
    pub cover: String,
    pub theme: String,
    pub icon: String,
    pub details: String,
    pub price_cents: i32,
    pub stock: Option<i64>,
    pub kind: String,
    pub published: bool,
    pub file_id: Option<i64>,
    pub position: i32,
    pub category_name: String,
    pub rich_text: String,
    pub terms: String,
    pub meta_title: String,
    pub meta_description: String,
    pub faq: String,
    pub revision: String,
    pub sale_cents: i32,
}
impl Product {
    pub fn price(&self) -> String {
        price(self.price_cents - self.sale_cents)
    }
    pub fn original(&self) -> String {
        price(self.price_cents)
    }
    pub fn title(&self) -> &str {
        if self.meta_title.is_empty() {
            &self.name
        } else {
            &self.meta_title
        }
    }
    pub fn description(&self) -> &str {
        if self.meta_description.is_empty() {
            &self.details
        } else {
            &self.meta_description
        }
    }
    pub fn questions(&self) -> Vec<(&str, &str)> {
        crate::content::questions(&self.faq)
    }
    pub fn ready(&self) -> bool {
        self.stock.is_some_and(|n| n > 0) || self.file_id.is_some()
    }
}
#[derive(sqlx::FromRow)]
pub struct Category {
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub position: i32,
    pub icon_url: Option<String>,
}
impl App {
    pub async fn groups(&self) -> sqlx::Result<Vec<Category>> {
        sqlx::query_as(
            "SELECT c.*, '/category-icons/' || c.slug || '/' || i.revision AS icon_url
             FROM categories c LEFT JOIN category_icons i USING (slug)
             ORDER BY c.position, c.slug",
        )
        .fetch_all(&self.pool)
        .await
    }
    pub async fn products(&self, all: bool) -> sqlx::Result<Vec<Product>> {
        sqlx::query_as(
            "SELECT * FROM storefront WHERE published OR $1 ORDER BY position,created_at,slug",
        )
        .bind(all)
        .fetch_all(&self.pool)
        .await
    }
    pub async fn product(&self, slug: &str) -> sqlx::Result<Option<Product>> {
        sqlx::query_as("SELECT * FROM storefront WHERE slug=$1")
            .bind(slug)
            .fetch_optional(&self.pool)
            .await
    }
}
