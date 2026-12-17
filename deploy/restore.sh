#!/bin/sh
# Always restore to a fresh database and a fresh directory, never overwrite a live store.
set -eu
umask 077
case "${1:-}" in ????????T??????Z) ;; *) echo 'Expected a UTC backup timestamp' >&2; exit 1 ;; esac
case "$1" in *[!0-9TZ]*) exit 1 ;; esac
cd "/backups/$1"
sha256sum -c SHA256SUMS
pg_restore --list store.dump >/dev/null
target="xs_restore_$(date -u +%Y%m%d%H%M%S)"
mkdir "/backups/$target"
createdb --owner=xs_store "$target"
pg_restore --list store.dump | grep -v ' SCHEMA - public ' > "/backups/$target.list"
pg_restore -d "$target" --role=xs_store --single-transaction --no-owner --no-acl --no-comments --use-list="/backups/$target.list" store.dump
psql -X -v ON_ERROR_STOP=1 -d "$target" -c 'SELECT (SELECT count(*) FROM products) AS products, (SELECT count(*) FROM orders) AS deliveries;'
tar -C "/backups/$target" -xf objects.tar
echo "Restored database $target and objects under /backups/$target. Live service unchanged."
