#!/bin/sh
# check.sh TEST [NAME]: one test of the ledger. The takeover tests need the folder of the
# test databases in SAGA_DB_DIR. `cargo test` ignores them; here they run.
# check.sh server FILTER | corelib FILTER: tests inside the server and inside the core.
# check.sh recorded | stock | core | rights | browser | theme: a group of tests. The last two need
# PLAYWRIGHT; they take the main path and a few parts, all of e2e/parts takes longer.
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0

group() { # group NAME PACKAGE [PATTERN]: the test programs of a package, side by side
    out=$(mktemp -d)
    trap 'rm -rf "$out"' EXIT
    cargo test -p "$2" --tests --no-run --message-format=json 2>"$out/build" |
        sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | grep -E "/(${3:-.*})-[0-9a-f]+\$" >"$out/list"
    (cd "crates/${2#libreconta-}" && xargs -P 8 -I{} sh -c \
        '"$1" --quiet >"$2/$(basename "$1").out" 2>&1' sh {} "$out" <"$out/list")
    code=$?
    grep -E '^error' -A5 "$out/build" | head -20
    cat "$out"/*.out 2>/dev/null | grep -E 'panicked|FAILED' | cut -c1-300 | head -20
    cat "$out"/*.out 2>/dev/null | awk '/^test result/ { n++; p += $4; f += $6 }
        END { print p + 0 " passed, " f + 0 " failed in " n + 0 " programs"; exit !p }' || code=1
    [ $code -eq 0 ] && echo "PASS $1" || echo "FAIL $1"
    exit $code
}

browser() {
    data=$(mktemp -d)
    port=${CHECK_PORT:-7371}
    cargo build -q -p libreconta-server || exit 1
    LIBRECONTA_SETUP_CODE=cod-pentru-test "${CARGO_TARGET_DIR:-target}/debug/libreconta-server" \
        --data "$data/data" --port "$port" >/dev/null 2>&1 &
    server=$!
    trap 'kill $server; rm -rf "$data"' EXIT
    sleep 2
    out=$(PARTS=${PARTS-keys,names,typed,windows,theme,shell} LIBRECONTA_URL=http://127.0.0.1:$port node e2e/ui.mjs 2>&1)
    code=$?
    printf '%s\n' "$out" | grep -E 'FAILED|Error|passed' | cut -c1-300 | tail -5
    [ $code -eq 0 ] && echo "PASS browser" || echo "FAIL browser"
    exit $code
}

ignored=
case "$1" in
recorded) group recorded libreconta-core '[a-z0-9_]*replica' ;;
stock) group stock libreconta-core 'stock|stock_random' ;;
core) group core libreconta-core ;;
rights) group rights libreconta-server ;;
browser) browser ;;
theme) PARTS=theme,shell browser ;;
saga_takeover)
    ls "${SAGA_DB_DIR:?the folder of the SAGA C test databases}"/*/config.fdb >/dev/null || exit 1
    ignored=--include-ignored
    ;;
saga_link_cut)
    ls "${SAGA_DB_DIR:?the folder of the SAGA C test databases}"/tools-1/0001.fdb >/dev/null || exit 1
    ;;
esac
if [ "$1" = server ]; then
    out=$(cargo test -q -p libreconta-server --lib -- "$2" 2>&1)
elif [ "$1" = corelib ]; then
    out=$(cargo test -q -p libreconta-core --lib -- "$2" 2>&1)
else
    out=$(cargo test -q -p libreconta-core --test "$1" -- $ignored "$2" 2>&1)
fi
code=$?
printf '%s\n' "$out" | grep -E '^test result|panicked|^error|: [0-9]|diferă|egale' | cut -c1-300 | head -20
# A filter that matches no test proves nothing.
printf '%s\n' "$out" | grep -qE '^test result: ok\. [1-9]' || code=1
[ $code -eq 0 ] && echo "PASS $1 $2" || echo "FAIL $1 $2"
exit $code
