#!/usr/bin/env bash
# Tests and lints of the review fixes (#562).
cd ~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7 || exit 1
echo "== planet-gen"; cargo test --release -p planet-gen --no-fail-fast; echo "planet-gen exit $?"
echo "== client loader"; cargo test --release -p client --bin client loader; echo "loader exit $?"
echo "== clippy"; cargo clippy -p planet-gen -p client --all-targets -- -D warnings; echo "clippy exit $?"
echo "== fmt"; cargo fmt --all --check; echo "fmt exit $?"
