#!/usr/bin/env bash
# Only on disposable release runners, after the clean-install checks.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${GITHUB_REF_NAME:-} == v1.0.0 ]]
[[ $# == 1 ]]
target=$(realpath "$1")
scripts=$(cd "$(dirname "$0")" && pwd)
fixtures=$(realpath "$scripts/../fixtures/compatibility")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
case "$target" in
    *.flatpak)
        old="FeedLizard-1.0.0-rc.2-$(uname -m).flatpak"
        app=io.github.feedlizard.FeedLizard
        # Use an independent library inside the sandbox for both versions.
        input="$HOME/.var/app/$app/data/upgrade"
        mkdir "$input"
        database="$input/library.sqlite3"
        launcher=(flatpak run --user "--env=FEEDLIZARD_DB_PATH=$database" "$app")
        install_bundle() { flatpak install --user -y --noninteractive --no-related "$1"; }
        ;;
    *.deb)
        dpkg --compare-versions "$(dpkg-deb -f "$target" Version)" gt "1.0.0~rc.2-3"
        old="feedlizard_1.0.0.rc.2-3_$(dpkg --print-architecture).deb"
        export XDG_DATA_HOME="$work/data" XDG_CONFIG_HOME="$work/config" XDG_CACHE_HOME="$work/cache"
        export XDG_STATE_HOME="$work/state" XDG_RUNTIME_DIR="$work/runtime"
        mkdir -m700 "$XDG_RUNTIME_DIR"
        input=$work
        database="$XDG_DATA_HOME/feedlizard/library.sqlite3"
        launcher=(env LD_BIND_NOW=1 feedlizard)
        install_bundle() { dpkg -i "$1"; }
        ;;
    *) exit 1 ;;
esac

curl -fsSL --retry 3 --max-time 120 --proto '=https' --proto-redir '=https' \
    "https://github.com/fagioli/FeedLizard-COSMIC/releases/download/v1.0.0-rc.2/$old" -o "$old"
sha256sum --ignore-missing -c "$fixtures/rc2.sha256"
if [[ $old == *.flatpak ]]; then
    flatpak uninstall --user --noninteractive -y "$app"
fi
install_bundle "$work/$old"
test "$("${launcher[@]}" --version)" = 'FeedLizard 1.0.0-rc.2'
test ! -e "$database"
cp "$fixtures"/{library.opml,atom.xml} "$input/"
cold=("$input/library.opml")
warm=("$input/atom.xml")
source "$scripts/test-reader.sh"

snapshot() {
    sqlite3 -readonly "$database" '
        SELECT id,stable_id,name,parent_id FROM folders ORDER BY 1;
        SELECT stable_id,display_name,normalized_url,folder_id FROM feeds ORDER BY 1;
        SELECT stable_id,title,is_read,is_starred FROM articles ORDER BY 1;'
}
snapshot > before
grep -F 'Second story|1|1' before
grep -F 'Technology' before
install_bundle "$target"
test "$("${launcher[@]}" --version)" = 'FeedLizard 1.0.0'
for attempt in first restart; do
    start --starred
    expect_sql 'PRAGMA user_version' 5
    expect_sql "SELECT is_read || is_starred $story" 11
    expect_sql 'PRAGMA integrity_check' ok
    stop
    test -z "$(sqlite3 -readonly "$database" 'PRAGMA foreign_key_check')"
    snapshot > "$attempt"
    diff -u before "$attempt"
done
echo "Passed RC2 to 1.0 upgrade and restart on $(uname -m) with ${target##*/}"
