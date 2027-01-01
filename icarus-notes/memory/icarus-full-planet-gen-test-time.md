---
name: icarus-full-planet-gen-test-time
description: "Full planet-gen tests take about 40+ minutes on the laptop \"icarus\" when other jobs load it"
metadata:
  node_type: memory
  type: project
  originSessionId: bb3254f2-44b2-4389-8d1d-fa18edb0671c
  modified: 2027-01-01T15:39:22.506Z
---

On the laptop "icarus", `cargo test --release -p planet-gen` through `~/.local/bin/bvx-run` took about 42 minutes for the library tests alone at a load of 20 to 40 (seen 2027-01-01).

**Why:** a background Bash command stops after 30 minutes by default, so a full run was cut off with 4 tests left.

**How to apply:** start it with `run_in_background` and `timeout: 7200000`. A `bvx-run` command may also wait a long time for one of its two slots before it starts.
