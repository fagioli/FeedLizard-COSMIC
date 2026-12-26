#!/usr/bin/env bash
# Sourced after test-reader.sh in the disposable package tests. The caller
# points the installed app at a new database, including inside Flatpak.
# shellcheck disable=SC2154
set -euo pipefail
test ! -e "$database"
sqlite3 -bail "$database" < "$scripts/../fixtures/compatibility/library-v5.sql"

snapshot() {
    sqlite3 -readonly -bail "$1" "
        SELECT id,stable_id,name,parent_id FROM folders ORDER BY 1;
        SELECT stable_id,display_name,normalized_url,folder_id FROM feeds ORDER BY 1;
        SELECT stable_id,title,is_read,is_starred FROM articles ORDER BY 1;
        SELECT article_id,full_text,progress,paged,anchor FROM reading_positions ORDER BY 1,2;
        SELECT article_id FROM article_fts WHERE article_fts MATCH 'second' ORDER BY 1;"
}

check_database() {
    test "$(sqlite3 -readonly "$1" 'PRAGMA user_version')" = "$2"
    test "$(sqlite3 -readonly "$1" 'PRAGMA integrity_check')" = ok
    test -z "$(sqlite3 -readonly "$1" 'PRAGMA foreign_key_check')"
}

check_database "$database" 5
snapshot "$database" > "$database.before"
grep -F 'Second story|1|1' "$database.before"
grep -F 'Technology' "$database.before"
grep -F '|0|0.375|1|12' "$database.before"
for attempt in first restart; do
    start --starred
    expect_sql 'PRAGMA user_version' 11
    expect_sql "SELECT is_read || is_starred $story" 11
    stop
    check_database "$database" 11
    snapshot "$database" > "$database.$attempt"
    diff -u "$database.before" "$database.$attempt"
    backups=("$database".pre-v5-*.sqlite3)
    test "${#backups[@]}" -eq 1
    test -f "${backups[0]}"
    check_database "${backups[0]}" 5
    snapshot "${backups[0]}" > "$database.rollback"
    diff -u "$database.before" "$database.rollback"
done
echo "Passed 1.0 library upgrade, restart and backup checks on $(uname -m)"
