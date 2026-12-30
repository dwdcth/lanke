#!/usr/bin/env bash
# Generic single-host Rust cross-compilation runner (Linux -> Linux / Windows / macOS)
# powered by cargo-zigbuild (+ optional cargo-xwin for MSVC).
#
# Resource throttling:
#   - Local default : --jobs max(1, nproc/2), --cpus max(1, nproc/2), --nice 10, ionice idle
#   - CI default    : CI=true / GITHUB_ACTIONS=true (or --unlimited) -> all cores, nice 0, no ionice
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
NPROC="$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)"

IS_CI=0
if [ "${CI:-}" = "true" ] || [ "${CI:-}" = "1" ] || [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  IS_CI=1
fi

MANIFEST_PATH="./Cargo.toml"
BIN_NAME=""
COMMON_FEATURES=""
LINUX_FEATURES=""
MACOS_FEATURES=""
WINDOWS_FEATURES=""
TARGETS="all"
LINUX_GLIBC=""
SYSROOT_DIR=""
SIZE_OPT=0
PROFILE="release"
JOBS=""
CPUS=""
CPU_PERCENT=""
NICE_LVL=""
USE_IONICE=""
UNLIMITED=0
CACHE_DIR="${RUST_CROSS_CACHE:-$HOME/.cache/rust-cross}"
SDK_PATH=""
MACOS_MIN="13.0"
DO_AUDIT=0
DRY_RUN=0
CLEANUP_DIRS=()

_cleanup_all() {
  for _d in "${CLEANUP_DIRS[@]:-}"; do
    [ -n "$_d" ] && rm -rf "$_d" 2>/dev/null || true
  done
}
trap _cleanup_all EXIT

usage() {
  cat <<'EOF'
Usage: bash cross_build_rust.sh [OPTIONS]

Project & targets:
  --manifest-path <path>    Path to Cargo.toml (default: ./Cargo.toml)
  --bin <name>              Binary target name to build (optional)
  --targets <list>          all (linux,windows,macos) or comma-separated subset of:
                            linux, linux-arm64, loongarch64, windows, windows-msvc, macos, macos-x64
  --profile <name>          Cargo profile (default: release)
  --linux-glibc <ver>       Pin Linux glibc via cargo-zigbuild (e.g. 2.35, or 2.38 for loongarch64)
  --sysroot <dir>           Sysroot path for linux-arm64 / loongarch64 cross-compilation
  --size-opt                Enable release size optimization (opt-level=s, thin LTO, cgu=8, strip, GC)
  --features <list>         Comma-separated Cargo features for all targets
  --linux-features <list>   Extra Cargo features for Linux
  --windows-features <list> Extra Cargo features for Windows
  --macos-features <list>   Extra Cargo features for macOS

CPU & I/O limits (auto-unlimited when CI=true / GITHUB_ACTIONS=true):
  -j, --jobs <N|max>        Parallel compile jobs (0 or max = all cores)
  --cpus, --cpu-limit <N>   Pin CPU affinity via taskset to N cores (0 = unlimited)
  --cpu-percent <1..100>    Set both --jobs and --cpus to max(1, nproc * P / 100)
  --nice <0..19>            Process nice level (default: 10 local, 0 CI)
  --no-ionice               Disable ionice idle I/O scheduling
  --unlimited               Disable all CPU/nice/ionice limits

SDK & cache:
  --cache-dir <dir>         Cache root (default: $RUST_CROSS_CACHE or ~/.cache/rust-cross)
  --sdk <path>              Path to MacOSX14.5.sdk (auto-downloaded if missing)
  --macos-min <ver>         MACOSX_DEPLOYMENT_TARGET (default: 13.0)

Verification & diagnostics:
  --audit                   Run sibling audit_binary.py on each built binary
  --dry-run                 Print resolved plan & commands without building
  -h, --help                Show this help
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --manifest-path)    MANIFEST_PATH="$2"; shift 2 ;;
    --bin)              BIN_NAME="$2"; shift 2 ;;
    --features)         COMMON_FEATURES="$2"; shift 2 ;;
    --linux-features)   LINUX_FEATURES="$2"; shift 2 ;;
    --windows-features) WINDOWS_FEATURES="$2"; shift 2 ;;
    --macos-features)   MACOS_FEATURES="$2"; shift 2 ;;
    --targets)          TARGETS="$2"; shift 2 ;;
    --linux-glibc)      LINUX_GLIBC="$2"; shift 2 ;;
    --sysroot)          SYSROOT_DIR="$2"; shift 2 ;;
    --size-opt)         SIZE_OPT=1; shift ;;
    --profile)          PROFILE="$2"; shift 2 ;;
    -j|--jobs)          JOBS="$2"; shift 2 ;;
    --cpus|--cpu-limit) CPUS="$2"; shift 2 ;;
    --cpu-percent)      CPU_PERCENT="$2"; shift 2 ;;
    --nice)             NICE_LVL="$2"; shift 2 ;;
    --no-ionice)        USE_IONICE=0; shift ;;
    --unlimited)        UNLIMITED=1; shift ;;
    --cache-dir)        CACHE_DIR="$2"; shift 2 ;;
    --sdk)              SDK_PATH="$2"; shift 2 ;;
    --macos-min)        MACOS_MIN="$2"; shift 2 ;;
    --audit)            DO_AUDIT=1; shift ;;
    --dry-run)          DRY_RUN=1; shift ;;
    -h|--help)          usage; exit 0 ;;
    *)
      echo "Error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

