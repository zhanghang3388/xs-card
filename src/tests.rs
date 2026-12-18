use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use sqlx::PgPool;
use tower::ServiceExt;

#[test]
fn money_is_exact_and_positive() {
    for (input, value) in [
        ("0.01", 1),
        ("9.9", 990),
        (" 12 ", 1200),
        ("21474836.47", i32::MAX),
    ] {
        assert_eq!(db::cents(input), Some(value));
        assert_eq!(db::cents(&db::price(value)), Some(value));
    }
    for value in [
        "0",
        "-1",
        "+1",
        "1.234",
        "1e3",
        "NaN",
        "21474836.48",
        "1..5",
        "",
    ] {
        assert_eq!(db::cents(value), None);
    }
}

#[test]
fn card_is_authenticated_and_bound_to_product() {
    let keys = security::Keys::from_bytes(security::random());
    let mut sealed = keys.seal("alpha", "TEST-X");
    assert_ne!(sealed, keys.seal("alpha", "TEST-X"));
    assert_eq!(keys.open("alpha", &sealed).as_deref(), Some("TEST-X"));
    assert!(keys.open("other", &sealed).is_none());
    sealed[12] ^= 1;
    assert!(keys.open("alpha", &sealed).is_none());
    assert!(keys.open("alpha", &[]).is_none());
}

#[test]
fn shortcut_targets_are_unique() {
    let mut targets = std::collections::HashSet::new();
    for link in SHORTCUTS {
        assert!(!link.target.is_empty() && targets.insert(link.target));
        if let Some(keys) = catalog::collection(link.target) {
            assert!(!keys.is_empty());
        }
    }
}

// A valid ZIP containing a single empty file. No dependency on local downloads.
fn archive(name: u8) -> Vec<u8> {
    let mut bytes = vec![0; 100];
    bytes[..4].copy_from_slice(b"PK\x03\x04");
    bytes[4] = 20;
    bytes[26] = 1;
    bytes[30] = name;
    bytes[31..35].copy_from_slice(b"PK\x01\x02");
    bytes[35] = 20;
    bytes[37] = 20;
    bytes[59] = 1;
    bytes[77] = name;
    bytes[78..82].copy_from_slice(b"PK\x05\x06");
    bytes[86] = 1;
    bytes[88] = 1;
    bytes[90] = 47;
    bytes[94] = 31;
    bytes
}

fn test_catalog() -> Vec<catalog::Section> {
    let items = ["sku-a", "sku-b", "sku-c", "sku-d", "sku-zip"]
        .into_iter()
        .map(|slug| catalog::Product {
            slug: slug.into(),
            name: slug.into(),
            cover: slug.into(),
            details: slug.into(),
            theme: "azure".into(),
            icon: "key".into(),
            price: "39.00".into(),
            stock: (slug != "sku-zip").then_some(4),
        })
        .collect();
    vec![catalog::Section {
        slug: "generated".into(),
        name: "generated".into(),
        summary: String::new(),
        items,
    }]
}

const HOST: &str = "127.0.0.1:3080";
const ORIGIN: &str = "http://127.0.0.1:3080";
const LOGIN: &str = "password=fixture-pass-001";
fn request(path: &str, cookie: &str) -> axum::http::request::Builder {
    Request::builder()
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            security::random::<4>(),
            443,
        ))))
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::COOKIE, cookie)
}
async fn send(site: &Router, req: Request<Body>) -> Response {
    site.clone().oneshot(req).await.unwrap()
}
async fn get_page(site: &Router, path: &str, cookie: &str) -> Response {
    send(site, request(path, cookie).body(Body::empty()).unwrap()).await
}
async fn post(site: &Router, path: &str, cookie: &str, form: &str) -> Response {
    send(
        site,
        request(path, cookie)
            .method("POST")
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.to_owned()))
            .unwrap(),
    )
    .await
}
async fn upload(site: &Router, admin: &str, file: &str, bytes: &[u8]) -> Response {
    let start = "--xsboundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"样例文件 01.zip\"\r\nContent-Type: application/zip\r\n\r\n";
    let content = [start.as_bytes(), bytes, b"\r\n--xsboundary--\r\n"].concat();
    send(
        site,
        request(&format!("/admin/stock/{file}/file"), admin)
            .method("POST")
            .header(header::ORIGIN, ORIGIN)
            .header(
                header::CONTENT_TYPE,
                "multipart/form-data; boundary=xsboundary",
            )
            .body(Body::from(content))
            .unwrap(),
    )
    .await
}
fn session(res: &Response) -> String {
    res.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}
fn location(res: &Response) -> String {
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    res.headers()[header::LOCATION].to_str().unwrap().to_owned()
}
async fn bytes(res: Response) -> Vec<u8> {
    assert_eq!(res.status(), StatusCode::OK);
    to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}
async fn text(site: &Router, path: &str, cookie: &str) -> String {
    String::from_utf8(bytes(get_page(site, path, cookie).await).await).unwrap()
}

// Only use the project dev cluster. Every connection, including concurrent checkouts, is
// restricted to a fresh schema. Never read DATABASE_URL, the store key or real orders.
#[tokio::test]
#[ignore = "requires scripts/dev-db.ps1"]
async fn postgres_store_lifecycle() -> Result<(), db::Error> {
    let cfg = db::local_options()?;
    let manager = PgPool::connect_with(cfg.clone()).await?;
    let schema = format!("xs_test_{}", security::token().to_lowercase());
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&manager)
        .await?;
    let pool = PgPool::connect_with(cfg.options([("search_path", &schema)])).await?;
    let result = tokio::spawn(exercise_store(pool.clone())).await;
    pool.close().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&manager)
        .await?;
    result??;
    Ok(())
}

