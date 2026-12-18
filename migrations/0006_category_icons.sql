CREATE TABLE category_icons (
    slug text PRIMARY KEY REFERENCES categories(slug) ON DELETE CASCADE,
    revision text NOT NULL,
    content bytea NOT NULL
);