# Resolve CPU / nice / ionice defaults
if [ "$UNLIMITED" -eq 1 ] || { [ "$IS_CI" -eq 1 ] && [ -z "$JOBS" ] && [ -z "$CPUS" ] && [ -z "$CPU_PERCENT" ]; }; then
  [ -z "$JOBS" ] && JOBS=0
  [ -z "$CPUS" ] && CPUS=0
  [ -z "$NICE_LVL" ] && NICE_LVL=0
  [ -z "$USE_IONICE" ] && USE_IONICE=0
else
  if [ -n "$CPU_PERCENT" ]; then
    if ! [[ "$CPU_PERCENT" =~ ^[0-9]+$ ]] || [ "$CPU_PERCENT" -lt 1 ] || [ "$CPU_PERCENT" -gt 100 ]; then
      echo "Error: --cpu-percent must be an integer between 1 and 100" >&2
      exit 1
    fi
    if [ "$CPU_PERCENT" -eq 100 ]; then
      [ -z "$JOBS" ] && JOBS=0
      [ -z "$CPUS" ] && CPUS=0
    else
      CALC="$(( NPROC * CPU_PERCENT / 100 ))"
      [ "$CALC" -lt 1 ] && CALC=1
      [ -z "$JOBS" ] && JOBS="$CALC"
      [ -z "$CPUS" ] && CPUS="$CALC"
    fi
  fi
  if [ -n "$CPUS" ] && [ -z "$JOBS" ]; then
    JOBS="$CPUS"
  fi
  HALF="$(( NPROC / 2 ))"
  [ "$HALF" -lt 1 ] && HALF=1
  [ -z "$JOBS" ] && JOBS="$HALF"
  [ -z "$CPUS" ] && CPUS="$JOBS"
  [ -z "$NICE_LVL" ] && NICE_LVL=10
  [ -z "$USE_IONICE" ] && USE_IONICE=1
fi

if [ "$JOBS" = "max" ] || [ "$JOBS" = "0" ]; then
  EFFECTIVE_JOBS="$NPROC"
  export CARGO_BUILD_JOBS="$NPROC"
else
  EFFECTIVE_JOBS="$JOBS"
  export CARGO_BUILD_JOBS="$JOBS"
  export CMAKE_BUILD_PARALLEL_LEVEL="$JOBS"
  export MAKEFLAGS="-j${JOBS}"
  export RAYON_NUM_THREADS="$JOBS"
fi

[ "$CPUS" = "max" ] && CPUS=0
[ "$CPUS" -gt "$NPROC" ] && CPUS="$NPROC"

TASKSET_ARGS=()
if [ "$CPUS" -gt 0 ] && [ "$CPUS" -lt "$NPROC" ] && command -v taskset >/dev/null 2>&1; then
  TASKSET_ARGS=(taskset -c "0-$((CPUS - 1))")
fi
NICE_ARGS=()
if [ "$NICE_LVL" -gt 0 ] && command -v nice >/dev/null 2>&1; then
  NICE_ARGS=(nice -n "$NICE_LVL")
fi
IONICE_ARGS=()
if [ "$USE_IONICE" -eq 1 ] && command -v ionice >/dev/null 2>&1; then
  IONICE_ARGS=(ionice -c 3)
fi

run_limited() {
  "${IONICE_ARGS[@]}" "${NICE_ARGS[@]}" "${TASKSET_ARGS[@]}" "$@"
}

if [ "$SIZE_OPT" -eq 1 ]; then
  export CARGO_PROFILE_RELEASE_OPT_LEVEL="${CARGO_PROFILE_RELEASE_OPT_LEVEL:-s}"
  export CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-thin}"
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-8}"
  export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-symbols}"
fi

# Normalize targets
DO_LINUX=0
DO_LINUX_ARM64=0
DO_LOONG64=0
DO_WIN_GNU=0
DO_WIN_MSVC=0
DO_MAC_ARM=0
DO_MAC_X64=0
if [ "$TARGETS" = "all" ]; then
  DO_LINUX=1; DO_WIN_GNU=1; DO_MAC_ARM=1
else
  IFS=',' read -ra _TGTS <<< "$TARGETS"
  for t in "${_TGTS[@]}"; do
    case "${t// /}" in
      linux|linux-x86_64|x86_64-unknown-linux-gnu) DO_LINUX=1 ;;
      linux-arm64|aarch64-unknown-linux-gnu) DO_LINUX_ARM64=1 ;;
      loongarch64|loong64|loongarch64-unknown-linux-gnu) DO_LOONG64=1 ;;
      windows|windows-x86_64|windows-gnu|x86_64-pc-windows-gnu) DO_WIN_GNU=1 ;;
      windows-msvc|x86_64-pc-windows-msvc) DO_WIN_MSVC=1 ;;
      macos|macos-arm64|darwin|darwin-arm64|aarch64-apple-darwin) DO_MAC_ARM=1 ;;
      macos-x64|macos-x86_64|darwin-x64|x86_64-apple-darwin) DO_MAC_X64=1 ;;
      *)
        echo "Error: unknown target '$t' (expected all, linux, linux-arm64, loongarch64, windows, windows-msvc, macos, macos-x64)" >&2
        exit 1
        ;;
    esac
  done
