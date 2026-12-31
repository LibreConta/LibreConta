#!/bin/sh
# names.sh: no file calls the program by its old name, and the name SAGA stands only where the
# takeover of companies from SAGA C is meant. Prints each other place and fails.
cd "$(dirname "$0")/.." || exit 1

# Where the old name of the program must stay: what reads or moves the data of that version.
old='^(README\.md|crates/server/src/(start|native_window|console)\.rs|crates/server/ui/theme\.js|crates/core/src/order_file\.rs|installer/windows/(libreconta\.nsi|CITESTE-MA\.txt)|verify/(names\.sh|ledger\.tsv|history\.tsv|(red|mutation|edits)/old-books-move\..*)):'
bad=$(git grep -niE 'theosaga' -- . | grep -vE "$old")

# The code, the tests and the samples of the takeover, and the tables of old books, which
# must not change by a letter.
takeover='^(crates/core/src/(saga\.rs|saga/.*|firebird\.rs)|crates/core/tests/(saga_.*|data/saga-.*)|crates/core/examples/.*|crates/server/src/(saga_places|firebird_tool|api/saga(_tests)?)\.rs|crates/server/ui/saga\.js|e2e/parts/(saga|bridge)\.mjs|crates/core/src/schema/.*|verify/.*):'
# In the other files a line may speak of the takeover, name its files, or say who has no part here.
words='mod saga;|(din|în) _?SAGA C|SAGA C:|programul(ui)? SAGA C|C:\\+SAGA|SAGA C\.3\.0 / 0001|SAGA Software|(from|of|used|over from|about) SAGA C|SAGA C (folder|for|counts it)|SAGA_|/saga|saga(\.js|\.rs|_|::|"|Screens| )|(Saga|_saga)|Programul de referință este SAGA C'
bad="$bad
$(git grep -nE 'SAGA|[Ss]aga' -- . | grep -vE "$takeover" | grep -vE "$old" | grep -vE "POSAGA|SAGAGEA|$words")"

bad=$(printf '%s\n' "$bad" | sed '/^$/d')
[ -z "$bad" ] && echo "PASS names" && exit 0
printf '%s\n' "$bad" | cut -c1-200
echo "FAIL names"
exit 1
