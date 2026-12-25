#!/bin/sh
# Signs a Windows release: takes the installer a GitHub Actions run built, writes its feed and signs it with the updater
# key as package-mac-app.sh does, checks both as the app would, and prints the commands that publish them. It publishes
# nothing itself.
#   sh scripts/release-windows.sh <run id> "What changed, one line"
set -eu
cd "$(dirname "$0")/.."
RUN="${1-}"
case "$RUN" in
  '' | *[!0-9]*) echo "usage: sh scripts/release-windows.sh <run id> \"What changed, one line\"" >&2; exit 2 ;;
esac
NOTES="${2-}"
REPO=josippapez/Wings
FEED=wings-latest-windows-x86_64.json
# Emptied first, so a try that fails leaves no feed an earlier one made.
DIR="$PWD/target/release/bundle/windows"
rm -rf "$DIR"
mkdir -p "$DIR"
KEY="${WINGS_UPDATER_KEY:-$HOME/.tauri/wings-updater.key}"
[ -f "$KEY" ] || { echo "No updater key at $KEY. Set WINGS_UPDATER_KEY to the native updater signing key." >&2; exit 1; }
KEY="$(cd "$(dirname "$KEY")" && pwd)/$(basename "$KEY")"

# The key signs only what this repo's own Windows workflow built from a commit pushed to main. A pull request from a fork
# brings a workflow and a branch of any name, so where the run and its commit come from is checked too.
run=$(gh api "repos/$REPO/actions/runs/$RUN" --jq '"\(.event) \(.head_repository.full_name) \(.head_branch) \(.path) \(.conclusion) \(.head_sha)"')
COMMIT="${run##* }"
[ "${run% *}" = "push $REPO main .github/workflows/windows.yml success" ] || { echo "Run $RUN isn't a push to $REPO's main that passed .github/workflows/windows.yml: $run" >&2; exit 1; }
git fetch --quiet "https://github.com/$REPO.git" main
git merge-base --is-ancestor "$COMMIT" FETCH_HEAD || { echo "Commit $COMMIT isn't on $REPO's main" >&2; exit 1; }
VERSION=$(git show "$COMMIT:apps/native/Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n 1)
[ -n "$VERSION" ] || { echo "Couldn't read the version of commit $COMMIT" >&2; exit 1; }

gh run download "$RUN" --repo "$REPO" --name "Wings installer for Windows" --dir "$DIR"
SETUP="Wings-$VERSION-windows-x86_64-setup.exe"
if [ "$(ls -A "$DIR")" != "$SETUP" ] || [ -L "$DIR/$SETUP" ] || [ ! -f "$DIR/$SETUP" ]; then
  echo "Run $RUN made something else than $SETUP, the version its commit says" >&2
  exit 1
fi
printf '%s\n' "$NOTES" > "$DIR/notes.md"

# Under other names until the app's own check has passed.
TMP="$DIR/pending"
mkdir "$TMP"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM
ln "$DIR/$SETUP" "$TMP/$SETUP"
SHA256=$(shasum -a 256 "$DIR/$SETUP" | awk '{print $1}')
SIZE=$(wc -c < "$DIR/$SETUP" | tr -d ' ')
export VERSION SETUP SHA256 SIZE NOTES
node -e 'const {VERSION,SETUP,SHA256,SIZE,NOTES}=process.env; require("fs").writeFileSync(process.argv[1], JSON.stringify({bundle_identifier:"dev.wings.app",version:VERSION,platform:"windows-x86_64",artifact:SETUP,size:Number(SIZE),sha256:SHA256,notes:NOTES})+"\n")' "$TMP/$FEED"
node_modules/.bin/tauri signer sign --private-key-path "$KEY" --password "${TAURI_SIGNING_PRIVATE_KEY_PASSWORD-}" "$TMP/$FEED"
[ -s "$TMP/$FEED.sig" ] || { echo "Signing did not produce the feed's signature" >&2; exit 1; }
sh ../../scripts/build.sh cargo run --quiet --manifest-path "$PWD/Cargo.toml" --features switch --example update_check -- "$TMP"
mv "$TMP/$FEED.sig" "$TMP/$FEED" "$DIR"

cat <<COMMANDS

Signed. Nothing is published yet. To publish it, run these in order:

gh release create windows-v$VERSION "$DIR/$SETUP" --repo $REPO --target $COMMIT --title "Wings $VERSION for Windows (beta)" --notes-file "$DIR/notes.md" --prerelease
gh release view windows-beta --repo $REPO >/dev/null 2>&1 || gh release create windows-beta --repo $REPO --target main --title "Windows beta" --notes "The newest Windows beta's update feed." --prerelease
gh release upload windows-beta "$DIR/$FEED" "$DIR/$FEED.sig" --repo $REPO --clobber
COMMANDS