fi

# Resolve SDK path (reuse an existing ~/.cache/*/MacOSX14.5.sdk if default absent)
if [ -z "$SDK_PATH" ]; then
  SDK_PATH="$CACHE_DIR/MacOSX14.5.sdk"
  if [ ! -d "$SDK_PATH/System/Library/Frameworks" ]; then
    for _cand in "$HOME/.cache"/*/MacOSX14.5.sdk; do
      if [ -d "$_cand/System/Library/Frameworks" ] && [ -d "$_cand/usr/lib" ]; then
        SDK_PATH="$_cand"
        break
      fi
    done
  fi
fi

# Resolve Cargo paths and profile args
MANIFEST_DIR="$(cd "$(dirname "$MANIFEST_PATH")" && pwd)"
MANIFEST_PATH="$MANIFEST_DIR/$(basename "$MANIFEST_PATH")"
TARGET_DIR="${CARGO_TARGET_DIR:-$MANIFEST_DIR/target}"

PROFILE_ARGS=()
PROFILE_SUBDIR="$PROFILE"
if [ "$PROFILE" = "release" ]; then
  PROFILE_ARGS=(--release)
elif [ "$PROFILE" = "dev" ] || [ "$PROFILE" = "debug" ]; then
  PROFILE_SUBDIR="debug"
else
  PROFILE_ARGS=(--profile "$PROFILE")
fi

join_features() {
  local a="$1"
  local b="$2"
  if [ -n "$a" ] && [ -n "$b" ]; then
    echo "${a},${b}"
  elif [ -n "$a" ]; then
    echo "$a"
  else
    echo "$b"
  fi
}

format_cmd() {
  local out=""
  local tok
  for tok in "$@"; do
    out+="${out:+ }$(printf '%q' "$tok")"
  done
  echo "$out"
}

PREFIX_STR="$(format_cmd "${IONICE_ARGS[@]}" "${NICE_ARGS[@]}" "${TASKSET_ARGS[@]}")"
SDK_STATUS="missing (auto-download)"
if [ -d "$SDK_PATH/System/Library/Frameworks" ] && [ -d "$SDK_PATH/usr/lib" ]; then
  SDK_STATUS="present"
fi

echo "=== Generic Rust Cross-Compile Runner ==="
echo "  manifest    : ${MANIFEST_PATH}"
echo "  target_dir  : ${TARGET_DIR}"
echo "  profile     : ${PROFILE}"
[ -n "$BIN_NAME" ] && echo "  bin         : ${BIN_NAME}"
echo "  targets     : linux=${DO_LINUX} linux_arm64=${DO_LINUX_ARM64} loongarch64=${DO_LOONG64} windows=${DO_WIN_GNU} windows_msvc=${DO_WIN_MSVC} macos_arm64=${DO_MAC_ARM} macos_x64=${DO_MAC_X64}"
echo "  mode        : $([ "$IS_CI" -eq 1 ] && echo 'CI' || echo 'local') (nproc=${NPROC}, jobs=${EFFECTIVE_JOBS}, cpus=$([ "$CPUS" -gt 0 ] && echo "$CPUS" || echo 'unlimited'), nice=${NICE_LVL}, ionice=$([ "${#IONICE_ARGS[@]}" -gt 0 ] && echo 'idle' || echo 'off'))"
[ -n "$LINUX_GLIBC" ] && echo "  linux_glibc : ${LINUX_GLIBC}"
[ -n "$SYSROOT_DIR" ] && echo "  sysroot     : ${SYSROOT_DIR}"
[ "$SIZE_OPT" -eq 1 ] && echo "  size_opt    : on (opt-level=${CARGO_PROFILE_RELEASE_OPT_LEVEL}, lto=${CARGO_PROFILE_RELEASE_LTO}, cgu=${CARGO_PROFILE_RELEASE_CODEGEN_UNITS}, strip=${CARGO_PROFILE_RELEASE_STRIP}, linker GC)"
echo "  cache_dir   : ${CACHE_DIR}"
if [ "$DO_MAC_ARM" -eq 1 ] || [ "$DO_MAC_X64" -eq 1 ]; then
  echo "  macos_sdk   : ${SDK_PATH} (${SDK_STATUS})"
  echo "  macos_min   : ${MACOS_MIN}"
fi
echo "  audit       : $([ "$DO_AUDIT" -eq 1 ] && echo 'on' || echo 'off')"
[ -n "$PREFIX_STR" ] && echo "  exec_prefix : ${PREFIX_STR}"

if [ "$DRY_RUN" -eq 1 ]; then
  echo "  dry_run     : true (no builds executed)"
  BIN_ARGS=()
  [ -n "$BIN_NAME" ] && BIN_ARGS=(--bin "$BIN_NAME")
  if [ "$DO_LINUX" -eq 1 ]; then
    LF="$(join_features "$COMMON_FEATURES" "$LINUX_FEATURES")"
    FARGS=(); [ -n "$LF" ] && FARGS=(--features "$LF")
    if [ -n "$LINUX_GLIBC" ]; then
      echo "  [plan linux]        ${PREFIX_STR:+${PREFIX_STR} }cargo zigbuild --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target x86_64-unknown-linux-gnu.${LINUX_GLIBC} ${FARGS[*]:-}"
    else
      echo "  [plan linux]        ${PREFIX_STR:+${PREFIX_STR} }cargo build --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} ${FARGS[*]:-}"
    fi
  fi
  if [ "$DO_LINUX_ARM64" -eq 1 ]; then
    LF="$(join_features "$COMMON_FEATURES" "$LINUX_FEATURES")"
    FARGS=(); [ -n "$LF" ] && FARGS=(--features "$LF")
    _sr="${SYSROOT_DIR:-<sysroot-arm64>}"
    echo "  [plan linux-arm64]  SYSROOT=${_sr} clang+lld + pkg-config ${PREFIX_STR:+${PREFIX_STR} }cargo build --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target aarch64-unknown-linux-gnu ${FARGS[*]:-}"
  fi
  if [ "$DO_LOONG64" -eq 1 ]; then
    LF="$(join_features "$COMMON_FEATURES" "$LINUX_FEATURES")"
    FARGS=(); [ -n "$LF" ] && FARGS=(--features "$LF")
    _sr="${SYSROOT_DIR:-<sysroot-loong64>}"
    _gl="${LINUX_GLIBC:-2.38}"
    echo "  [plan loongarch64]  SYSROOT=${_sr} zig cc/c++ (libstdc++ -nostdinc++, -l:libstdc++.so.6, strip --target=*) ${PREFIX_STR:+${PREFIX_STR} }cargo build --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target loongarch64-unknown-linux-gnu ${FARGS[*]:-} (glibc=${_gl})"
  fi
  if [ "$DO_WIN_GNU" -eq 1 ]; then
    WF="$(join_features "$COMMON_FEATURES" "$WINDOWS_FEATURES")"
    FARGS=(); [ -n "$WF" ] && FARGS=(--features "$WF")
    echo "  [plan windows]      ${PREFIX_STR:+${PREFIX_STR} }cargo zigbuild --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target x86_64-pc-windows-gnu ${FARGS[*]:-}"
  fi
  if [ "$DO_WIN_MSVC" -eq 1 ]; then
    WF="$(join_features "$COMMON_FEATURES" "$WINDOWS_FEATURES")"
    FARGS=(); [ -n "$WF" ] && FARGS=(--features "$WF")
    _xw_cache="${XWIN_CACHE_DIR:-$CACHE_DIR/xwin}"
    echo "  [plan windows-msvc] XWIN_CACHE_DIR=${_xw_cache} (auto-shims llvm-ar/llvm-lib & hybrid clang-cl if clang < 19) ${PREFIX_STR:+${PREFIX_STR} }cargo xwin build --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target x86_64-pc-windows-msvc ${FARGS[*]:-}"
  fi
  if [ "$DO_MAC_ARM" -eq 1 ]; then
    MF="$(join_features "$COMMON_FEATURES" "$MACOS_FEATURES")"
    FARGS=(); [ -n "$MF" ] && FARGS=(--features "$MF")
    echo "  [plan macos]        SDKROOT=${SDK_PATH} MACOSX_DEPLOYMENT_TARGET=${MACOS_MIN} CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS=\"-C link-arg=-F${SDK_PATH}/System/Library/Frameworks -C link-arg=-L${SDK_PATH}/usr/lib -C link-arg=-Wl,-dead_strip_dylibs\" ${PREFIX_STR:+${PREFIX_STR} }cargo zigbuild --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target aarch64-apple-darwin ${FARGS[*]:-}"
  fi
  if [ "$DO_MAC_X64" -eq 1 ]; then
    MF="$(join_features "$COMMON_FEATURES" "$MACOS_FEATURES")"
    FARGS=(); [ -n "$MF" ] && FARGS=(--features "$MF")
    echo "  [plan macos-x64]    SDKROOT=${SDK_PATH} MACOSX_DEPLOYMENT_TARGET=${MACOS_MIN} CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS=\"-C link-arg=-F${SDK_PATH}/System/Library/Frameworks -C link-arg=-L${SDK_PATH}/usr/lib -C link-arg=-Wl,-dead_strip_dylibs\" ${PREFIX_STR:+${PREFIX_STR} }cargo zigbuild --manifest-path $MANIFEST_PATH ${PROFILE_ARGS[*]:-} ${BIN_ARGS[*]:-} --target x86_64-apple-darwin ${FARGS[*]:-}"
  fi
  exit 0
fi

# Validate prerequisites
[ -f "$MANIFEST_PATH" ] || { echo "Error: manifest not found: $MANIFEST_PATH" >&2; exit 1; }
for cmd in cargo rustup; do
  command -v "$cmd" >/dev/null 2>&1 || { echo "Error: required tool missing: $cmd" >&2; exit 1; }
done
if [ "$DO_AUDIT" -eq 1 ]; then
  command -v python3 >/dev/null 2>&1 || { echo "Error: python3 required for --audit" >&2; exit 1; }
fi
if [ "$DO_WIN_GNU" -eq 1 ] || [ "$DO_MAC_ARM" -eq 1 ] || [ "$DO_MAC_X64" -eq 1 ] || [ "$DO_LOONG64" -eq 1 ] || [ -n "$LINUX_GLIBC" ]; then
  if [ "$DO_LOONG64" -eq 0 ] || [ "$DO_WIN_GNU" -eq 1 ] || [ "$DO_MAC_ARM" -eq 1 ] || [ "$DO_MAC_X64" -eq 1 ] || [ -n "$LINUX_GLIBC" ]; then
    command -v cargo-zigbuild >/dev/null 2>&1 || {
      echo "Error: cargo-zigbuild not found (install >= 0.25.1 from https://github.com/rust-cross/cargo-zigbuild)" >&2
      exit 1
    }
    _zb_ver="$(cargo-zigbuild --version 2>/dev/null | awk '{print $2}' || true)"
    if [ -n "$_zb_ver" ]; then
      echo "  zigbuild    : ${_zb_ver}"
    fi
  fi
  command -v zig >/dev/null 2>&1 || { echo "Error: zig not found" >&2; exit 1; }
fi
if [ "$DO_WIN_MSVC" -eq 1 ]; then
  command -v cargo-xwin >/dev/null 2>&1 || { echo "Error: cargo-xwin not found for windows-msvc" >&2; exit 1; }
fi

ensure_rust_target() {
  local target="$1"
  if ! rustup target list --installed | grep -qx "$target"; then
    echo "==> Adding Rust target: $target"
    rustup target add "$target"
  fi
}

ensure_macos_sdk() {
  if [ -d "$SDK_PATH/System/Library/Frameworks" ] && [ -d "$SDK_PATH/usr/lib" ]; then
    return 0
  fi
  echo "==> Downloading MacOSX14.5.sdk to $(dirname "$SDK_PATH") ..."
  local parent
  parent="$(dirname "$SDK_PATH")"
  mkdir -p "$parent"
  local tmp_dl
  tmp_dl="$(mktemp -d "${TMPDIR:-/tmp}/rust_cross_sdk.XXXXXX")"
  CLEANUP_DIRS+=("$tmp_dl")
  if command -v gh >/dev/null 2>&1; then
    gh release download 14.5 --repo joseluisq/macosx-sdks -D "$tmp_dl" --clobber
  elif command -v curl >/dev/null 2>&1; then
    local base_url="https://github.com/joseluisq/macosx-sdks/releases/download/14.5"
    curl -fsSL -o "$tmp_dl/MacOSX14.5.sdk.tar.xz" "$base_url/MacOSX14.5.sdk.tar.xz"
    curl -fsSL -o "$tmp_dl/sha256sum.txt" "$base_url/sha256sum.txt" || true
  else
    echo "Error: MacOSX14.5.sdk missing at $SDK_PATH and neither 'gh' nor 'curl' is available" >&2
    exit 1
  fi
  if [ -f "$tmp_dl/sha256sum.txt" ] && grep -q "MacOSX14.5.sdk.tar.xz" "$tmp_dl/sha256sum.txt"; then
    command -v sha256sum >/dev/null 2>&1 || { echo "Error: sha256sum required to verify SDK archive" >&2; exit 1; }
    (cd "$tmp_dl" && grep "MacOSX14.5.sdk.tar.xz" sha256sum.txt | sha256sum -c -)
  fi
  tar -xf "$tmp_dl/MacOSX14.5.sdk.tar.xz" -C "$parent"
  if [ ! -d "$SDK_PATH" ] && [ -d "$parent/MacOSX14.5.sdk" ]; then
    mv "$parent/MacOSX14.5.sdk" "$SDK_PATH"
  fi
  rm -rf "$tmp_dl"
  [ -d "$SDK_PATH/System/Library/Frameworks" ] && [ -d "$SDK_PATH/usr/lib" ] || {
    echo "Error: failed to unpack MacOSX14.5.sdk to $SDK_PATH" >&2
    exit 1
  }
}

maybe_audit() {
  local bin_path="$1"
  local extra_args=("${@:2}")
  [ "$DO_AUDIT" -eq 1 ] || return 0
  if [ -z "$BIN_NAME" ]; then
    echo "    audit: skipped (pass --bin <name> to audit specific binary)"
    return 0
  fi
  if [ ! -f "$bin_path" ]; then
    echo "Error: expected binary not found for audit: $bin_path" >&2
    exit 1
  fi
  python3 "$SCRIPT_DIR/audit_binary.py" auto "$bin_path" "${extra_args[@]}"
}

build_common_args() {
  local feats="$1"
  local -n _out="$2"
  _out=(--manifest-path "$MANIFEST_PATH")
  if [ "${#PROFILE_ARGS[@]}" -gt 0 ]; then
    _out+=("${PROFILE_ARGS[@]}")
  fi
  if [ -n "$BIN_NAME" ]; then
    _out+=(--bin "$BIN_NAME")
  fi
  if [ -n "$feats" ]; then
    _out+=(--features "$feats")
  fi
}

if [ "$DO_LINUX" -eq 1 ]; then
  echo ""
  echo "==================== [linux x86_64] ===================="
  LF="$(join_features "$COMMON_FEATURES" "$LINUX_FEATURES")"
  ARGS=()
  build_common_args "$LF" ARGS
  if [ -n "$LINUX_GLIBC" ]; then
    ensure_rust_target "x86_64-unknown-linux-gnu"
    _prev_rf="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-}"
    _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=-Wl,--gc-sections"
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="${_prev_rf}${_gc_rf:+ ${_gc_rf}}" \
      run_limited cargo zigbuild "${ARGS[@]}" --target "x86_64-unknown-linux-gnu.${LINUX_GLIBC}"
    BIN_PATH="$TARGET_DIR/x86_64-unknown-linux-gnu/$PROFILE_SUBDIR/$BIN_NAME"
    maybe_audit "$BIN_PATH" --max-glibc "$LINUX_GLIBC" --arch x86_64
  else
    _prev_rf="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-}"
    _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=-Wl,--gc-sections"
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="${_prev_rf}${_gc_rf:+ ${_gc_rf}}" \
      run_limited cargo build "${ARGS[@]}"
    BIN_PATH="$TARGET_DIR/$PROFILE_SUBDIR/$BIN_NAME"
    maybe_audit "$BIN_PATH" --arch x86_64
  fi
fi

if [ "$DO_LINUX_ARM64" -eq 1 ]; then
  echo ""
  echo "==================== [linux aarch64] ===================="
  ensure_rust_target "aarch64-unknown-linux-gnu"
  if [ -z "$SYSROOT_DIR" ] || [ ! -d "$SYSROOT_DIR/usr" ]; then
    echo "Error: linux-arm64 requires --sysroot <dir> containing Debian/Ubuntu arm64 usr/" >&2
    exit 1
  fi
  _wrap_dir="$(mktemp -d "${TMPDIR:-/tmp}/rust_cross_arm64.XXXXXX")"
  CLEANUP_DIRS+=("$_wrap_dir")
  _cc_bin="$(command -v clang-14 || command -v clang)"
  _cxx_bin="$(command -v clang++-14 || command -v clang++)"
  _ar_bin="$(command -v llvm-ar-14 || command -v llvm-ar)"
  cat > "$_wrap_dir/arm64-cc" <<EOF
#!/bin/sh
exec "${_cc_bin}" --target=aarch64-linux-gnu --sysroot="${SYSROOT_DIR}" --gcc-toolchain="${SYSROOT_DIR}/usr" -fuse-ld=lld "\$@"
EOF
  cat > "$_wrap_dir/arm64-cxx" <<EOF
#!/bin/sh
exec "${_cxx_bin}" --target=aarch64-linux-gnu --sysroot="${SYSROOT_DIR}" --gcc-toolchain="${SYSROOT_DIR}/usr" -fuse-ld=lld "\$@"
EOF
  chmod +x "$_wrap_dir/arm64-cc" "$_wrap_dir/arm64-cxx"
  LF="$(join_features "$COMMON_FEATURES" "$LINUX_FEATURES")"
  ARGS=()
  build_common_args "$LF" ARGS
  _prev_rf="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-}"
  _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=-Wl,--gc-sections"
  CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$_wrap_dir/arm64-cc" \
  CC_aarch64_unknown_linux_gnu="$_wrap_dir/arm64-cc" \
  CXX_aarch64_unknown_linux_gnu="$_wrap_dir/arm64-cxx" \
  AR_aarch64_unknown_linux_gnu="$_ar_bin" \
  PKG_CONFIG_ALLOW_CROSS=1 \
  PKG_CONFIG_SYSROOT_DIR_aarch64_unknown_linux_gnu="$SYSROOT_DIR" \
  PKG_CONFIG_LIBDIR_aarch64_unknown_linux_gnu="$SYSROOT_DIR/usr/lib/aarch64-linux-gnu/pkgconfig:$SYSROOT_DIR/usr/share/pkgconfig" \
  BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--target=aarch64-linux-gnu --sysroot=$SYSROOT_DIR" \
  CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="${_prev_rf}${_gc_rf:+ ${_gc_rf}}" \
    run_limited cargo build "${ARGS[@]}" --target aarch64-unknown-linux-gnu
  BIN_PATH="$TARGET_DIR/aarch64-unknown-linux-gnu/$PROFILE_SUBDIR/$BIN_NAME"
  maybe_audit "$BIN_PATH" --max-glibc "${LINUX_GLIBC:-2.35}" --arch aarch64
fi

if [ "$DO_LOONG64" -eq 1 ]; then
  echo ""
  echo "==================== [linux loongarch64] ===================="
  ensure_rust_target "loongarch64-unknown-linux-gnu"
  if [ -z "$SYSROOT_DIR" ] || [ ! -d "$SYSROOT_DIR/usr" ]; then
    echo "Error: loongarch64 requires --sysroot <dir> containing LoongArch64 new-world usr/" >&2
    exit 1
  fi
  _lver="$(ls "$SYSROOT_DIR/usr/include/c++/" 2>/dev/null | head -n 1 || true)"
  _l_glibc="${LINUX_GLIBC:-2.38}"
  _wrap_dir="$(mktemp -d "${TMPDIR:-/tmp}/rust_cross_loong64.XXXXXX")"
  CLEANUP_DIRS+=("$_wrap_dir")
  cat > "$_wrap_dir/zig-ar" <<'EOF'
#!/bin/sh
exec zig ar "$@"
EOF
  cat > "$_wrap_dir/loong64-cc" <<EOF
#!/usr/bin/env bash
SYS="${SYSROOT_DIR}"
args=(); skip=0
for a in "\$@"; do
  if [ "\$skip" -eq 1 ]; then skip=0; continue; fi
  case "\$a" in
    --target=*|-target=*) continue ;;
    --target|-target) skip=1; continue ;;
    *) args+=("\$a") ;;
  esac
done
exec zig cc -target loongarch64-linux-gnu.${_l_glibc} --sysroot="\$SYS" -isystem "\$SYS/usr/include/loongarch64-linux-gnu" -isystem "\$SYS/usr/include" "\${args[@]}"
EOF
  cat > "$_wrap_dir/loong64-cxx" <<EOF
#!/usr/bin/env bash
SYS="${SYSROOT_DIR}"
args=(); skip=0
for a in "\$@"; do
  if [ "\$skip" -eq 1 ]; then skip=0; continue; fi
  case "\$a" in
    --target=*|-target=*) continue ;;
    --target|-target) skip=1; continue ;;
    *) args+=("\$a") ;;
  esac
done
exec zig c++ -target loongarch64-linux-gnu.${_l_glibc} \
  ${_lver:+-nostdinc++ -isystem "\$SYS/usr/include/c++/${_lver}" -isystem "\$SYS/usr/include/loongarch64-linux-gnu/c++/${_lver}" -isystem "\$SYS/usr/include/c++/${_lver}/backward"} \
  -isystem "\$SYS/usr/include/loongarch64-linux-gnu" -isystem "\$SYS/usr/include" "\${args[@]}"
EOF
  cat > "$_wrap_dir/loong64-linker" <<EOF
#!/usr/bin/env bash
SYS="${SYSROOT_DIR}"
args=(); skip=0
for a in "\$@"; do
  if [ "\$skip" -eq 1 ]; then skip=0; continue; fi
  case "\$a" in
    --target=*|-target=*) continue ;;
    --target|-target) skip=1; continue ;;
    -Wl,--exclude-libs,ALL) continue ;;
    -lstdc++) args+=(-l:libstdc++.so.6) ;;
    -lgcc_s) args+=(-l:libgcc_s.so.1) ;;
    *) args+=("\$a") ;;
  esac
done
exec zig cc -target loongarch64-linux-gnu.${_l_glibc} "\${args[@]}" -L"\$SYS/usr/lib/loongarch64-linux-gnu" -L"\$SYS/lib/loongarch64-linux-gnu"
EOF
  chmod +x "$_wrap_dir/zig-ar" "$_wrap_dir/loong64-cc" "$_wrap_dir/loong64-cxx" "$_wrap_dir/loong64-linker"
  LF="$(join_features "$COMMON_FEATURES" "$LINUX_FEATURES")"
  ARGS=()
  build_common_args "$LF" ARGS
  _prev_rf="${CARGO_TARGET_LOONGARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-}"
  _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=-Wl,--gc-sections"
  CARGO_TARGET_LOONGARCH64_UNKNOWN_LINUX_GNU_LINKER="$_wrap_dir/loong64-linker" \
  CC_loongarch64_unknown_linux_gnu="$_wrap_dir/loong64-cc" \
  CXX_loongarch64_unknown_linux_gnu="$_wrap_dir/loong64-cxx" \
  AR_loongarch64_unknown_linux_gnu="$_wrap_dir/zig-ar" \
  PKG_CONFIG_ALLOW_CROSS=1 \
  PKG_CONFIG_SYSROOT_DIR_loongarch64_unknown_linux_gnu="$SYSROOT_DIR" \
  PKG_CONFIG_LIBDIR_loongarch64_unknown_linux_gnu="$SYSROOT_DIR/usr/lib/loongarch64-linux-gnu/pkgconfig:$SYSROOT_DIR/usr/share/pkgconfig" \
  BINDGEN_EXTRA_CLANG_ARGS_loongarch64_unknown_linux_gnu="--target=riscv64-linux-gnu -isystem $SYSROOT_DIR/usr/include/loongarch64-linux-gnu -isystem $SYSROOT_DIR/usr/include" \
  CARGO_TARGET_LOONGARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="${_prev_rf}${_gc_rf:+ ${_gc_rf}}" \
    run_limited cargo build "${ARGS[@]}" --target loongarch64-unknown-linux-gnu
  BIN_PATH="$TARGET_DIR/loongarch64-unknown-linux-gnu/$PROFILE_SUBDIR/$BIN_NAME"
  maybe_audit "$BIN_PATH" --max-glibc "$_l_glibc" --arch loongarch64
fi

if [ "$DO_WIN_GNU" -eq 1 ]; then
  echo ""
  echo "==================== [windows x86_64 GNU] ===================="
  ensure_rust_target "x86_64-pc-windows-gnu"
  WF="$(join_features "$COMMON_FEATURES" "$WINDOWS_FEATURES")"
  ARGS=()
  build_common_args "$WF" ARGS
  run_limited cargo zigbuild "${ARGS[@]}" --target x86_64-pc-windows-gnu
  BIN_PATH="$TARGET_DIR/x86_64-pc-windows-gnu/$PROFILE_SUBDIR/${BIN_NAME}.exe"
  maybe_audit "$BIN_PATH"
fi

_setup_win_msvc_tools() {
  local -n _out_dir="$1"
  _out_dir="$(mktemp -d "${TMPDIR:-/tmp}/rust_cross_xwin.XXXXXX")"
  CLEANUP_DIRS+=("$_out_dir")
  for tool in llvm-ar llvm-lib llvm-ranlib; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      for ver in 21 20 19 18 17 16 15 14; do
        local cand
        cand="$(command -v "${tool}-${ver}" 2>/dev/null || true)"
        if [ -n "$cand" ]; then
          ln -sf "$cand" "$_out_dir/$tool"
          break
        fi
      done
    fi
  done
  local need_hybrid=0
  if command -v clang-cl >/dev/null 2>&1; then
    local cver
    cver="$(clang-cl --version 2>/dev/null | grep -oE 'clang version [0-9]+' | awk '{print $3}' || true)"
    if [ -n "$cver" ] && [ "$cver" -lt 19 ]; then
      need_hybrid=1
    fi
  else
    need_hybrid=1
  fi
  if [ "$need_hybrid" -eq 1 ] && command -v zig >/dev/null 2>&1 && [ -f "$SCRIPT_DIR/clang_cl_zig_hybrid.py" ]; then
    ln -sf "$SCRIPT_DIR/clang_cl_zig_hybrid.py" "$_out_dir/clang-cl"
  fi
}

if [ "$DO_WIN_MSVC" -eq 1 ]; then
  echo ""
  echo "==================== [windows x86_64 MSVC] ===================="
  ensure_rust_target "x86_64-pc-windows-msvc"
  _xw_bin=""
  _setup_win_msvc_tools _xw_bin
  _xw_cache="${XWIN_CACHE_DIR:-$CACHE_DIR/xwin}"
  _xw_cc="${CC_x86_64_pc_windows_msvc:-}"
  _xw_cxx="${CXX_x86_64_pc_windows_msvc:-}"
  if [ -z "$_xw_cc" ] && [ -e "$_xw_bin/clang-cl" ]; then _xw_cc="$_xw_bin/clang-cl"; fi
  if [ -z "$_xw_cxx" ] && [ -e "$_xw_bin/clang-cl" ]; then _xw_cxx="$_xw_bin/clang-cl"; fi
  WF="$(join_features "$COMMON_FEATURES" "$WINDOWS_FEATURES")"
  ARGS=()
  build_common_args "$WF" ARGS
  _prev_rf="${CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS:-}"
  _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=/OPT:REF -C link-arg=/OPT:ICF"
  _xw_env=(
    "PATH=$_xw_bin:$PATH"
    "XWIN_CACHE_DIR=$_xw_cache"
    "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=${_prev_rf}${_gc_rf:+ ${_gc_rf}}"
  )
  [ -n "$_xw_cc" ] && _xw_env+=("CC_x86_64_pc_windows_msvc=$_xw_cc")
  [ -n "$_xw_cxx" ] && _xw_env+=("CXX_x86_64_pc_windows_msvc=$_xw_cxx")
  run_limited env "${_xw_env[@]}" cargo xwin build "${ARGS[@]}" --target x86_64-pc-windows-msvc
  BIN_PATH="$TARGET_DIR/x86_64-pc-windows-msvc/$PROFILE_SUBDIR/${BIN_NAME}.exe"
  maybe_audit "$BIN_PATH"
fi

if [ "$DO_MAC_ARM" -eq 1 ]; then
  echo ""
  echo "==================== [macos arm64] ===================="
  ensure_macos_sdk
  ensure_rust_target "aarch64-apple-darwin"
  MF="$(join_features "$COMMON_FEATURES" "$MACOS_FEATURES")"
  ARGS=()
  build_common_args "$MF" ARGS
  _prev_rf="${CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS:-}"
  _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=-Wl,-dead_strip"
  SDKROOT="$SDK_PATH" \
  MACOSX_DEPLOYMENT_TARGET="$MACOS_MIN" \
  CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="${_prev_rf:+${_prev_rf} }-C link-arg=-F${SDK_PATH}/System/Library/Frameworks -C link-arg=-L${SDK_PATH}/usr/lib -C link-arg=-Wl,-dead_strip_dylibs${_gc_rf:+ ${_gc_rf}}" \
  run_limited cargo zigbuild "${ARGS[@]}" --target aarch64-apple-darwin
  BIN_PATH="$TARGET_DIR/aarch64-apple-darwin/$PROFILE_SUBDIR/$BIN_NAME"
  maybe_audit "$BIN_PATH" --arch arm64
fi

if [ "$DO_MAC_X64" -eq 1 ]; then
  echo ""
  echo "==================== [macos x86_64] ===================="
  ensure_macos_sdk
  ensure_rust_target "x86_64-apple-darwin"
  MF="$(join_features "$COMMON_FEATURES" "$MACOS_FEATURES")"
  ARGS=()
  build_common_args "$MF" ARGS
  _prev_rf="${CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS:-}"
  _gc_rf=""; [ "$SIZE_OPT" -eq 1 ] && _gc_rf="-C link-arg=-Wl,-dead_strip"
  SDKROOT="$SDK_PATH" \
  MACOSX_DEPLOYMENT_TARGET="$MACOS_MIN" \
  CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS="${_prev_rf:+${_prev_rf} }-C link-arg=-F${SDK_PATH}/System/Library/Frameworks -C link-arg=-L${SDK_PATH}/usr/lib -C link-arg=-Wl,-dead_strip_dylibs${_gc_rf:+ ${_gc_rf}}" \
  run_limited cargo zigbuild "${ARGS[@]}" --target x86_64-apple-darwin
  BIN_PATH="$TARGET_DIR/x86_64-apple-darwin/$PROFILE_SUBDIR/$BIN_NAME"
  maybe_audit "$BIN_PATH" --arch x86_64
fi

echo ""
echo "=== Cross-build completed ==="
