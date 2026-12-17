-- Delivered orders remain immutable. A checkout only creates an order after payment.
ALTER TABLE settings
  ADD COLUMN shop_name text NOT NULL DEFAULT 'XS 数字商城',
  ADD COLUMN notice text NOT NULL DEFAULT '',
  ADD COLUMN support text NOT NULL DEFAULT '',
  ADD COLUMN seo_title text NOT NULL DEFAULT '软件授权卡密与数字资源',
  ADD COLUMN description text NOT NULL DEFAULT '浏览软件授权卡密、办公模板、设计素材与学习资源，了解使用方式和交付说明。',
  ADD COLUMN mode text NOT NULL DEFAULT 'auto' CHECK(mode IN ('auto','off','demo','epay')),
  ADD COLUMN ttl integer NOT NULL DEFAULT 15 CHECK(ttl BETWEEN 5 AND 60),
  ADD COLUMN gateway text NOT NULL DEFAULT '',
  ADD COLUMN pid text NOT NULL DEFAULT '',
  ADD COLUMN pay_type text NOT NULL DEFAULT '' CHECK(pay_type IN ('','alipay','wxpay','qqpay'));

ALTER TABLE files ALTER COLUMN content DROP NOT NULL,
  ADD COLUMN object_path text UNIQUE,
  ADD COLUMN store_id text,
  ADD COLUMN byte_size bigint,
  ADD COLUMN sha256 text,
  ADD CONSTRAINT file_source CHECK (
    (content IS NOT NULL AND object_path IS NULL AND store_id IS NULL) OR
    (content IS NULL AND object_path IS NOT NULL AND store_id IS NOT NULL AND
     byte_size IS NOT NULL AND byte_size>0 AND sha256 IS NOT NULL));

CREATE TABLE checkouts (
  number text PRIMARY KEY, owner_hash bytea NOT NULL, slug text NOT NULL REFERENCES products(slug),
  name text NOT NULL, price_cents integer NOT NULL CHECK(price_cents>0),
  file_id bigint REFERENCES files(id),
  channel text NOT NULL CHECK(channel IN ('epay','demo')),
  gateway text NOT NULL, pid text NOT NULL, pay_type text NOT NULL, platform_key bytea,
  state text NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','expired','paid','delivered')),
  created_at timestamptz NOT NULL DEFAULT now(), expires_at timestamptz NOT NULL,
  paid_at timestamptz, delivered_at timestamptz, trade_no text,
  next_query timestamptz NOT NULL DEFAULT now()+interval '60 seconds',
  CHECK ((channel='epay')=(platform_key IS NOT NULL)),
  CHECK ((state IN ('paid','delivered'))=(trade_no IS NOT NULL)),
  CHECK ((state IN ('paid','delivered'))=(paid_at IS NOT NULL)),
  CHECK ((state='delivered')=(delivered_at IS NOT NULL)),
  UNIQUE(gateway,pid,trade_no)
);
CREATE INDEX checkout_owner ON checkouts(owner_hash,created_at DESC);
CREATE INDEX checkout_expiry ON checkouts(expires_at) WHERE state='pending';
CREATE INDEX checkout_query ON checkouts(next_query) WHERE channel='epay' AND state IN ('pending','expired');
CREATE INDEX checkout_paid ON checkouts(paid_at) WHERE state='paid';
ALTER TABLE cards ADD COLUMN reserved_for text UNIQUE REFERENCES checkouts(number),
  ADD CONSTRAINT card_one_state CHECK(sold_at IS NULL OR reserved_for IS NULL);
CREATE INDEX cards_free ON cards(slug,id) WHERE sold_at IS NULL AND reserved_for IS NULL;
CREATE OR REPLACE VIEW storefront AS SELECT p.*, c.name AS category_name,
  CASE WHEN p.kind='card' THEN (SELECT count(*) FROM cards WHERE slug=p.slug AND sold_at IS NULL AND reserved_for IS NULL) END AS stock,
  (SELECT id FROM files WHERE slug=p.slug ORDER BY id DESC LIMIT 1) AS file_id
  FROM products p JOIN categories c ON c.slug=p.category;

CREATE VIEW order_overview AS
  SELECT c.number,c.owner_hash,c.slug,c.name,c.price_cents,c.file_id,c.file_id IS NULL AS is_card,
    o.card_id,c.state,c.channel,c.created_at,c.expires_at,c.paid_at,c.trade_no
  FROM checkouts c LEFT JOIN orders o ON o.number=c.number
  UNION ALL
  SELECT o.number,o.owner_hash,o.slug,o.name,o.price_cents,o.file_id,
    (o.card_id IS NOT NULL OR o.legacy_card IS NOT NULL),o.card_id,'delivered','demo',o.created_at,
    NULL::timestamptz,o.created_at,NULL::text
  FROM orders o WHERE NOT o.public_sample AND NOT EXISTS(SELECT 1 FROM checkouts c WHERE c.number=o.number);