async fn exercise_store(pool: PgPool) -> Result<(), db::Error> {
    sqlx::migrate!().run(&pool).await?;
    let keys = security::Keys::from_bytes(security::random());
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO settings (password_hash,key_check) VALUES ($1,$2)")
        .bind(security::password_hash("fixture-pass-001"))
        .bind(keys.seal("settings", "XS CARD"))
        .execute(&mut *tx)
        .await?;
    db::import_catalog(&mut tx, &keys, test_catalog(), |_| Ok(archive(b'a'))).await?;
    tx.commit().await?;
    let app = App {
        pool,
        keys: keys.into(),
        demo: true,
        origin: ORIGIN.into(),
        storage: crate::storage::Storage::test(),
        trusted_proxy: None,
        epay: None,
        mail: std::sync::Arc::new(crate::mail::Mail::Test(Default::default())),
    };
    let site = router(app.clone());
    let home = text(&site, "/", "").await;
    assert!(home.contains("AI账号、邮箱、数字资源，<br>一站式选购"));
    for key in ["software", "design", "office"] {
        assert!(!home.contains(&format!("href=\"/#{key}\"")));
        assert!(!home.contains(&format!("href=\"/categories/{key}\"")));
    }
    assert!(home.contains("href=\"/categories/ai\""));
    assert!(home.contains("href=\"#catalog\"") && home.contains("id=\"catalog\""));
    let disabled = router(App {
        demo: false,
        ..app.clone()
    });
    assert_eq!(
        post(&disabled, "/products/sku-a/purchase", "", "")
            .await
            .status(),
        503
    );
    let shop = app.shop().await.unwrap();
    let sample_card = format!("/orders/{}", shop.sample_card.unwrap());
    let sample_file = format!("/orders/{}/download", shop.sample_file.unwrap());
    let receipt = text(&site, &sample_card, "").await;
    assert!(receipt.contains("我的卡密") && !receipt.contains("绑定邮箱"));
    assert_eq!(
        bytes(get_page(&site, &sample_file, "").await).await,
        archive(b'a')
    );
    assert_eq!(
        location(&get_page(&site, "/admin/products", "").await),
        "/admin/login"
    );
    for path in ["/admin/login", "/products/sku-a/purchase"] {
        let req = request(path, "")
            .method("POST")
            .header(header::ORIGIN, "http://example.org")
            .body(Body::empty())?;
        assert_eq!(send(&site, req).await.status(), 403);
    }
    let login = post(&site, "/admin/login", "", LOGIN).await;
    assert_eq!(location(&login), "/admin");
    let admin = session(&login);
    let icon_url = check_icon(&site, &admin).await;
    let card = create_product(&app, &site, &admin, "card").await;
    let file = create_product(&app, &site, &admin, "file").await;
    assert_ne!(card, file);
    check_gallery(&app, &site, &admin, &card).await;
    check_cards(&site, &admin, &card, &file).await;
    check_files(&site, &admin, &file).await;
    assert!(text(&site, "/", "").await.contains(&icon_url));
    let clear = "slug=fixtures&name=Fixtures&summary=test&position=1&create=false&clear_icon=true";
    assert_eq!(
        post(&site, "/admin/categories", &admin, clear)
            .await
            .status(),
        303
    );
    assert_eq!(get_page(&site, &icon_url, "").await.status(), 404);
    check_shortcuts(&site, &admin).await;
    check_operations(&app, &site, &admin).await?;
    check_growth(&app, &site, &admin).await?;
    check_payments(&app, &admin, &card).await?;
    assert!(
        !text(&site, "/admin/log", &admin)
            .await
            .contains("TEST-SECRET-KEY")
    );
    let admin = check_twofactor(&app, &site, &admin).await?;
    let second = session(&post(&site, "/admin/login", "", LOGIN).await);
    assert_eq!(
        location(
            &post(
                &site,
                "/admin/account",
                &admin,
                "current=fixture-pass-001&password=fixture-pass-002&confirm=fixture-pass-002"
            )
            .await
        ),
        "/admin/login"
    );
    for old in [&admin, &second] {
        assert_eq!(
            location(&get_page(&site, "/admin", old).await),
            "/admin/login"
        );
    }
    assert_eq!(post(&site, "/admin/login", "", LOGIN).await.status(), 401);
    let login = session(&post(&site, "/admin/login", "", "password=fixture-pass-002").await);
    assert_eq!(
        location(&post(&site, "/admin/logout", &login, "").await),
        "/admin/login"
    );
    assert_eq!(
        location(&get_page(&site, "/admin", &login).await),
        "/admin/login"
    );
    Ok(())
}

async fn check_shortcuts(site: &Router, admin: &str) {
    let path = "/admin/design/shortcuts";
    let editor = text(site, "/admin/design", admin).await;
    assert!(editor.contains("enabled.fixtures") && editor.contains("enabled.ai"));
    let mut fields = Vec::new();
    for key in SHORTCUTS
        .iter()
        .map(|link| link.target)
        .chain(["fixtures", "generated"])
    {
        fields.push(format!("title.{key}=&icon.{key}=apps&position.{key}=10"));
    }
    let form = fields.join("&").replace(
        "title.fixtures=&icon.fixtures=apps&position.fixtures=10",
        "title.fixtures=Email&icon.fixtures=mail&position.fixtures=1",
    );
    assert_eq!(location(&post(site, path, "", &form).await), "/admin/login");
    let keys: Vec<_> = ["fixtures", "generated"]
        .into_iter()
        .chain(SHORTCUTS.iter().map(|link| link.target))
        .collect();
    for n in (0..=keys.len()).rev() {
        let mut body = form.clone();
        for key in &keys[..n] {
            body.push_str(&format!("&enabled.{key}=on"));
        }
        assert_eq!(
            location(&post(site, path, admin, &body).await),
            "/admin/design#shortcuts"
        );
        for url in ["/", "/categories/fixtures"] {
            let html = text(site, url, "").await;
            assert_eq!(html.matches("class=\"shortcut\"").count(), n);
            assert_eq!(html.contains("class=\"shortcuts\""), n != 0);
            if n > 0 {
                let first = html.split_once("class=\"shortcut\"").unwrap().1;
                assert!(first.starts_with(" href=\"/categories/fixtures\" title=\"Email\""));
                assert!(first.contains("icons.svg#mail"));
            }
        }
    }
    for bad in [
        form.replace("=mail", "=unknown"),
        format!("{form}&enabled.unknown=on"),
    ] {
        assert_eq!(post(site, path, admin, &bad).await.status(), 400);
    }
    assert!(!text(site, "/", "").await.contains("class=\"shortcuts\""));
}

