#!/usr/bin/env bash
set -euo pipefail
# rig/install.sh -- install the rig/ tree of a git TAG as a release (dcontroller#259, intake design
# point 2): /opt/rig-live/<tag>, then the `current` link, then the user units.
#
# The root is shared (dcontroller#293): /opt/rig-live (airuleset made it, dcontroller:dcontroller 0755)
# so camera-box's account and the peers' CI source the lease client from
# /opt/rig-live/current/lib/rig-lease.sh. So a release is world-readable and read-only whatever the
# installing account's umask: directories and executables 0555, files 0444 (nothing in rig/ is secret:
# no literal password, token or key, .claude/rules/rig.md). ~/rig-live is retired.
#
# The rig runs only from an installed release, never from a checkout: a branch switch in a dev
# checkout must never change what runs. So this script installs `git archive <tag> rig/` of a tag on
# main and never reads the working tree. It verifies every installed file against the tag's own tree
# (blob hash and exec bit, nothing missing, nothing extra), sets the release's fixed modes, moves the
# `current` link atomically (one rename), copies the units of the INSTALLED release into
# ~/.config/systemd/user/ and runs `systemctl --user daemon-reload`. It never enables, starts,
# restarts or stops a unit: a batch's own step does that. Fetch first (`git fetch origin --tags`):
# main's CI tags each merge.
#
# Exit codes: 0 installed (or dry run done), 1 refused or failed (the reason is logged), 2 usage.

usage() {
  cat >&2 <<'EOF'
Usage: rig/install.sh [--dry-run] [--repo DIR] [--main-ref REF] [--prefix DIR] [--units-dir DIR] <tag>
  --dry-run        check the tag and an existing release, print every step; change nothing
  --repo DIR       the git repository holding the tag (default: the one this script is in)
  --main-ref REF   the tag's commit must be on this ref (default: refs/remotes/origin/main)
  --prefix DIR     where releases live (default: $RIG_LIVE_ROOT, else /opt/rig-live)
  --units-dir DIR  where user units go (default: ${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user)
Env: RIG_LIVE_ROOT          the release root when --prefix is not given (default: /opt/rig-live)
     RIG_INSTALL_SYSTEMCTL  the systemctl to call (default: systemctl)
EOF
  exit 2
}

log() { printf '%s [rig-install] %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >&2; }
die() {
  log "ERROR: $*"
  exit 1
}

DRY_RUN=0
REPO=""
MAIN_REF="refs/remotes/origin/main"
PREFIX="${RIG_LIVE_ROOT:-/opt/rig-live}"
UNITS_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
SYSTEMCTL="${RIG_INSTALL_SYSTEMCTL:-systemctl}"
TAG=""

while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1 ;;
    --repo | --main-ref | --prefix | --units-dir)
      [ $# -ge 2 ] || usage
      case "$1" in
        --repo) REPO="$2" ;;
        --main-ref) MAIN_REF="$2" ;;
        --prefix) PREFIX="$2" ;;
        --units-dir) UNITS_DIR="$2" ;;
      esac
      shift
      ;;
    -h | --help) usage ;;
    -*)
      log "unknown option: $1"
      usage
      ;;
    *)
      [ -z "$TAG" ] || usage
      TAG="$1"
      ;;
  esac
  shift
done
[ -n "$TAG" ] || usage
[ -n "$REPO" ] || REPO="$(dirname "${BASH_SOURCE[0]}")"
REPO="$(git -C "$REPO" rev-parse --show-toplevel)" || die "--repo $REPO is not inside a git repository"

# A tag name becomes a directory name: plain characters only, never `current` or a dot name.
case "$TAG" in
  current | .* | *[!A-Za-z0-9._+-]*) die "refusing tag name '$TAG' (letters, digits and . _ + - only; not 'current')" ;;
esac

git_() { git -C "$REPO" -c core.quotePath=false "$@"; }

log "repo=$REPO tag=$TAG main_ref=$MAIN_REF prefix=$PREFIX units_dir=$UNITS_DIR dry_run=$DRY_RUN"

# 1. The tag: a real tag on main (never a branch, a commit or the working tree) that carries rig/.
git_ rev-parse --verify -q "refs/tags/$TAG" >/dev/null ||
  die "no tag '$TAG' in $REPO (a branch, a commit or the working tree is never installed)"
