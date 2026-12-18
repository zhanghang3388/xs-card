//! Optional local catalog import and storefront navigation.
#[derive(serde::Deserialize)]
pub struct Product {
    pub slug: String,
    pub name: String,
    pub cover: String,
    pub icon: String,
    pub theme: String,
    pub price: String,
    pub stock: Option<u16>,
    pub details: String,
}

#[derive(serde::Deserialize)]
pub struct Section {
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub items: Vec<Product>,
}

pub struct Shortcut {
    pub name: &'static str,
    pub icon: &'static str,
    pub target: &'static str,
}

const fn shortcut(name: &'static str, icon: &'static str, target: &'static str) -> Shortcut {
    Shortcut { name, icon, target }
}

pub const SHORTCUTS: &[Shortcut] = &[
    shortcut("软件授权", "apps", "software"),
    shortcut("AI 工具", "spark", "ai"),
    shortcut("视频剪辑", "video", "video"),
    shortcut("效率办公", "briefcase", "office"),
    shortcut("设计素材", "layers", "design"),
    shortcut("PPT 模板", "slides", "slides"),
    shortcut("摄影预设", "camera", "photo"),
    shortcut("编程开发", "code", "code"),
    shortcut("视频课程", "play", "learning"),
    shortcut("电子书籍", "book", "books"),
];

pub const SHORTCUT_ICONS: &[(&str, &str)] = &[
    ("apps", "应用"),
    ("spark", "AI"),
    ("account", "账号"),
    ("mail", "邮箱"),
    ("key", "密钥"),
    ("cloud", "云端"),
    ("file", "文件"),
    ("video", "视频"),
    ("briefcase", "办公"),
    ("layers", "图层"),
    ("slides", "演示"),
    ("camera", "摄影"),
    ("code", "开发"),
    ("play", "播放"),
    ("book", "书籍"),
];

#[derive(sqlx::FromRow)]
pub struct CategoryShortcut {
    pub target: String,
    #[sqlx(skip)]
    pub category: String,
    #[sqlx(skip)]
    pub icon_url: Option<String>,
    pub title: String,
    pub icon: String,
    pub position: i32,
    pub enabled: bool,
}

impl CategoryShortcut {
    pub fn name(&self) -> &str {
        if self.title.is_empty() {
            &self.category
        } else {
            &self.title
        }
    }
}

impl crate::App {
    pub async fn shortcuts(
        &self,
        groups: &[crate::db::Category],
    ) -> sqlx::Result<Vec<CategoryShortcut>> {
        let mut saved: std::collections::HashMap<_, _> = sqlx::query_as::<_, CategoryShortcut>(
            "SELECT target, title, icon, position, enabled FROM category_shortcuts",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|row| (row.target.clone(), row))
        .collect();
        // An explicitly disabled preset must stay hidden, even if all are disabled.
        let presets = SHORTCUTS.iter().enumerate().map(|(i, link)| {
            let visible = !matches!(link.target, "software" | "design" | "office");
            let group = groups.iter().find(|group| group.slug == link.target);
            (
                link.target,
                link.name,
                link.icon,
                (i as i32 + 1) * 10,
                visible,
                group.and_then(|g| g.icon_url.as_ref()),
            )
        });
        let categories = groups
            .iter()
            .filter(|group| !SHORTCUTS.iter().any(|link| link.target == group.slug))
            .map(|group| {
                (
                    group.slug.as_str(),
                    group.name.as_str(),
                    "apps",
                    group.position,
                    false,
                    group.icon_url.as_ref(),
                )
            });
        let mut links = Vec::new();
        for (target, name, icon, position, enabled, icon_url) in presets.chain(categories) {
            let mut link = saved.remove(target).unwrap_or_else(|| CategoryShortcut {
                target: target.to_owned(),
                category: String::new(),
                icon_url: None,
                title: String::new(),
                icon: icon.to_owned(),
                position,
                enabled,
            });
            link.category = name.to_owned();
            link.icon_url = icon_url.cloned();
            links.push(link);
        }
        links.sort_by(|a, b| (a.position, &a.target).cmp(&(b.position, &b.target)));
        Ok(links)
    }
}

pub fn collection(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "video" => &["cut-studio", "titles", "video-course"],
        "slides" => &["report", "pitch"],
        "photo" => &["portrait", "lightroom-kit"],
        "code" => &["dev-assist", "rust"],
        "learning" => &["rust", "video-course"],
        "books" => &["photo-book", "office-book"],
        _ => return None,
    })
}
