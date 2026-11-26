#!/bin/sh
# Regenerate the upstream-upgrade baselines and test fixtures.
#
# Usage (from crates/sonarr-db):
#   tools/gen_upgrade_fixtures.sh <upstream develop checkout> <upstream v4 (main) checkout>
#
# Writes:
#   ../../migrations/{main,log}/baseline/upstream_v217.sql
#       the schema stable upstream Sonarr v4 leaves behind (test fixture source;
#       the app never creates it)
#   tests/fixtures/upgrade/main/upgraded_from_v217.sql
#       what upstream develop makes of that database: the v4 migrations, then
#       every develop migration v4 lacks (207, 208, 218..241) in version order
#   tests/fixtures/upgrade/main/develop_vNNN.sql
#       a database upstream develop left at intermediate version NNN
set -eu

DEV="$1/src/NzbDrone.Core/Datastore/Migration"
V4="$2/src/NzbDrone.Core/Datastore/Migration"
OUT_FIX=tests/fixtures/upgrade/main
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$OUT_FIX"

for kind in main log; do
    python3 tools/emulate.py "$V4" "$kind" "$TMP/$kind.217.db" > "$TMP/$kind.217.review"
    python3 tools/gen_baseline.py "$V4" "$kind" "$TMP/$kind.217.db" \
        "../../migrations/$kind/baseline/upstream_v217.sql" \
        --purpose fixture --source "upstream Sonarr v4, branch main (latest stable release)"
done

python3 tools/emulate.py "$DEV" main "$TMP/up.db" --start "$V4" > "$TMP/up.review"
python3 tools/gen_baseline.py "$DEV" main "$TMP/up.db" "$OUT_FIX/upgraded_from_v217.sql" \
    --purpose fixture \
    --source "upstream v4 migrations, then the develop migrations v4 lacks, in version order"

for v in $(ls "$DEV" | sed -n 's/^\([0-9][0-9]*\)_.*\.cs$/\1/p' | sort -n); do
    v=$(echo "$v" | sed "s/^0*\([0-9]\)/\1/")
    if [ "$v" -gt 217 ] && [ "$v" -lt 241 ]; then
        python3 tools/emulate.py "$DEV" main "$TMP/dev$v.db" --max-version "$v" > /dev/null
        python3 tools/gen_baseline.py "$DEV" main "$TMP/dev$v.db" \
            "$OUT_FIX/develop_v$v.sql" --purpose fixture \
            --source "upstream develop stopped at migration $v"
    fi
done
