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
