#!/usr/bin/env bash
set -euo pipefail

BIN="target/aarch64-apple-darwin/release/lanke"
OUT="dist/LanKe.app"
DB=""
SEED_REV=""
AUDIT=0

usage() {
    cat <<'EOF'
Usage: scripts/package_macos_app.sh [options]
  --bin <path>       macOS ARM64 lanke executable (default: target/aarch64-apple-darwin/release/lanke)
  --out <path>       Target .app bundle directory (default: dist/LanKe.app)
  --db  <path>       Optional compacted fjall DB dir to embed in Contents/Resources/db
                     (omit to remove any stale Contents/Resources/db for a lightweight app)
  --seed-rev <rev>   Optional revision string written to Contents/Resources/db/seed_rev
  --audit            Run audit_binary.py macos --arch arm64 on the executable
EOF
    exit 2
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --bin)
            [[ $# -ge 2 ]] || usage
            BIN="$2"
            shift 2
            ;;
        --out)
            [[ $# -ge 2 ]] || usage
            OUT="$2"
            shift 2
            ;;
        --db)
            [[ $# -ge 2 ]] || usage
            DB="$2"
            shift 2
            ;;
        --seed-rev)
            [[ $# -ge 2 ]] || usage
            SEED_REV="$2"
            shift 2
            ;;
        --audit)
            AUDIT=1
            shift
            ;;
        -h|--help)
            usage
            ;;
        *)
            echo "Unknown option: $1" >&2
            usage
            ;;
    esac
done

if [[ ! -f "$BIN" ]]; then
    echo "error: binary not found: $BIN" >&2
    exit 1
fi

CONTENTS="$OUT/Contents"
MACOS_DIR="$CONTENTS/MacOS"
RES_DIR="$CONTENTS/Resources"

# Preserve existing Info.plist, PkgInfo, and AppIcon.icns — never rm -rf "$OUT".
for required in "$CONTENTS/Info.plist" "$CONTENTS/PkgInfo" "$RES_DIR/AppIcon.icns"; do
    if [[ ! -f "$required" ]]; then
        echo "error: missing required bundle asset: $required" >&2
        exit 1
    fi
done

mkdir -p "$MACOS_DIR" "$RES_DIR"
TMP_BIN="$MACOS_DIR/.lanke.tmp.$$"
rm -f "$TMP_BIN"
cp "$BIN" "$TMP_BIN"
chmod 755 "$TMP_BIN"
mv -f "$TMP_BIN" "$MACOS_DIR/lanke"

if command -v python3 >/dev/null 2>&1; then
    python3 -c 'import plistlib, sys; plistlib.load(open(sys.argv[1], "rb"))' "$CONTENTS/Info.plist"
fi

write_lproj_strings() {
    local lproj_name="$1"
    local display_name="$2"
    local dir="$RES_DIR/$lproj_name"
    local tmp="$dir/.InfoPlist.strings.tmp.$$"
    mkdir -p "$dir"
    rm -f "$tmp"
    cat > "$tmp" <<EOF
"CFBundleDisplayName" = "$display_name";
"CFBundleName" = "$display_name";
EOF
    mv -f "$tmp" "$dir/InfoPlist.strings"
}

write_lproj_strings "en.lproj" "LanKe"
write_lproj_strings "zh-Hans.lproj" "烂柯棋道"
write_lproj_strings "zh-Hant.lproj" "爛柯棋道"

if [[ "$AUDIT" -eq 1 ]]; then
    AUDITOR="${HOME}/.agents/skills/rust-cross-compile/scripts/audit_binary.py"
    if [[ ! -f "$AUDITOR" ]]; then
        echo "error: auditor not found: $AUDITOR" >&2
        exit 1
    fi
    python3 "$AUDITOR" macos "$MACOS_DIR/lanke" --arch arm64
fi

DEST_DB="$RES_DIR/db"
if [[ -n "$DB" ]]; then
    if [[ ! -f "$DB/version" || ! -d "$DB/keyspaces" ]]; then
        echo "error: invalid fjall DB dir (expected version file and keyspaces/ dir): $DB" >&2
        exit 1
    fi
    RES_ABS="$(cd "$RES_DIR" && pwd)"
    TMP_DB="$RES_ABS/.db_staging.$$"
    rm -rf "$TMP_DB"
    mkdir -p "$TMP_DB"
    trap 'rm -rf "$TMP_DB"' EXIT

    # Copy DB tree without lock / .lanke.lock files.
    (
        cd "$DB"
        find . \( -name 'lock' -o -name '.lanke.lock' \) -prune -o -print0 \
            | while IFS= read -r -d '' rel; do
                [[ "$rel" == "." ]] && continue
                if [[ -d "$rel" ]]; then
                    mkdir -p "$TMP_DB/$rel"
                elif [[ -f "$rel" && ! -L "$rel" ]]; then
                    mkdir -p "$(dirname "$TMP_DB/$rel")"
                    cp -p "$rel" "$TMP_DB/$rel"
                fi
            done
    )

    if find "$TMP_DB" \( -name 'lock' -o -name '.lanke.lock' \) | grep -q .; then
        echo "error: lock file leaked into staged DB: $TMP_DB" >&2
        exit 1
    fi

    rm -rf "$DEST_DB"
    mv "$TMP_DB" "$DEST_DB"
    trap - EXIT

    if [[ -n "$SEED_REV" ]]; then
        printf '%s\n' "$SEED_REV" > "$DEST_DB/seed_rev"
        echo "Wrote seed_rev: $SEED_REV"
    fi

    echo "Bundled DB: $DB -> $DEST_DB"
else
    rm -rf "$DEST_DB"
    echo "Lightweight bundle (no Contents/Resources/db)"
fi

du -sh "$OUT" "$MACOS_DIR/lanke"
if [[ -d "$DEST_DB" ]]; then
    du -sh "$DEST_DB"
fi
touch "$OUT" "$CONTENTS" "$MACOS_DIR" "$RES_DIR" \
    "$RES_DIR/en.lproj" "$RES_DIR/zh-Hans.lproj" "$RES_DIR/zh-Hant.lproj"
