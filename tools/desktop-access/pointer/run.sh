#!/usr/bin/env bash
# Standalone state machine fixture. Workspace integration checks serde.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir "$scratch/pointer"
for file in "$root"/crates/ghost-desktop-platform/src/pointer/*.rs; do
    sed -e '/^use serde::{Deserialize, Serialize};$/d' \
        -e 's/, Deserialize//g' -e 's/, Serialize//g' \
        -e '/^#\[derive(Deserialize)\]$/d' \
        "$file" > "$scratch/pointer/${file##*/}"
done
cp "$root/crates/ghost-desktop-platform/src/pointer.rs" "$scratch/pointer.rs"
cat > "$scratch/lib.rs" <<'RS'
pub mod pointer;
mod portal {
    pub struct Source {
        pub node: u32,
        pub source_type: Option<u32>,
        pub id: Option<String>,
        pub mapping_id: Option<String>,
        pub position: Option<(i32, i32)>,
        pub size: Option<(i32, i32)>,
    }
}
mod capture {
    use std::sync::Arc;
    pub struct Capture;
    pub struct Frame;
    pub struct Point {
        pub node: u32,
        pub stage: [f64; 2],
        pub window: String,
    }
    impl Capture {
        pub async fn project(&self, _: &Arc<Frame>, _: [u32; 2]) -> Option<Point> {
            unreachable!("The workspace capture tests exercise the actual projection")
        }
    }
}
RS
rustc --edition 2024 --test "$scratch/lib.rs" -o "$scratch/pointer-tests"
"$scratch/pointer-tests" --nocapture "$@"
