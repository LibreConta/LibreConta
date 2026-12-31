#!/bin/bash
# firebird.sh DATABASE: runs the script of its input on that database with the isql-fb of the Docker
# image lc-firebird. For LIBRECONTA_ISQL, on a computer without Firebird. The database is worked on
# in a copy beside this file, because Docker may see another /tmp than the tests do.
set -eu
work=$(mktemp -d "$(cd "$(dirname "$0")" && pwd)/.firebird-XXXXXX")
trap 'rm -rf "$work"' EXIT
cp "$1" "$work/baza.fdb"
docker run --rm -i --network none -u "$(id -u):$(id -g)" -e FIREBIRD_TMP=/tmp -e FIREBIRD_LOCK=/tmp \
  -v "$work:/db" lc-firebird isql-fb -q -b -ch WIN1252 -user SYSDBA /db/baza.fdb
cat "$work/baza.fdb" > "$1"
