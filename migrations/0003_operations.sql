ALTER TABLE products
  ADD COLUMN rich_text text NOT NULL DEFAULT '',
  ADD COLUMN terms text NOT NULL DEFAULT '',
  ADD COLUMN meta_title text NOT NULL DEFAULT '',
  ADD COLUMN meta_description text NOT NULL DEFAULT '',
  ADD COLUMN faq text NOT NULL DEFAULT '';
CREATE TABLE covers (
  slug text PRIMARY KEY REFERENCES products(slug),
  revision text NOT NULL, content bytea NOT NULL
);
ALTER TABLE cards ADD COLUMN batch text NOT NULL DEFAULT '初始库存',
  ADD COLUMN disabled_at timestamptz,
  ADD CONSTRAINT disabled_unused CHECK(disabled_at IS NULL OR (sold_at IS NULL AND reserved_for IS NULL));
CREATE INDEX cards_batch ON cards(slug,batch,id DESC);
CREATE TABLE promotions (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  slug text REFERENCES products(slug), code text UNIQUE, discount integer NOT NULL CHECK(discount>0),
  starts timestamptz NOT NULL, ends timestamptz NOT NULL, enabled boolean NOT NULL DEFAULT true,
  CHECK(ends>starts AND (code IS NOT NULL OR slug IS NOT NULL))
);
CREATE INDEX active_sales ON promotions(slug,starts,ends) WHERE enabled AND code IS NULL;
ALTER TABLE checkouts ADD COLUMN base_cents integer, ADD COLUMN sale_cents integer NOT NULL DEFAULT 0,
  ADD COLUMN coupon_cents integer NOT NULL DEFAULT 0, ADD COLUMN promo_id bigint REFERENCES promotions(id),
  ADD CONSTRAINT checkout_pricing CHECK(base_cents IS NULL OR base_cents=price_cents+sale_cents+coupon_cents);
-- Keep the existing storefront column order for CREATE OR REPLACE VIEW.
CREATE OR REPLACE VIEW storefront AS SELECT p.slug,p.category,p.name,p.cover,p.icon,p.theme,p.price_cents,p.details,
  p.kind,p.published,p.position,p.created_at,c.name AS category_name,
  CASE WHEN p.kind='card' THEN (SELECT count(*) FROM cards WHERE slug=p.slug AND sold_at IS NULL AND reserved_for IS NULL AND disabled_at IS NULL) END AS stock,
  (SELECT id FROM files WHERE slug=p.slug ORDER BY id DESC LIMIT 1) AS file_id,
  p.rich_text,p.terms,p.meta_title,p.meta_description,p.faq,coalesce(img.revision,'') AS revision,
  coalesce((SELECT max(discount) FROM promotions WHERE enabled AND slug=p.slug AND code IS NULL AND starts<=now() AND ends>now() AND discount<p.price_cents),0) AS sale_cents
  FROM products p JOIN categories c ON c.slug=p.category LEFT JOIN covers img ON img.slug=p.slug;

CREATE TABLE order_contacts (
  number text PRIMARY KEY, mailbox bytea NOT NULL, address_hash bytea NOT NULL,
  verified_at timestamptz NOT NULL DEFAULT now(), notified_at timestamptz,
  next_try timestamptz NOT NULL DEFAULT now(), attempts integer NOT NULL DEFAULT 0
);
CREATE TABLE mail_challenges (
  ticket bytea PRIMARY KEY, number text NOT NULL, mailbox bytea NOT NULL, address_hash bytea NOT NULL,
  code_hash bytea NOT NULL, attempts integer NOT NULL DEFAULT 0,
  created_at timestamptz NOT NULL DEFAULT now(), consumed boolean NOT NULL DEFAULT false
);
CREATE INDEX challenge_address ON mail_challenges(address_hash,created_at);
CREATE INDEX challenge_number ON mail_challenges(number,created_at);
CREATE TABLE order_access (
  number text NOT NULL REFERENCES orders(number), viewer bytea NOT NULL,
  expires_at timestamptz NOT NULL DEFAULT now()+interval '30 days', PRIMARY KEY(number,viewer)
);
