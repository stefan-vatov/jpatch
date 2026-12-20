use std::collections::BTreeSet;

use serde_json::Value;

use crate::equality::equal;
use crate::patch::{Operation, Patch};

/// Generates an RFC 6902 patch that transforms `source` into `target` under
/// RFC 6902 equality, including mathematical equality for numbers.
///
/// Object members are visited in sorted key order. Arrays are compared at each
/// shared index, with trailing additions or removals for length changes. An
/// array is replaced as a whole when that saves operations.
///
/// # Examples
///
/// ```
/// use jpatch::{PatchError, apply, diff};
/// use serde_json::json;
///
/// # fn main() -> Result<(), PatchError> {
/// let mut source = json!({"items": [1]});
/// let target = json!({"items": [1, 2]});
/// let patch = diff(&source, &target);
/// apply(&mut source, &patch)?;
/// assert_eq!(source, target);
/// # Ok(())
/// # }
/// ```
pub fn diff(source: &Value, target: &Value) -> Patch {
    let mut patch = Vec::new();
    diff_at(source, target, "", &mut patch);
    patch
}

fn diff_at(source: &Value, target: &Value, path: &str, patch: &mut Patch) {
    match (source, target) {
        (Value::Object(source), Value::Object(target)) => {
            let keys: BTreeSet<_> = source.keys().chain(target.keys()).collect();
            for key in keys {
                let child = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                match (source.get(key), target.get(key)) {
                    (Some(old), Some(new)) => diff_at(old, new, &child, patch),
                    (Some(_), None) => patch.push(Operation::Remove { path: child }),
                    (None, Some(value)) => patch.push(Operation::Add {
                        path: child,
                        value: value.clone(),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(source_items), Value::Array(target_items)) => {
            if !diff_array(source_items, target_items, path, patch) {
                patch.push(Operation::Replace {
                    path: path.to_owned(),
                    value: target.clone(),
                });
            }
        }
        _ if !equal(source, target) => patch.push(Operation::Replace {
            path: path.to_owned(),
            value: target.clone(),
        }),
        _ => {}
    }
}

// Appends element edits when they cost at most a single replacement.
fn diff_array(source: &[Value], target: &[Value], path: &str, patch: &mut Patch) -> bool {
    let length_changes = source.len().abs_diff(target.len());
    if length_changes > 1 {
        return false;
    }
    let start = patch.len();
    for (index, (old, new)) in source.iter().zip(target).enumerate() {
        diff_at(old, new, &format!("{path}/{index}"), patch);
        if patch.len() - start > 1 - length_changes {
            patch.truncate(start);
            return false;
        }
    }
    for index in (target.len()..source.len()).rev() {
        patch.push(Operation::Remove {
            path: format!("{path}/{index}"),
        });
    }
    for (index, value) in target.iter().enumerate().skip(source.len()) {
        patch.push(Operation::Add {
            path: format!("{path}/{index}"),
            value: value.clone(),
        });
    }
    true
}
