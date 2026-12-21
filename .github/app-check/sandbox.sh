#!/usr/bin/env bash
# Runs each submitted app's Linux x86-64 programs with --help, --version and
# no arguments under bubblewrap: no network, the system read-only, as an
# unprivileged user, in a home holding fake credentials at the paths in
# <bait-list>. strace watches from outside the sandbox, where the programs
# cannot reach its logs; `rustyard-registry sandbox` reads them.
#
# usage: sandbox.sh <review.json> <runs-dir> <bait-list>
set -euo pipefail

review=$1
runs=$2
bait=$3
work=$(mktemp -d)
home=/home/sandbox
# How `file` names the architecture to run. Only set to test elsewhere.
arch=${SANDBOX_ARCH:-x86-64}

unpack() {
  local name=$1 file=$2 to=$3
  case "$name" in
    *.tar.gz | *.tgz | *.tar.xz | *.txz | *.tar.bz2 | *.tbz2 | *.tar.zst | *.tar) tar -xf "$file" -C "$to" --no-same-owner ;;
    *.zip) unzip -q "$file" -d "$to" ;;
    *.deb) dpkg-deb -x "$file" "$to" ;;
    *.rpm) (cd "$to" && rpm2cpio "$file" | cpio -idm --quiet --no-absolute-filenames) ;;
    *.gz) gunzip -c "$file" >"$to/program" ;;
    *.xz) xz -dc "$file" >"$to/program" ;;
    *) cp "$file" "$to/program" ;;
  esac
}

sudo useradd --create-home --shell /usr/sbin/nologin sandbox 2>/dev/null || true
mkdir -p "$runs"

fresh_home() {
  local to=$1
  sudo rm -rf "$to"
  mkdir -p "$to"
  while IFS= read -r rel; do
    [ -n "$rel" ] || continue
    mkdir -p "$to/$(dirname "$rel")"
    echo "rustyard sandbox bait" >"$to/$rel"
  done <"$bait"
  sudo chown -R sandbox "$to"
}

jq -c '.[] | select(.target.linux != null) | {id, file: .target.linux}' "$review" | while read -r app; do
  id=$(jq -r .id <<<"$app")
  [[ $id =~ ^[a-z0-9][a-z0-9-]*$ ]] || continue
  name=$(jq -r .file.name <<<"$app")
  url=$(jq -r .file.url <<<"$app")
  sha=$(jq -r '.file.sha256 // ""' <<<"$app")
  dir="$work/$id"
  mkdir -p "$dir/app" "$runs/$id"
  if ! curl -fsSL --proto '=https' --max-filesize 1000000000 -o "$dir/download" "$url"; then
    echo "$id: download failed"
    continue
  fi
  if [ -n "$sha" ] && ! echo "$sha  $dir/download" | sha256sum -c --quiet; then
    echo "$id: the download does not match its SHA-256"
    continue
  fi
  unpack "$name" "$dir/download" "$dir/app" || echo "$id: could not unpack $name"
  chmod -R a+rX "$dir/app"
  chmod a+x "$dir/app/program" 2>/dev/null || true
  chmod a+rx "$work" "$dir"

  mapfile -t programs < <(
    find "$dir/app" -type f -print0 | sort -z | while IFS= read -r -d '' f; do
      grep -qE "^ELF 64-bit LSB .*(executable|interpreter).*$arch" <<<"$(file -b "$f")" && printf '%s\n' "${f#"$dir/app"}"
    done | head -n 5
  )
  echo "$id: ${#programs[@]} programs: ${programs[*]:-none}"

  n=0
  for program in "${programs[@]}"; do
    for arg in --help --version ""; do
      n=$((n + 1))
      args=()
      secs=20
      if [ -n "$arg" ]; then args=("$arg"); else secs=45; fi
      fresh_home "$work/home"
      run="$runs/$id/$n"
      mkdir -p "$run/trace"
      printf '/app%s\n' "$program" >"$run/program"
      sudo chown sandbox "$run/trace"
      sudo -u sandbox -- timeout -k 5 "$secs" strace -ff -y -qq -s 256 --decode-pids=pidns -o "$run/trace/trace" -- \
        bwrap --unshare-all --die-with-parent --new-session --clearenv \
        --setenv HOME "$home" --setenv PATH /usr/bin:/bin --setenv LANG C.UTF-8 --setenv TERM dumb \
        --setenv APPIMAGE_EXTRACT_AND_RUN 1 \
        --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
        --symlink usr/bin /bin --symlink usr/sbin /sbin \
        --ro-bind-try /etc/ld.so.cache /etc/ld.so.cache --ro-bind-try /etc/ssl /etc/ssl \
        --proc /proc --dev /dev --tmpfs /tmp --tmpfs /home --bind "$work/home" "$home" \
        --ro-bind "$dir/app" /app --chdir "$home" \
        "/app$program" "${args[@]}" </dev/null 2>&1 | head -c 65536 >"$run/output" || true
      sudo chown -R "$(id -u)" "$run/trace"
    done
  done
done