COMMIT="$(git_ rev-parse --verify "refs/tags/$TAG^{commit}")"
git_ rev-parse --verify -q "$MAIN_REF" >/dev/null || die "no $MAIN_REF in $REPO (run git fetch origin first)"
git_ merge-base --is-ancestor "$COMMIT" "$MAIN_REF" ||
  die "tag $TAG ($COMMIT) is not on $MAIN_REF: only a tag of main is installed"
git_ cat-file -e "$COMMIT:rig" 2>/dev/null || die "tag $TAG ($COMMIT) has no rig/ tree"

# The tag's rig/ tree, one line per file: "<x|-> <blob sha><TAB><path below rig/>", sorted by path.
TAB="$(printf '\t')"
WANT="$(git_ ls-tree -r --full-tree "$COMMIT" -- rig |
  awk -F '\t' '{split($1, m, " "); sub(/^rig\//, "", $2); print m[1] " " m[3] "\t" $2}' |
  LC_ALL=C sort -t "$TAB" -k2)"
[ -n "$WANT" ] || die "tag $TAG has an empty rig/ tree"
ODD="$(printf '%s\n' "$WANT" | grep -vE '^(100644|100755) ' || true)"
[ -z "$ODD" ] || die "tag $TAG has a rig/ entry that is not a plain file (symlink or submodule): ${ODD%%$'\n'*}"
WANT="$(printf '%s\n' "$WANT" | sed -e 's/^100755 /x /' -e 's/^100644 /- /')"
FILES="$(printf '%s\n' "$WANT" | wc -l)"
UNITS="$(printf '%s\n' "$WANT" | cut -f2 | grep -E '^units/[^/]+\.(service|timer|path|socket|target)$' | sed 's|^units/||' || true)"
log "tag $TAG = commit $COMMIT, rig/ has $FILES files, units: ${UNITS//$'\n'/ }"

DEST="$PREFIX/$TAG"
CURRENT="$PREFIX/current"
# The release's manifest (dcontroller#293, the trust boundary decided 19.12.2026 by airuleset and
# camera-box): `sha256sum` lines of every file, paths below the release root, sorted. A caller copies
# its pins (tag + sha256 per file, in its own repo) from it; it is never read at run time as the
# trusted list. Published beside the release before `current` moves and never changed in place.
MANIFEST="$PREFIX/$TAG.sha256"
manifest_of() {
  (cd "$1" && find . -type f -printf '%P\n' | LC_ALL=C sort | while IFS= read -r f; do sha256sum -- "$f"; done)
}
# The tag's own manifest, from its blobs (WANT's order: by path): known before anything is installed,
# so a differing published one refuses the install (and the dry run) before any change.
TAG_MANIFEST="$(printf '%s\n' "$WANT" | while IFS="$TAB" read -r head path; do
  sum="$(git_ cat-file blob "${head#* }" | sha256sum)" || exit 1
  printf '%s  %s\n' "${sum%% *}" "$path"
done)" || die "could not read a blob of tag $TAG for its manifest"
[ "$(printf '%s\n' "$TAG_MANIFEST" | grep -cE '^[0-9a-f]{64}  ')" -eq "$FILES" ] ||
  die "could not hash every one of the $FILES files of tag $TAG for its manifest"
# manifest_state: "missing", "matches" or "differs" (a symlink or another content).
manifest_state() {
  if [ ! -e "$MANIFEST" ] && [ ! -L "$MANIFEST" ]; then
    echo missing
  elif [ ! -L "$MANIFEST" ] && [ -f "$MANIFEST" ] && [ "$(cat -- "$MANIFEST")" = "$TAG_MANIFEST" ]; then
    echo matches
  else
    echo differs
  fi
}
MANIFEST_REFUSED="the manifest $MANIFEST differs from tag $TAG: a published manifest is never changed in place; move it aside first"
[ ! -L "$DEST" ] || die "$DEST is a symlink: a release is a directory of its own"
if [ -e "$CURRENT" ] && [ ! -L "$CURRENT" ]; then
  die "$CURRENT exists and is not a link: move it aside first"
fi
# The root is shared (dcontroller#293): every lease account must read and enter it, or no release in it
# reaches them. airuleset makes /opt/rig-live 0755; a root this install makes is 0755 too (below).
if [ -d "$PREFIX" ] && [ -z "$(find "$PREFIX" -maxdepth 0 -perm -005)" ]; then
  die "the release root $PREFIX (mode $(stat -c %a "$PREFIX")) is not readable by other accounts: the lease users could not source the client (it must be o+rx, e.g. 0755)"
