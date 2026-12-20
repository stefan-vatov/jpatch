# jpatch

Rust library and CLI implementing **RFC 6902 JSON Patch**, **RFC 7396 JSON Merge Patch**, and **RFC 6901 JSON Pointer** with arbitrary-precision numeric equality and preservation.

## Features

- **RFC 6902 JSON Patch** — atomic `apply` (leaves input intact on failure) and minimal `diff` generation across `add`, `remove`, `replace`, `move`, `copy`, and `test` operations.
- **RFC 7396 JSON Merge Patch** — `merge_patch` application and `merge_diff` generation with explicit reporting for non-representable `null` member diffs.
- **Arbitrary-precision numbers** — built on `serde_json` `arbitrary_precision` + `num-bigint`, avoiding silent float-rounding corruption on large integers and decimals.
- **Scriptable CLI** — supports file or `-` (stdin) inputs, `--check` dry-run validation, and `--json-errors` structured diagnostics.

## Installation

```sh
cargo install --path cli
```

## CLI Usage

```sh
# Apply an RFC 6902 JSON Patch
jpatch apply --patch patch.json doc.json

# Validate a patch in memory without printing output
jpatch apply --patch patch.json --check doc.json

# Generate an RFC 6902 diff between two documents
jpatch diff before.json after.json

# Apply an RFC 7396 JSON Merge Patch from stdin
cat doc.json | jpatch merge --patch merge.json -

# Structured JSON error diagnostics
jpatch --json-errors apply --patch bad.json doc.json
```

## Library Usage

```rust
use jpatch::{apply, diff, merge_patch};
use serde_json::json;

let mut doc = json!({ "a": 1, "b": [2, 3] });
let target = json!({ "a": 1, "b": [2, 4], "c": true });

let patch = diff(&doc, &target);
apply(&mut doc, &patch).unwrap();
assert_eq!(doc, target);

let merged = merge_patch(&doc, &json!({ "c": null, "d": "ok" }));
assert_eq!(merged["d"], "ok");
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

MIT — see [LICENSE](LICENSE).
