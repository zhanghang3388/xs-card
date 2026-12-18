CREATE TABLE product_images (
    slug text NOT NULL REFERENCES products(slug) ON DELETE CASCADE,
    number integer NOT NULL CHECK (number > 0),
    revision text NOT NULL UNIQUE,
    position integer NOT NULL,
    content bytea NOT NULL,
    thumbnail bytea NOT NULL,
    PRIMARY KEY (slug, number)
);
