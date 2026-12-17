use crate::{App, Web, invalid};
use serde::Deserialize;
use sqlx::FromRow;

#[derive(FromRow, Deserialize, Clone)]
pub struct Shop {
    #[sqlx(skip)]
    #[serde(skip)]
    pub sample_card: Option<String>,
    #[sqlx(skip)]
    #[serde(skip)]
    pub sample_file: Option<String>,
    #[sqlx(skip)]
    #[serde(skip)]
    pub navigation: Vec<crate::admin::design::Block>,
    pub shop_name: String,
    pub notice: String,
    pub support: String,
    pub seo_title: String,
    pub description: String,
    pub mode: String,
    pub ttl: i32,
    pub gateway: String,
    pub pid: String,
    pub pay_type: String,
}
impl Shop {
    pub fn validate(&mut self, app: &App) -> Web<()> {
        for (value, max, required) in [
            (&mut self.shop_name, 30, true),
            (&mut self.notice, 200, false),
            (&mut self.support, 120, false),
            (&mut self.seo_title, 90, true),
            (&mut self.description, 250, true),
        ] {
            *value = value.trim().to_owned();
            if required && value.is_empty()
                || value.chars().count() > max
                || value.chars().any(char::is_control)
            {
                return Err(invalid("请检查店铺名称、公告、客服和 SEO 文本长度"));
            }
        }
        if !(5..=60).contains(&self.ttl)
            || !matches!(self.pay_type.as_str(), "" | "alipay" | "wxpay" | "qqpay")
        {
            return Err(invalid("支付方式或有效期不正确"));
        }
        self.gateway = self.gateway.trim().trim_end_matches('/').to_owned();
        self.pid = self.pid.trim().to_owned();
        if !self.gateway.is_empty() {
            self.gateway = crate::seo::validate_origin(&self.gateway)
                .ok_or(invalid("网关请填写完整 HTTPS 域名，不含路径"))?;
        }
        if self.pid.len() > 20 || !self.pid.bytes().all(|c| c.is_ascii_digit()) {
            return Err(invalid("商户号仅支持数字"));
        }
        match self.mode.as_str() {
            "off" => Ok(()),
            "demo" if app.demo => Ok(()),
            "epay" if self.live_ready(app) => Ok(()),
            "epay" => Err(invalid(
                "启用易支付前请设置 HTTPS 商城域名、网关、商户号和两份 RSA 密钥，并关闭模拟模式",
            )),
            _ => Err(invalid("该环境未启用模拟交易")),
        }
    }
    pub fn live_ready(&self, app: &App) -> bool {
        !app.demo
            && app.epay.is_some()
            && app.origin.starts_with("https://")
            && !self.gateway.is_empty()
            && !self.pid.is_empty()
    }
    pub fn resolve(&mut self, app: &App) {
        self.mode = match self.mode.as_str() {
            "auto" | "demo" if app.demo => "demo",
            "epay" if self.live_ready(app) => "epay",
            _ => "off",
        }
        .to_owned();
    }
}
impl App {
    pub async fn shop(&self) -> Web<Shop> {
        let mut shop:Shop=sqlx::query_as("SELECT shop_name,notice,support,seo_title,description,mode,ttl,gateway,pid,pay_type FROM settings").fetch_one(&self.pool).await?;
        shop.resolve(self);
        if shop.mode == "demo" {
            (shop.sample_card,shop.sample_file)=sqlx::query_as("SELECT min(number) FILTER (WHERE legacy_card IS NOT NULL), min(number) FILTER (WHERE file_id IS NOT NULL) FROM orders WHERE public_sample").fetch_one(&self.pool).await?;
        }
        shop.navigation = crate::admin::design::live(self, "nav").await?;
        Ok(shop)
    }
}
