#!/bin/sh
set -eu

port="$1"
file="$2"
share="$3"

cd "$(dirname "$0")/../.."
rm -f "$file" "$file-wal" "$file-shm"
mkdir -p "$(dirname "$file")"
rm -rf "$share"
mkdir -p "$share"

if [ "${PRAKARI_SKIP_BUILD:-0}" = "1" ]; then
  target_dir="${CARGO_TARGET_DIR:-target}/debug"
  "$target_dir/examples/synthetic_office" "$file"
  printf '%s\n' "$PRAKARI_TEST_PASSWORD" | "$target_dir/prakari-admin" \
    set-password --db "$file" --login owner
  printf '%s\n' "$PRAKARI_TEST_PASSWORD" | "$target_dir/prakari-admin" \
    create-user --db "$file" --login "$PRAKARI_TEST_LOGIN" --name "Dana Front" --template fd
  printf '%s\n' "$PRAKARI_TEST_PASSWORD" | "$target_dir/prakari-admin" \
    create-user --db "$file" --login hyg --name "Hannah Hyg" --template hyg
  printf '%s\n' "$PRAKARI_TEST_PASSWORD" | "$target_dir/prakari-admin" \
    create-user --db "$file" --login dds --name "Dr. Naomi Abernathy" --template dds
  printf '%s\n' "$PRAKARI_TEST_PASSWORD" | "$target_dir/prakari-admin" \
    create-user --db "$file" --login om --name "Morgan Manager" --template om
  exec "$target_dir/prakari-server" --db "$file" --test-clock --bind "127.0.0.1:$port" --share "$share"
fi

cargo run -q -p api --example synthetic_office -- "$file"
printf '%s\n' "$PRAKARI_TEST_PASSWORD" | cargo run -q -p api --bin prakari-admin -- \
  set-password --db "$file" --login owner
printf '%s\n' "$PRAKARI_TEST_PASSWORD" | cargo run -q -p api --bin prakari-admin -- \
  create-user --db "$file" --login "$PRAKARI_TEST_LOGIN" --name "Dana Front" --template fd
printf '%s\n' "$PRAKARI_TEST_PASSWORD" | cargo run -q -p api --bin prakari-admin -- \
  create-user --db "$file" --login hyg --name "Hannah Hyg" --template hyg
printf '%s\n' "$PRAKARI_TEST_PASSWORD" | cargo run -q -p api --bin prakari-admin -- \
  create-user --db "$file" --login dds --name "Dr. Naomi Abernathy" --template dds
printf '%s\n' "$PRAKARI_TEST_PASSWORD" | cargo run -q -p api --bin prakari-admin -- \
  create-user --db "$file" --login om --name "Morgan Manager" --template om
exec cargo run -q -p api --bin prakari-server -- --db "$file" --test-clock --bind "127.0.0.1:$port" --share "$share"