fi

# verify_tree DIR [release]: DIR holds exactly the tag's files, each with the tag's blob hash and
# exec bit, and no empty directory; an installed release ("release") also has no write bit anywhere
# and the fixed modes (directories and executables 0555, files 0444): every lease user can read it.
verify_tree() {
  local dir="$1" kind="${2:-}" got extra
  got="$(cd "$dir" && find . -mindepth 1 ! -type d -printf '%P\n' | LC_ALL=C sort | while IFS= read -r f; do
    if [ -L "$f" ] || [ ! -f "$f" ]; then
      printf '? not-a-plain-file\t%s\n' "$f"
      continue
    fi
    x=-
    [ -x "$f" ] && x=x
    printf '%s %s\t%s\n' "$x" "$(git hash-object --no-filters -- "$f")" "$f"
  done)"
  extra="$(cd "$dir" && find . -mindepth 1 -type d -empty -printf 'empty directory %P\n')"
  if [ "$kind" = release ]; then
    extra+="$(cd "$dir" && find . -perm /222 -printf '\nwritable %P')"
    extra+="$(cd "$dir" && find . \( \( -type d ! -perm 0555 \) -o \( -type f -perm /111 ! -perm 0555 \) \
      -o \( -type f ! -perm /111 ! -perm 0444 \) \) -printf '\nmode %m %p')"
  fi
  if [ "$got" != "$WANT" ] || [ -n "$extra" ]; then
    log "verify $dir against tag $TAG: MISMATCH (< tag, > on disk)"
    diff <(printf '%s\n' "$WANT") <(printf '%s\n' "$got") | head -20 >&2 || true
    [ -z "$extra" ] || printf '%s\n' "$extra" | sed '/^$/d' | head -20 >&2
    return 1
  fi
  log "verify $dir against tag $TAG: all $FILES files match (blob hash + exec bit, nothing extra)"
}

if [ "$DRY_RUN" = 1 ]; then
  if [ -e "$DEST" ]; then
    verify_tree "$DEST" release || die "dry run: $DEST exists and differs from tag $TAG: the install would refuse"
    log "dry run: $DEST matches the tag: would reuse it"
  else
    log "dry run: would extract rig/ of $TAG into $DEST, verify it and set its modes (dirs and executables 0555, files 0444)"
  fi
  case "$(manifest_state)" in
    matches) log "dry run: the manifest $MANIFEST matches the tag: would keep it" ;;
    missing) log "dry run: would publish the manifest $MANIFEST (sha256 of every file, 0444)" ;;
    *) die "dry run: $MANIFEST_REFUSED (the install would refuse)" ;;
  esac
  log "dry run: would point $CURRENT at $TAG (now: $(readlink "$CURRENT" 2>/dev/null || echo none))"
  while IFS= read -r u; do
    [ -z "$u" ] || log "dry run: would copy units/$u into $UNITS_DIR/"
  done <<<"$UNITS"
  log "dry run: would run '$SYSTEMCTL --user daemon-reload' (never enable or start a unit)"
  log "dry run: nothing changed"
  exit 0
fi

STAGE=""
STARTED=0
on_exit() {
  local rc=$?
  if [ -n "$STAGE" ] && [ -e "$STAGE" ]; then
    chmod -R u+w "$STAGE" 2>/dev/null || true
    rm -rf "$STAGE"
  fi
  rm -f "$PREFIX/.current.$$" "$PREFIX/.$TAG.sha256.$$"
  if [ "$STARTED" = 1 ] && [ "$rc" -ne 0 ]; then
    printf '%s tag=%s commit=%s failed rc=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$TAG" "$COMMIT" "$rc" \
      >>"$PREFIX/install.log" || true
  fi
}
trap on_exit EXIT

# A root this install makes is world-readable (0755), like airuleset's /opt/rig-live.
[ -d "$PREFIX" ] || install -d -m 0755 "$PREFIX"
exec 9>"$PREFIX/.install.lock"
flock -w 60 9 || die "another install holds $PREFIX/.install.lock"
STARTED=1
OLD_CURRENT="$(readlink "$CURRENT" 2>/dev/null || true)"
printf '%s tag=%s commit=%s start\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$TAG" "$COMMIT" >>"$PREFIX/install.log"

