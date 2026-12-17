CREATE TABLE settings (
  singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
  password_hash text NOT NULL,
  key_check bytea NOT NULL,
  failures integer NOT NULL DEFAULT 0,
  locked_until timestamptz
);
CREATE TABLE admin_sessions (
  digest bytea PRIMARY KEY,
  expires_at timestamptz NOT NULL
);
CREATE TABLE categories (
  slug text PRIMARY KEY, name text NOT NULL, summary text NOT NULL, position integer NOT NULL
);
CREATE TABLE products (
  slug text PRIMARY KEY, category text NOT NULL REFERENCES categories(slug),
  name text NOT NULL, cover text NOT NULL, icon text NOT NULL, theme text NOT NULL,
  price_cents integer NOT NULL CHECK (price_cents>0), details text NOT NULL,
  kind text NOT NULL CHECK(kind IN ('card','file')), published boolean NOT NULL DEFAULT false,
  position integer NOT NULL DEFAULT 0, created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE cards (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  slug text NOT NULL REFERENCES products(slug), ciphertext bytea NOT NULL,
  fingerprint bytea NOT NULL UNIQUE,
  created_at timestamptz NOT NULL DEFAULT now(), sold_at timestamptz
);
CREATE INDEX cards_available ON cards(slug,id) WHERE sold_at IS NULL;
CREATE TABLE files (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  slug text NOT NULL REFERENCES products(slug), filename text NOT NULL, content bytea NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX files_current ON files(slug,id DESC);
CREATE TABLE orders (
  number text PRIMARY KEY, owner_hash bytea, public_sample boolean NOT NULL DEFAULT false,
  slug text NOT NULL, name text NOT NULL, price_cents integer NOT NULL CHECK (price_cents>0),
  card_id bigint UNIQUE REFERENCES cards(id), file_id bigint REFERENCES files(id),
  legacy_card bytea, legacy_file bytea,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK (public_sample = (owner_hash IS NULL)),
  CHECK (num_nonnulls(card_id,file_id,legacy_card,legacy_file)=1)
);
CREATE INDEX orders_recent ON orders(created_at DESC);
CREATE INDEX orders_buyer ON orders(owner_hash,created_at DESC);
CREATE TABLE audit_log (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, action text NOT NULL, subject text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE VIEW storefront AS SELECT p.*, c.name AS category_name,
  CASE WHEN p.kind='card' THEN (SELECT count(*) FROM cards WHERE slug=p.slug AND sold_at IS NULL) END AS stock,
  (SELECT id FROM files WHERE slug=p.slug ORDER BY id DESC LIMIT 1) AS file_id
  FROM products p JOIN categories c ON c.slug=p.category;
