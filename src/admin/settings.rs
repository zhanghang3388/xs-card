use super::*;
use crate::shop::Shop;

#[derive(Template)]
#[template(path = "admin/settings.html")]
struct Settings {
    shop: Shop,
    saved: bool,
    demo: bool,
    keys: bool,
    origin: String,
    mail: &'static str,
    storage: &'static str,
    error: &'static str,
}
fn view(app: &App, shop: Shop, saved: bool, error: &'static str) -> Response {
    page(Settings {
        shop,
        saved,
        demo: app.demo,
        keys: app.epay.is_some(),
        origin: app.origin.to_string(),
        mail: app.mail.label(),
        storage: app.storage.label(),
        error,
    })
}
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Saved {
    saved: bool,
}
pub async fn settings(State(app): State<App>, Query(q): Query<Saved>) -> Web {
    Ok(view(&app, app.shop().await?, q.saved, ""))
}
pub async fn save(State(app): State<App>, Form(mut shop): Form<Shop>) -> Web {
    if let Err(problem) = shop.validate(&app) {
        return Ok((problem.0, view(&app, shop, false, problem.1)).into_response());
    }
    let mut tx = app.pool.begin().await?;
    sqlx::query("UPDATE settings SET shop_name=$1,notice=$2,support=$3,seo_title=$4,description=$5,mode=$6,ttl=$7,gateway=$8,pid=$9,pay_type=$10")
        .bind(shop.shop_name).bind(shop.notice).bind(shop.support).bind(shop.seo_title).bind(shop.description)
        .bind(&shop.mode).bind(shop.ttl).bind(shop.gateway).bind(shop.pid).bind(shop.pay_type).execute(&mut *tx).await?;
    audit(&mut tx, "更新商城与支付设置", &shop.mode).await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/settings?saved=true").into_response())
}
