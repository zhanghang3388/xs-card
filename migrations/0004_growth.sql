CREATE INDEX payments_by_time ON checkouts(channel,paid_at) WHERE paid_at IS NOT NULL;
CREATE TABLE guides (
  slug text PRIMARY KEY, title text NOT NULL, summary text NOT NULL, body text NOT NULL,
  product text REFERENCES products(slug), published boolean NOT NULL DEFAULT false,
  updated_at timestamptz NOT NULL DEFAULT now(), published_at timestamptz
);
CREATE INDEX guides_recent ON guides(updated_at DESC) WHERE published;
CREATE TABLE homepage (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  kind text NOT NULL CHECK(kind IN ('slide','nav','pick')), title text NOT NULL,
  caption text NOT NULL DEFAULT '', button text NOT NULL DEFAULT '', destination text NOT NULL,
  position integer NOT NULL, enabled boolean NOT NULL DEFAULT true,
  revision text NOT NULL DEFAULT '', photo bytea
);
CREATE UNIQUE INDEX unique_pick ON homepage(destination) WHERE kind='pick';
ALTER TABLE settings ADD COLUMN totp_key bytea, ADD COLUMN totp_last bigint,
  ADD COLUMN recovery_hash bytea;
CREATE TABLE totp_setup (
  session bytea PRIMARY KEY REFERENCES admin_sessions(digest) ON DELETE CASCADE,
  secret bytea NOT NULL, recovery_hash bytea NOT NULL, expires_at timestamptz NOT NULL
);
ALTER TABLE checkouts ADD COLUMN client_hash bytea;
CREATE INDEX recent_clients ON checkouts(client_hash,created_at);
CREATE TABLE traffic (client bytea NOT NULL, bucket text NOT NULL, started timestamptz NOT NULL,
  hits integer NOT NULL, PRIMARY KEY(client,bucket));
CREATE TABLE challenges (ticket bytea PRIMARY KEY, client bytea NOT NULL, slug text NOT NULL,
  answer bytea NOT NULL, expires_at timestamptz NOT NULL);
CREATE INDEX challenge_expiry ON challenges(expires_at);
