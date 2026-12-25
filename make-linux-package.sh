#!/bin/bash
# Builds target/justCNC-linux-<processor>.tar.gz. Needs Rust (https://rustup.rs) and a C compiler.
set -euo pipefail
cd "$(dirname "$0")"
[ "$(uname)" = Linux ] || { echo "Please run this on Linux."; exit 1; }
export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || { echo "Install Rust from https://rustup.rs first, then try again."; exit 1; }
cargo build --release --locked --target-dir target
NAME="justCNC-linux-$(uname -m)"
rm -rf "target/$NAME" # nothing left over from an earlier build
mkdir -p "target/$NAME"
install -m 755 target/release/justcnc "target/$NAME/justcnc"
install -m 644 assets/logo-256.png "target/$NAME/justcnc.png"
install -m 644 README.md LICENSE THIRD-PARTY-LICENSES.txt "target/$NAME/"
tar -C target --owner=0 --group=0 -czf "target/$NAME.tar.gz" "$NAME"
echo "Done: $PWD/target/$NAME.tar.gz"