fn transparent_png(width: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, 64, image::Rgba([32, 96, 160, 100]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn post_image(
    site: &Router,
    path: &str,
    admin: &str,
    fields: &str,
    key: &str,
    image: &[u8],
) -> Response {
    post_images(site, path, admin, fields, &[(key, image)]).await
}

async fn post_images(
    site: &Router,
    path: &str,
    admin: &str,
    fields: &str,
    images: &[(&str, &[u8])],
) -> Response {
    let mut body = Vec::new();
    for (name, value) in serde_urlencoded::from_str::<Vec<(String, String)>>(fields).unwrap() {
        body.extend_from_slice(
            format!("--part\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    for (key, image) in images {
        body.extend_from_slice(format!("--part\r\nContent-Disposition: form-data; name=\"{key}\"; filename=\"test.png\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
        body.extend_from_slice(image);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--part--\r\n");
    send(
        site,
        request(path, admin)
            .method("POST")
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=part")
            .body(Body::from(body))
            .unwrap(),
    )
    .await
}

async fn check_icon(site: &Router, admin: &str) -> String {
    let path = "/admin/categories";
    let fields = "slug=fixtures&name=Fixtures&summary=test&position=1&create=true";
    let png = transparent_png(256);
    let response = post_image(site, path, admin, fields, "icon", &png).await;
    assert_eq!(location(&response), path);
    let url = |html: String| {
        let (_, tail) = html.split_once("src=\"/category-icons/fixtures/").unwrap();
        format!(
            "/category-icons/fixtures/{}",
            tail.split('"').next().unwrap()
        )
    };
    let original = url(text(site, path, admin).await);
    let response = get_page(site, &original, "").await;
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    let icon = image::load_from_memory(&bytes(response).await)
        .unwrap()
        .to_rgba8();
    assert_eq!(icon.dimensions(), (128, 32));
    assert_eq!(icon.get_pixel(0, 0)[3], 100);
    let edit = fields.replace("create=true", "create=false");
    for bad in [
        b"not a PNG".to_vec(),
        transparent_png(2049),
        vec![0; 1024 * 1024 + 1],
    ] {
        assert_eq!(
            post_image(
                site,
                path,
                admin,
                &edit.replace("Fixtures", "Invalid"),
                "icon",
                &bad
            )
            .await
            .status(),
            400
        );
    }
    assert_eq!(url(text(site, path, admin).await), original);
    assert!(!text(site, path, admin).await.contains("Invalid"));
    assert_eq!(
        post_image(site, path, admin, &edit, "icon", &transparent_png(32))
            .await
            .status(),
        303
    );
    let updated = url(text(site, path, admin).await);
    assert_ne!(original, updated);
    assert_eq!(get_page(site, &original, "").await.status(), 404);
    assert!(text(site, "/admin/design", admin).await.contains(&updated));
    assert!(
        text(site, "/categories/fixtures", "")
            .await
            .contains(&updated)
    );
    updated
}

async fn create_product(app: &App, site: &Router, admin: &str, kind: &str) -> String {
    let path = "/admin/products/new";
    let html = text(site, path, admin).await;
    assert!(!html.contains("name=\"slug\"") && !html.contains("封面配色"));
    assert!(html.contains("name=\"photo\""));
    let fields = format!(
        "name=Fixture-{kind}&kind={kind}&category=fixtures&price=12.34&details=details&position=1"
    );
    let response = if kind == "card" {
        assert_eq!(
            post_image(site, path, admin, &fields, "photo", b"invalid")
                .await
                .status(),
            400
        );
        post_image(site, path, admin, &fields, "photo", &transparent_png(64)).await
    } else {
        post(site, path, admin, &fields).await
    };
    let target = location(&response);
    let slug = target.strip_prefix("/admin/stock/").unwrap();
    assert!(slug.starts_with("p-"));
    let item = app.product(slug).await.unwrap().unwrap();
    assert_eq!(item.name, format!("Fixture-{kind}"));
    assert_eq!(item.revision.is_empty(), kind == "file");
    if kind == "card" {
        let preview = get_page(site, &format!("/admin/products/{slug}/cover"), admin).await;
        assert_eq!(preview.headers()[header::CONTENT_TYPE], "image/png");
        let cover = image::load_from_memory(&bytes(preview).await)
            .unwrap()
            .to_rgba8();
        assert_eq!(cover.get_pixel(0, 0)[3], 100);
        assert_eq!(
            get_page(site, &format!("/covers/{slug}/{}", item.revision), "")
                .await
                .status(),
            404
        );
    }
    assert_eq!(
        get_page(site, &format!("/products/{slug}"), "")
            .await
            .status(),
        404
    );
    assert_eq!(
        post(
            site,
            &format!("/admin/products/{slug}/publish"),
            admin,
            "published=true"
        )
        .await
        .status(),
        400
    );
    slug.to_owned()
}

async fn check_gallery(app: &App, site: &Router, admin: &str, slug: &str) {
    let path = format!("/admin/products/{slug}");
    let fields = "name=Fixture-card&kind=card&category=fixtures&price=12.34&details=details&position=1&rich_text=![示例](图2)";
    let original = app.product(slug).await.unwrap().unwrap().revision;
    let image = transparent_png(640);
    let files = [("gallery", image.as_slice()), ("gallery", image.as_slice())];
    let create = format!("{fields}&gallery_order=1,2");
    assert_eq!(
        post_images(site, &path, admin, &create, &files)
            .await
            .status(),
        303
    );
    let images = gallery::list(app, slug).await.unwrap();
    assert_eq!(images.len(), 2);
    let (a, b) = (&images[0].revision, &images[1].revision);
    let url = format!("/product-images/{b}");
    assert_eq!(get_page(site, &url, "").await.status(), 404);
    assert_eq!(
        get_page(site, &format!("{url}/thumb"), "").await.status(),
        404
    );
    assert_eq!(
        get_page(site, &format!("/admin{url}"), "").await.status(),
        303
    );
    assert_eq!(
        get_page(site, &format!("/admin{url}"), admin)
            .await
            .status(),
        200
    );
    let reorder = format!("{fields}&gallery_order=2,1&gallery_base={a},{b}");
    assert_eq!(post(site, &path, admin, &reorder).await.status(), 303);
    assert_eq!(gallery::list(app, slug).await.unwrap()[0].revision, *b);
    // Reject stale edits and invalid batches without committing the other fields.
    let stale = reorder.replace("Fixture-card", "Unexpected");
    assert_eq!(post(site, &path, admin, &stale).await.status(), 400);
    let bad = [
        ("gallery", image.as_slice()),
        ("gallery", b"bad".as_slice()),
    ];
    assert_eq!(
        post_images(site, &path, admin, fields, &bad).await.status(),
        400
    );
    let keep = format!("{fields}&gallery_order=2&gallery_base={b},{a}");
    assert_eq!(post(site, &path, admin, &keep).await.status(), 303);
    assert_eq!(gallery::list(app, slug).await.unwrap().len(), 1);
    assert_eq!(app.product(slug).await.unwrap().unwrap().revision, original);
    assert_eq!(
        get_page(site, &format!("/admin/product-images/{a}"), admin)
            .await
            .status(),
        404
    );
}

async fn check_cards(site: &Router, admin: &str, card: &str, file: &str) {
    let stock = &format!("/admin/stock/{card}");
    let import = post(
        site,
        stock,
        admin,
        "codes=TEST-SECRET-KEY%0D%0ATEST-SECRET-KEY",
    )
    .await;
    assert_eq!(location(&import), format!("{stock}?added=1&skipped=1"));
    assert_eq!(
        post(
            site,
            &format!("/admin/products/{card}/publish"),
            admin,
            "published=true"
        )
        .await
        .status(),
        303
    );
    assert!(
        text(site, "/categories/fixtures", "")
            .await
            .contains("Fixture-card")
    );
    let xml = text(site, "/sitemap.xml", "").await;
    assert!(xml.contains(&format!("http://127.0.0.1:3080/products/{card}")));
    let detail = text(site, &format!("/products/{card}"), "").await;
    let url = detail
        .split_once("src=\"/product-images/")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let photo = format!("/product-images/{}", url.trim_end_matches("/thumb"));
    assert!(detail.contains(&format!("<img src=\"{photo}\" alt=\"示例\"")));
    let thumb = bytes(get_page(site, &format!("{photo}/thumb"), "").await).await;
    assert_eq!(image::load_from_memory(&thumb).unwrap().width(), 180);
    assert!(xml.contains("/categories/fixtures"));
    for private in [
        "/orders",
        "/admin",
        "/purchase",
        &format!("/products/{file}"),
    ] {
        assert!(!xml.contains(private));
    }
    let buy = &format!("/products/{card}/purchase");
    let (a, b) = tokio::join!(post(site, buy, "", ""), post(site, buy, "", ""));
    let (order, other) = if a.status() == 303 { (a, b) } else { (b, a) };
    assert_eq!(other.status(), 409);
    let owner = session(&order);
    let path = location(&order);
    let number = path.strip_prefix("/orders/").unwrap();
    assert_eq!(get_page(site, &path, "").await.status(), 404);
    assert_eq!(get_page(site, &path, admin).await.status(), 404);
    assert_eq!(
        location(
            &post(
                site,
                "/orders",
                &owner,
                &format!("number={}", number.to_lowercase())
            )
            .await
        ),
        path
    );
    assert!(text(site, "/orders", &owner).await.contains(number));
    let pending = text(site, &path, &owner).await;
    assert!(pending.contains("待付款") && !pending.contains("TEST-SECRET-KEY"));
    let pay = format!("{path}/pay");
    assert_eq!(post(site, &pay, "", "").await.status(), 404);
    let (first, duplicate) =
        tokio::join!(post(site, &pay, &owner, ""), post(site, &pay, &owner, ""));
    assert_eq!(location(&first), path);
    assert_eq!(location(&duplicate), path);
    let edit = "name=Renamed&kind=card&category=fixtures&price=99&details=updated&position=1";
    assert_eq!(
        post(site, &format!("/admin/products/{card}"), admin, edit)
            .await
            .status(),
        303
    );
    assert_eq!(
        post(
            site,
            &format!("/admin/products/{card}/publish"),
            admin,
            "published=false"
        )
        .await
        .status(),
        303
    );
    assert_eq!(
        get_page(site, &format!("/products/{card}"), "")
            .await
            .status(),
        404
    );
    assert!(
        !text(site, "/sitemap.xml", "")
            .await
            .contains(&format!("/products/{card}"))
    );
    assert_eq!(get_page(site, &photo, "").await.status(), 404);
    let details = get_page(site, &path, &owner).await;
    assert_eq!(
        details.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(details.headers()["x-robots-tag"], "noindex, nofollow");
    let html = String::from_utf8(bytes(details).await).unwrap();
    assert!(
        html.contains("TEST-SECRET-KEY") && html.contains("Fixture-card") && html.contains("12.34")
    );
    assert_eq!(text(site, &path, &owner).await, html);
    let sales = text(site, &format!("/admin/orders?q={number}"), admin).await;
    assert!(sales.contains("Fixture-card") && !sales.contains("TEST-SECRET-KEY"));
    assert!(!text(site, stock, admin).await.contains("TEST-SECRET-KEY"));
    assert_eq!(
        location(&post(site, stock, admin, "codes=TEST-SECRET-KEY").await),
        format!("{stock}?added=0&skipped=1")
    );
}

async fn check_files(site: &Router, admin: &str, file: &str) {
    let first = archive(b'a');
    let second = archive(b'b');
    assert_eq!(upload(site, admin, file, b"not a zip").await.status(), 400);
    assert_eq!(upload(site, admin, file, &first).await.status(), 303);
    assert_eq!(
        post(
            site,
            &format!("/admin/products/{file}/publish"),
            admin,
            "published=true"
        )
        .await
        .status(),
        303
    );
    let old = post(site, &format!("/products/{file}/purchase"), "", "").await;
    assert_eq!(upload(site, admin, file, &second).await.status(), 303);
    let new = post(site, &format!("/products/{file}/purchase"), "", "").await;
    let url = format!("{}/download", location(&old));
    assert_eq!(get_page(site, &url, &session(&old)).await.status(), 404);
    for (path, owner) in [
        (location(&old), session(&old)),
        (location(&new), session(&new)),
    ] {
        assert_eq!(
            location(&post(site, &format!("{path}/pay"), &owner, "").await),
            path
        );
    }
    assert_eq!(get_page(site, &url, &session(&new)).await.status(), 404);
    assert_eq!(get_page(site, &url, "").await.status(), 404);
    let download = get_page(site, &url, &session(&old)).await;
    assert!(
        text(site, &location(&old), &session(&old))
            .await
            .contains("样例文件 01.zip")
    );
    assert!(
        download.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains("filename*=UTF-8''%E6%A0%B7")
    );
    assert_eq!(bytes(download).await, first);
    let url = format!("{}/download", location(&new));
    assert_eq!(
        bytes(get_page(site, &url, &session(&new)).await).await,
        second
    );
}

fn payment_keys() -> (epay::Keys, epay::Keys) {
    use rsa::{
        RsaPrivateKey,
        pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey},
    };
    let mut random = rand::rngs::OsRng;
    let first = RsaPrivateKey::new(&mut random, 2048).unwrap();
    let second = RsaPrivateKey::new(&mut random, 2048).unwrap();
    let pair = |a: &RsaPrivateKey, b: &RsaPrivateKey| {
        epay::Keys::parse(
            a.to_pkcs1_der().unwrap().as_bytes(),
            b.to_public_key().to_pkcs1_der().unwrap().as_bytes(),
            None,
        )
        .unwrap()
    };
    (pair(&first, &second), pair(&second, &first))
}
async fn public_request(site: &Router, method: &str, path: &str, cookie: &str) -> Response {
    let req = Request::builder()
        .method(method)
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            security::random::<4>(),
            443,
        ))))
        .uri(path)
        .header(header::HOST, "shop.example.org")
        .header(header::ORIGIN, "https://shop.example.org")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    send(site, req).await
}
fn signed_notice(
    keys: &epay::Keys,
    number: &str,
    trade: &str,
    overrides: &[(&str, &str)],
) -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .to_string();
    let mut fields = epay::Fields::new();
    for (name, value) in [
        ("pid", "1001"),
        ("type", "alipay"),
        ("trade_no", trade),
        ("out_trade_no", number),
        ("money", "99.00"),
        ("timestamp", stamp.as_str()),
        ("trade_status", "TRADE_SUCCESS"),
    ]
    .iter()
    .chain(overrides.iter())
    {
        fields.insert(name.to_string(), value.to_string());
    }
    keys.sign(&mut fields).unwrap();
    serde_urlencoded::to_string(fields).unwrap()
}
async fn check_payments(dev: &App, admin: &str, card: &str) -> Result<(), db::Error> {
    let (merchant, platform) = tokio::task::spawn_blocking(payment_keys).await?;
    let app = App {
        demo: false,
        epay: Some(merchant.into()),
        origin: "https://shop.example.org".into(),
        ..dev.clone()
    };
    let site = router(app.clone());
    let settings = "shop_name=NewShop&notice=Hello&support=Service&seo_title=MySEO&description=Intro&mode=epay&ttl=5&gateway=https%3A%2F%2Fpay.example.org&pid=1001&pay_type=alipay";
    assert_eq!(
        post(&router(dev.clone()), "/admin/settings", admin, settings)
            .await
            .status(),
        400
    );
    assert_eq!(
        post(&site, "/admin/settings", admin, settings)
            .await
            .status(),
        303
    );
    let homepage = text(&site, "/", "").await;
    assert!(
        homepage.contains("MySEO")
            && homepage.contains("NewShop")
            && homepage.contains("Hello")
            && homepage.contains("Service")
    );
    assert_eq!(
        post(
            &site,
            &format!("/admin/stock/{card}"),
            admin,
            "codes=RSA-TEST-KEY"
        )
        .await
        .status(),
        303
    );
    assert_eq!(
        post(
            &site,
            &format!("/admin/products/{card}/publish"),
            admin,
            "published=true"
        )
        .await
        .status(),
        303
    );
    let buy = &format!("/products/{card}/purchase");
    assert_eq!(post(&site, buy, "", "").await.status(), 403);
    let first = public_request(&site, "POST", buy, "").await;
    let owner = session(&first);
    assert!(
        first.headers()[header::SET_COOKIE]
            .to_str()?
            .contains("Secure")
    );
    let path = location(&first);
    let number = path.trim_start_matches("/orders/");
    assert_eq!(
        location(&public_request(&site, "POST", buy, &owner).await),
        path
    );
    let page = public_request(&site, "POST", &format!("{path}/pay"), &owner).await;
    let html = String::from_utf8(bytes(page).await)?;
    assert!(
        html.contains("https://pay.example.org/api/pay/submit")
            && html.contains("https://shop.example.org/payments/epay/notify")
            && html.contains("RSA")
    );
    let browser_return = public_request(
        &site,
        "GET",
        &format!("{path}?trade_status=TRADE_SUCCESS"),
        &owner,
    )
    .await;
    let html = String::from_utf8(bytes(browser_return).await)?;
    assert!(html.contains("待付款") && !html.contains("RSA-TEST-KEY"));
    let notify = "/payments/epay/notify";
    let ok = signed_notice(&platform, number, "T1", &[]);
    for invalid in [
        ok.replace("T1", "T9"),
        format!("{ok}&money=99.00"),
        signed_notice(&platform, number, "T1", &[("pid", "1002")]),
        signed_notice(&platform, number, "T1", &[("money", "0.01")]),
        signed_notice(&platform, number, "T1", &[("timestamp", "1")]),
        signed_notice(
            &platform,
            number,
            "T1",
            &[("trade_status", "WAIT_BUYER_PAY")],
        ),
    ] {
        assert_eq!(post(&site, notify, "", &invalid).await.status(), 400);
    }
    assert_eq!(app.product(card).await?.unwrap().stock, Some(0));
    sqlx::query("UPDATE checkouts SET expires_at=now()-interval '1 minute' WHERE number=$1")
        .bind(number)
        .execute(&app.pool)
        .await?;
    checkout::expire(&app).await.unwrap();
    assert_eq!(app.product(card).await?.unwrap().stock, Some(1));
    let other = public_request(&site, "POST", buy, "").await;
    let second_path = location(&other);
    let second = second_path.trim_start_matches("/orders/");
    let callback = format!("{notify}?{ok}");
    let (get, duplicate) =
        tokio::join!(get_page(&site, &callback, ""), post(&site, notify, "", &ok));
    assert_eq!(bytes(get).await, b"success");
    assert_eq!(bytes(duplicate).await, b"success");
    assert_eq!(
        checkout::find(&app, number).await.unwrap().unwrap().state,
        "paid"
    );
    assert!(
        text(&site, "/admin/orders?state=paid", admin)
            .await
            .contains(number)
    );
    assert_eq!(
        post(
            &site,
            notify,
            "",
            &signed_notice(&platform, second, "T1", &[])
        )
        .await
        .status(),
        400
    );
    assert_eq!(
        post(
            &site,
            notify,
            "",
            &signed_notice(&platform, second, "T2", &[])
        )
        .await
        .status(),
        200
    );
    assert_eq!(
        post(
            &site,
            &format!("/admin/stock/{card}"),
            admin,
            "codes=RESTOCKED"
        )
        .await
        .status(),
        303
    );
    checkout::recover(&app).await.unwrap();
    assert_eq!(bytes(post(&site, notify, "", &ok).await).await, b"success");
    let delivered = public_request(&site, "GET", &path, &owner).await;
    assert!(String::from_utf8(bytes(delivered).await)?.contains("RESTOCKED"));
    assert_eq!(
        public_request(&site, "GET", &path, &session(&other))
            .await
            .status(),
        404
    );
    assert!(text(&site, "/admin", admin).await.contains("198.00"));
    assert!(
        text(&site, "/admin/reports?days=7", admin)
            .await
            .contains("¥198.00")
    );
    Ok(())
}

#[test]
fn markdown_only_embeds_selected_product_images() {
    let html = content::markdown(
        "![说明](图2) ![无效](图9) ![外链](https://bad.invalid/) <img src=x>\n\n|a|b|\n|---|---|\n|1|2|\n\n~~旧~~",
        |n| (n == 2).then(|| "/product-images/verified".into()),
    );
    assert_eq!(html.matches("<img").count(), 1);
    assert!(html.contains("src=\"/product-images/verified\"") && html.contains("alt=\"说明\""));
    assert!(!html.contains("bad.invalid"));
    assert!(html.contains("<table>") && html.contains("<del>旧</del>"));
}

#[test]
fn product_content_is_safe_for_html_and_json_ld() {
    let rendered = content::rich(
        "**简介** [外链](javascript:alert) ![说明](https://example.org/a.png) <img src=x onerror=alert()>\n\n<script>bad()</script>",
    );
    assert!(rendered.contains("<strong>简介</strong>"));
    for tag in ["javascript:", "<img", "<script", "https://example.org/"] {
        assert!(!rendered.contains(tag));
    }
    let product = Product {
        name: "</script><img src=x>".into(),
        faq: "如何购买？|阅读须知 & 付款".into(),
        price_cents: 999,
        sale_cents: 100,
        ..Default::default()
    };
    let data = content::structured(&product, ORIGIN, false);
    assert!(!data.contains('<'));
    let value: serde_json::Value = serde_json::from_str(&data).unwrap();
    let graph = &value["@graph"];
    assert_eq!(graph[0]["name"], product.name);
    assert_eq!(graph[0]["offers"]["price"], "8.99");
    assert_eq!(
        graph[0]["offers"]["availability"],
        "https://schema.org/OutOfStock"
    );
    assert_eq!(
        graph[1]["mainEntity"][0]["acceptedAnswer"]["text"],
        "阅读须知 & 付款"
    );
}

async fn check_operations(app: &App, site: &Router, admin: &str) -> Result<(), db::Error> {
    let stock = "/admin/stock/sku-a";
    let cards = "/admin/stock/sku-a/cards";
    let available = || async { app.product("sku-a").await.unwrap().unwrap().stock.unwrap() };
    let initial = available().await;
    assert_eq!(
        post(
            site,
            stock,
            admin,
            "batch=NEW01&codes=TEST-PRIVATE-CARD%0AOTHER-PRIVATE-CARD"
        )
        .await
        .status(),
        303
    );
    let list = text(site, &format!("{cards}?batch=NEW01"), admin).await;
    assert!(list.contains("NEW01") && !list.contains("TEST-PRIVATE-CARD"));
    assert_eq!(available().await, initial + 2);
    for (disabled, count) in [(true, initial), (false, initial + 2)] {
        assert_eq!(
            post(
                site,
                cards,
                admin,
                &format!("batch=NEW01&disabled={disabled}")
            )
            .await
            .status(),
            303
        );
        assert_eq!(available().await, count);
    }
    let offers = "/admin/promotions";
    for (code, amount) in [("", 5), ("", 2), ("TEST3", 3), ("LARGE", 34)] {
        let data = format!(
            "starts=2020-01-01T00%3A00&ends=2099-01-01T00%3A00&slug=sku-a&code={code}&amount={amount}.00"
        );
        assert_eq!(location(&post(site, offers, admin, &data).await), offers);
    }
    let page = text(site, "/products/sku-a", "").await;
    assert!(
        page.contains("¥34.00") && page.contains(r#""price":"34.00""#) && !page.contains("TEST3")
    );
    let buy = "/products/sku-a/purchase";
    for data in ["coupon=BAD", "coupon=LARGE"] {
        assert_eq!(post(site, buy, "", data).await.status(), 400);
    }
    assert_eq!(available().await, initial + 2);
    let purchase = post(site, buy, "", "coupon=test3").await;
    let owner = session(&purchase);
    let path = location(&purchase);
    let number = path.trim_start_matches("/orders/");
    let card_id: i64 = sqlx::query_scalar("SELECT id FROM cards WHERE reserved_for=$1")
        .bind(number)
        .fetch_one(&app.pool)
        .await?;
    let change = format!("id={card_id}&disabled=true");
    assert_eq!(post(site, cards, admin, &change).await.status(), 400);
    let id: i64 = sqlx::query_scalar("SELECT id FROM promotions WHERE code='TEST3'")
        .fetch_one(&app.pool)
        .await?;
    assert_eq!(
        post(site, &format!("{offers}/{id}"), admin, "enabled=false")
            .await
            .status(),
        303
    );
    let locked = text(site, &path, &owner).await;
    assert!(locked.contains("¥31.00") && locked.contains("合计已减 ¥8.00"));
    assert_eq!(post(site, buy, "", "coupon=test3").await.status(), 400);
    assert_eq!(
        location(&post(site, buy, &owner, "coupon=test3").await),
        path
    );
    assert_eq!(
        post(site, &format!("{path}/pay"), &owner, "")
            .await
            .status(),
        303
    );
    assert_eq!(post(site, cards, admin, &change).await.status(), 400);
    assert!(text(site, offers, admin).await.contains("已付款 1 单"));
    check_recovery(app, site, &owner, &path).await
}

async fn next_message(app: &App) -> String {
    let mail::Mail::Test(inbox) = app.mail.as_ref() else {
        panic!("fixture mailbox missing")
    };
    for _ in 0..100 {
        if let Some(msg) = inbox.lock().unwrap().pop() {
            return msg;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("expected a test email");
}
async fn check_recovery(
    app: &App,
    site: &Router,
    owner: &str,
    other: &str,
) -> Result<(), db::Error> {
    let order = post(site, "/products/sku-zip/purchase", owner, "").await;
    let path = location(&order);
    let number = path.trim_start_matches("/orders/");
    let download = format!("{path}/download");
    let data = format!("number={number}&email=buyer%40EXAMPLE.org");
    let start = "/orders/email";
    let confirm = "/orders/verify";
    let count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM mail_challenges")
            .fetch_one(&app.pool)
            .await
            .unwrap()
    };
    assert_eq!(location(&post(site, start, "", &data).await), confirm);
    assert_eq!(count().await, 0);
    let ticket = session(&post(site, start, owner, &data).await);
    assert_eq!(location(&post(site, start, owner, &data).await), confirm);
    assert_eq!(count().await, 1);
    let proof = format!("{owner}; {ticket}");
    assert_eq!(session(&post(site, start, &proof, &data).await), ticket);
    let message = next_message(app).await;
    let code = format!("code={}", message.split_whitespace().nth(1).unwrap());
    assert_eq!(
        post(site, confirm, &proof, "code=wrong").await.status(),
        200
    );
    assert_eq!(location(&post(site, confirm, &proof, &code).await), path);
    assert_eq!(post(site, confirm, &proof, &code).await.status(), 200);
    assert!(text(site, &path, owner).await.contains("邮箱已验证"));
    mail::notify(app).await.unwrap();
    assert_eq!(
        post(site, &format!("{path}/pay"), owner, "").await.status(),
        303
    );
    mail::notify(app).await.unwrap();
    mail::notify(app).await.unwrap();
    let notification = next_message(app).await;
    assert!(
        notification.contains(number)
            && !notification.contains("验证码")
            && !notification.contains("/download")
    );
    let mail::Mail::Test(inbox) = app.mail.as_ref() else {
        unreachable!()
    };
    assert!(inbox.lock().unwrap().is_empty());
    let age = || async {
        sqlx::query(
            "UPDATE mail_challenges SET created_at=now()-interval '2 minutes' WHERE number=$1",
        )
        .bind(number)
        .execute(&app.pool)
        .await
        .unwrap()
    };
    age().await;
    assert_eq!(
        location(&post(site, start, "", &data.replace("buyer", "someone")).await),
        confirm
    );
    assert_eq!(count().await, 1);
    let denied = session(&post(site, start, "", &data).await);
    let message = next_message(app).await;
    let code = format!("code={}", message.split_whitespace().nth(1).unwrap());
    for _ in 0..5 {
        assert_eq!(
            post(site, confirm, &denied, "code=wrong").await.status(),
            200
        );
    }
    assert_eq!(post(site, confirm, &denied, &code).await.status(), 200);
    age().await;
    let ticket = session(&post(site, start, "", &data).await);
    let message = next_message(app).await;
    let code = format!("code={}", message.split_whitespace().nth(1).unwrap());
    assert_eq!(get_page(site, &download, &ticket).await.status(), 404);
    let verified = post(site, confirm, &ticket, &code).await;
    assert_eq!(location(&verified), path);
    let recovered = session(&verified);
    assert_ne!(recovered, owner);
    assert!(text(site, &path, &recovered).await.contains("已购文件"));
    assert_eq!(
        bytes(get_page(site, &download, &recovered).await).await,
        archive(b'a')
    );
    let history = text(site, "/orders", &recovered).await;
    assert!(history.contains(number) && !history.contains(other));
    assert_eq!(get_page(site, other, &recovered).await.status(), 404);
    assert_eq!(
        post(site, &format!("{path}/pay"), &recovered, "")
            .await
            .status(),
        404
    );
    sqlx::query("UPDATE order_access SET expires_at=now()-interval '1 second' WHERE number=$1")
        .bind(number)
        .execute(&app.pool)
        .await?;
    assert_eq!(get_page(site, &download, &recovered).await.status(), 404);
    assert_eq!(get_page(site, &path, &recovered).await.status(), 404);
    assert!(!text(site, "/orders", &recovered).await.contains(number));
    assert_eq!(get_page(site, &path, owner).await.status(), 200);
    Ok(())
}

async fn check_growth(app: &App, site: &Router, admin: &str) -> Result<(), db::Error> {
    let path = "/admin/guides/new";
    let article =
        "slug=how-to&title=HowTo&summary=GuideSummary&body=%2A%2AActivation%2A%2A&product=sku-zip";
    assert_eq!(
        post(site, path, admin, &format!("{article}&published=false"))
            .await
            .status(),
        303
    );
    assert_eq!(get_page(site, "/guides/how-to", "").await.status(), 404);
    assert!(
        !text(site, "/sitemap.xml", "")
            .await
            .contains("/guides/how-to")
    );
    let edit = "/admin/guides/how-to";
    assert_eq!(
        post(site, edit, admin, &format!("{article}&published=true"))
            .await
            .status(),
        303
    );
    let contents = text(site, "/guides/how-to", "").await;
    assert!(
        contents.contains("<strong>Activation</strong>")
            && contents.contains("/products/sku-zip")
            && contents.contains("Article")
    );
    for uri in ["/sitemap.xml", "/products/sku-zip", "/guides"] {
        assert!(text(site, uri, "").await.contains("/guides/how-to"));
    }
    let design = "/admin/design";
    assert_eq!(
        post(
            site,
            design,
            admin,
            "kind=nav&title=Test&destination=https%3A%2F%2Fexample.org"
        )
        .await
        .status(),
        400
    );
    for form in [
        "kind=pick&destination=%2Fproducts%2Fsku-zip",
        "kind=slide&title=Welcome&caption=Hello&button=Go&destination=%2Fguides%2Fhow-to",
        "kind=nav&title=HowTo&destination=%2Fguides%2Fhow-to",
    ] {
        assert_eq!(post(site, design, admin, form).await.status(), 303);
    }
    let home = text(site, "/", "").await;
    assert!(home.contains("Welcome") && home.contains("HowTo") && home.contains("店主推荐"));
    assert_eq!(
        post(site, edit, admin, &format!("{article}&published=false"))
            .await
            .status(),
        303
    );
    let home = text(site, "/", "").await;
    assert!(!home.contains("Welcome") && !home.contains("HowTo"));
    assert!(
        !text(site, "/products/sku-zip", "")
            .await
            .contains("/guides/how-to")
    );
    assert!(
        text(site, "/admin/reports", admin)
            .await
            .contains("此期间没有付款记录")
    );
    assert!(
        text(site, "/admin/reports?channel=demo&days=90", admin)
            .await
            .contains("¥31.00")
            || text(site, "/admin/reports?channel=demo&days=90", admin)
                .await
                .contains("sku-a")
    );
    let ip = "192.0.2.7:54321".parse::<std::net::SocketAddr>()?;
    let client = guard::Client(app.keys.fingerprint("client:192.0.2.7"));
    let buy = |slug: &str, owner: &str, form: &str| {
        let req = request(&format!("/products/{slug}/purchase"), owner)
            .extension(axum::extract::ConnectInfo(ip))
            .method("POST")
            .header(header::ORIGIN, ORIGIN)
            .header("x-xs-client-ip", "203.0.113.8")
            .body(Body::from(form.to_owned()))
            .unwrap();
        send(site, req)
    };
    let first = buy("sku-a", "", "").await;
    let owner = session(&first);
    assert_eq!(buy("sku-b", &owner, "").await.status(), 303);
    assert_eq!(location(&buy("sku-a", &owner, "").await), location(&first));
    let prompt = String::from_utf8(bytes(buy("sku-c", &owner, "").await).await)?;
    assert!(prompt.contains("data:image/png;base64,"));
    let ticket = prompt
        .split("name=\"ticket\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let hash = app.keys.fingerprint(&format!("captcha:{ticket}:10542"));
    sqlx::query("UPDATE challenges SET answer=$1 WHERE ticket=$2")
        .bind(hash)
        .bind(security::digest(ticket))
        .execute(&app.pool)
        .await?;
    let proof = format!("ticket={ticket}&answer=10542");
    assert_eq!(buy("sku-c", &owner, &proof).await.status(), 303);
    assert!(
        !guard::consume(app, &client, "sku-c", ticket, "10542")
            .await
            .unwrap()
    );
    assert_eq!(buy("sku-d", &owner, "").await.status(), 429);
    sqlx::query("UPDATE traffic SET hits=20 WHERE bucket='buy' AND client=$1")
        .bind(&client.0)
        .execute(&app.pool)
        .await?;
    assert_eq!(buy("sku-zip", "", "").await.status(), 429);
    Ok(())
}
async fn check_twofactor(app: &App, site: &Router, admin: &str) -> Result<String, db::Error> {
    let setup = "/admin/account/totp";
    let body = "current=fixture-pass-001";
    let response = post(site, setup, admin, &format!("{body}&op=start")).await;
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let html = String::from_utf8(bytes(response).await)?;
    let recovery = html
        .split("id=\"backup-code\">")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap();
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT secret FROM totp_setup")
        .fetch_one(&app.pool)
        .await?;
    let key = hex::decode(app.keys.open("admin:totp", &sealed).unwrap())?;
    let step = chrono::Utc::now().timestamp() / 30;
    let code = admin::twofactor::otp(&key, step - 1);
    assert_eq!(
        post(site, setup, admin, &format!("{body}&op=enable&code={code}"))
            .await
            .status(),
        303
    );
    assert_eq!(
        location(&get_page(site, "/admin", admin).await),
        "/admin/login"
    );
    let login = "/admin/login";
    assert_eq!(post(site, login, "", LOGIN).await.status(), 401);
    let code = admin::twofactor::otp(&key, step);
    let form = format!("{LOGIN}&code={code}");
    let signed_in = post(site, login, "", &form).await;
    assert_eq!(signed_in.status(), 303);
    assert_eq!(post(site, login, "", &form).await.status(), 401);
    let recovered = post(site, login, "", &format!("{LOGIN}&code={recovery}")).await;
    assert_eq!(
        location(&get_page(site, "/admin", &session(&signed_in)).await),
        "/admin/login"
    );
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT totp_key IS NULL AND recovery_hash IS NULL FROM settings"
        )
        .fetch_one(&app.pool)
        .await?
    );
    Ok(session(&recovered))
}
