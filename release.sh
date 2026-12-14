#!/usr/bin/env bash
set -euo pipefail
cd ~/saga
cargo build --release -p otx-tauri
install -Dm755 target/release/otx-tauri ~/.local/bin/saga
[ $# -gt 0 ] && { git add -A && git commit -m "$*" && git push; }