# 1b. A published manifest that differs from the tag refuses the install before anything changes.
MANIFEST_NOW="$(manifest_state)"
[ "$MANIFEST_NOW" != differs ] || die "$MANIFEST_REFUSED"

# 2. The release directory: extracted into a staging dir beside it, verified, then one rename.
if [ -e "$DEST" ]; then
  verify_tree "$DEST" release ||
    die "$DEST exists and differs from tag $TAG: an installed release is never changed in place; move it aside first"
  log "$DEST is already installed and matches the tag: reused"
else
  STAGE="$(mktemp -d "$PREFIX/.stage-$TAG.XXXXXX")"
  git_ archive --format=tar "$COMMIT" rig/ | tar -x -C "$STAGE" --strip-components=1
  log "extracted rig/ of $TAG into $STAGE"
  verify_tree "$STAGE" || die "the extracted tree does not match tag $TAG"
  # The fixed modes, never the umask's (dcontroller#293). A 5-digit mode, because GNU chmod keeps a
  # directory's setgid bit on a plain 0555 (under a setgid root the release would read 2555). Then the
  # release check the next install runs, so a mode this install set wrongly never goes live.
  find "$STAGE" -type f -perm /111 -exec chmod 00555 {} +
  find "$STAGE" -type f ! -perm /111 -exec chmod 00444 {} +
  find "$STAGE" -type d -exec chmod 00555 {} +
  verify_tree "$STAGE" release || die "the release modes of $STAGE are not the fixed ones"
  mv -T "$STAGE" "$DEST"
  STAGE=""
  log "installed $DEST (read-only: dirs and executables 0555, files 0444)"
fi

# 2b. The manifest: the tag's (checked above against a published one), cross-checked against the
# verified release's own files, published when missing (a release an older install.sh made has none).
[ "$(manifest_of "$DEST")" = "$TAG_MANIFEST" ] ||
  die "the files of $DEST do not hash to tag $TAG's manifest: nothing published, current not moved"
if [ "$MANIFEST_NOW" = matches ]; then
  log "manifest $MANIFEST matches the tag: kept"
else
  printf '%s\n' "$TAG_MANIFEST" >"$PREFIX/.$TAG.sha256.$$"
  chmod 00444 "$PREFIX/.$TAG.sha256.$$"
  sync -- "$PREFIX/.$TAG.sha256.$$"
  mv -T "$PREFIX/.$TAG.sha256.$$" "$MANIFEST"
  log "published the manifest $MANIFEST (sha256 of all $FILES files, 0444)"
fi

# 3. The current link: a new link beside it, renamed over the old one (atomic for every reader).
# A running service keeps the release it started from (its code resolves its own directory with
# realpath); it takes the new one only when the step that moves it restarts it.
ln -s "$TAG" "$PREFIX/.current.$$"
mv -T "$PREFIX/.current.$$" "$CURRENT" || die "could not move $CURRENT to $TAG"
log "current: ${OLD_CURRENT:-none} -> $TAG"

# 4. The units of the installed release: copied, then one daemon-reload. Never enabled or started.
mkdir -p "$UNITS_DIR"
while IFS= read -r u; do
  [ -n "$u" ] || continue
  if cmp -s "$DEST/units/$u" "$UNITS_DIR/$u"; then
    log "unit $u unchanged in $UNITS_DIR"
  else
    install -m 0644 "$DEST/units/$u" "$UNITS_DIR/.$u.$$"
    mv -T "$UNITS_DIR/.$u.$$" "$UNITS_DIR/$u"
    log "unit $u copied into $UNITS_DIR"
  fi
done <<<"$UNITS"
"$SYSTEMCTL" --user daemon-reload ||
  die "'$SYSTEMCTL --user daemon-reload' failed: the release is installed, current points at it and the units are copied"
log "ran '$SYSTEMCTL --user daemon-reload' (no unit enabled, started or restarted)"

printf '%s tag=%s commit=%s installed previous=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  "$TAG" "$COMMIT" "${OLD_CURRENT:-none}" >>"$PREFIX/install.log"
log "done: $CURRENT -> $TAG ($COMMIT)"
log "NEXT: a running service still has its old release, and rig-lease-server starts the rig tests of it: with the lease free, systemctl --user restart rig-lease-server"
