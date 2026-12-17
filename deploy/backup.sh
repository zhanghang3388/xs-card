#!/bin/sh
set -eu
umask 077
backup() (
  stamp=$(date -u +%Y%m%dT%H%M%SZ)
  folder=/backups/$stamp
  mkdir "$folder"
  cd "$folder"
  test "$(psql -XAt -v ON_ERROR_STOP=1 -c 'SELECT count(*) FROM settings')" = 1
  pg_dump --no-owner --no-acl -Fc -f store.dump
  pg_restore --list store.dump >/dev/null
  tar -C /objects -cf objects.tar .
  sha256sum store.dump objects.tar > SHA256SUMS
  echo "Backup completed: $stamp"
)
if [ "${1:-once}" = loop ]; then
  until [ "$(psql -XAt -c 'SELECT count(*) FROM settings' 2>/dev/null || true)" = 1 ]; do sleep 10; done
  while :; do backup; sleep 86400; done
else
  backup
fi
