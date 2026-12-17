#!/bin/sh
# Run only during the first initialization of an empty postgres volume.
psql -X --username "$POSTGRES_USER" --dbname "$POSTGRES_DB" -v ON_ERROR_STOP=1 <<'SQL'
\getenv store_password XS_DB_PASSWORD
CREATE ROLE xs_store LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD :'store_password';
ALTER DATABASE xs OWNER TO xs_store;
SQL
