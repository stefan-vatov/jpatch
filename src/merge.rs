use serde_json::{Map, Value};
use thiserror::Error;

/// A target that cannot be produced by a JSON Merge Patch.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum MergeDiffError {
    /// A target null member is missing or non-null in the source.
    #[error("null object member at {path:?} cannot be represented by a merge patch")]
    UnrepresentableNull {
        /// The RFC 6901 pointer to the null member.
        path: String,
    },
}

/// Applies an RFC 7396 merge patch and returns the result, preserving both inputs.
///
/// A non-object patch replaces the target. An object patch merges recursively,
/// treating a non-object target as an empty object and deleting null-valued members.
pub fn merge_patch(target: &Value, patch: &Value) -> Value {
    merge_value(Some(target), patch)
}

fn merge_value(target: Option<&Value>, patch: &Value) -> Value {
    let Value::Object(patch) = patch else {
        return patch.clone();
    };

    let target = target.and_then(Value::as_object);
    let mut result = Map::new();
    if let Some(target) = target {
        result.extend(
            target
                .iter()
                .filter(|(key, _)| !patch.contains_key(*key))
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
    for (key, value) in patch {
        if !value.is_null() {
            let previous = target.and_then(|object| object.get(key));
            let merged = merge_value(previous, value);
            result.insert(key.clone(), merged);
        }
    }
    Value::Object(result)
}

/// Generates an RFC 7396 merge patch that reproduces `target` from `source`.
///
/// # Errors
/// Returns [`MergeDiffError::UnrepresentableNull`] for a null-valued object
/// member that is missing or non-null in the source. Existing null members are
/// preserved by omitting them from the patch. A root null and values within
/// arrays are representable because they can be copied as replacements.
pub fn merge_diff(source: &Value, target: &Value) -> Result<Value, MergeDiffError> {
    match target {
        Value::Object(target) => object_diff(source.as_object(), target, "").map(Value::Object),
        _ => Ok(target.clone()),
    }
}

fn object_diff(
    source: Option<&Map<String, Value>>,
    target: &Map<String, Value>,
    path: &str,
) -> Result<Map<String, Value>, MergeDiffError> {
    let mut patch = Map::new();
    if let Some(source) = source {
        for key in source.keys().filter(|key| !target.contains_key(*key)) {
            patch.insert(key.clone(), Value::Null);
        }
    }
    for (key, value) in target {
        let previous = source.and_then(|object| object.get(key));
        match value {
            Value::Null if previous == Some(value) => {}
            Value::Null => {
                return Err(MergeDiffError::UnrepresentableNull {
                    path: child_path(path, key),
                });
            }
            Value::Object(target) => {
                let previous = previous.and_then(Value::as_object);
                let changes = object_diff(previous, target, &child_path(path, key))?;
                if previous.is_none() || !changes.is_empty() {
                    patch.insert(key.clone(), Value::Object(changes));
                }
            }
            _ if previous != Some(value) => {
                patch.insert(key.clone(), value.clone());
            }
            _ => {}
        }
    }
    Ok(patch)
}

fn child_path(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MergeDiffError, merge_diff, merge_patch};

    #[test]
    fn applies_object_edits_without_changing_inputs() {
        let target = json!({
            "delete": 1, "keep": null, "nested": {"delete": 2, "keep": true},
            "items": [1, 2], "scalar": "old"
        });
        let patch = json!({
            "delete": null, "absent": null, "nested": {"delete": null, "add": 3},
            "items": [null], "scalar": {"absent": null}, "new": {"value": false}
        });
        let original_target = target.clone();
        let original_patch = patch.clone();
        assert_eq!(
            merge_patch(&target, &patch),
            json!({
                "keep": null, "nested": {"keep": true, "add": 3},
                "items": [null], "scalar": {}, "new": {"value": false}
            })
        );
        assert_eq!(target, original_target);
        assert_eq!(patch, original_patch);
    }

    #[test]
    fn replaces_the_root_for_any_non_object_patch() {
        let target = json!({"x": 1});
        for patch in [json!(null), json!(false), json!(42), json!("x"), json!([1])] {
            assert_eq!(merge_patch(&target, &patch), patch);
        }
        assert_eq!(merge_patch(&json!([1]), &json!({"x": 1})), json!({"x": 1}));
    }

    #[test]
    fn generated_patch_round_trips_representable_targets() -> Result<(), MergeDiffError> {
        let source = json!({"nested": {"keep": 1, "delete": null}, "items": [1], "old": true});
        let target = json!({"nested": {"keep": 1}, "items": [2, null], "new": {}});
        assert_eq!(
            merge_diff(&source, &target)?,
            json!({"nested": {"delete": null}, "items": [2, null], "new": {}, "old": null})
        );

        for (source, target) in [
            (source, target),
            (json!({"a": [1], "b": 2}), json!({"a": {}, "b": {}})),
            (json!({"x": 1}), json!({})),
            (json!({"x": 1}), json!({"x": 1})),
            (json!([1]), json!({})),
            (json!(false), json!({"x": {"y": true}})),
            (json!({"x": 1}), json!(null)),
            (json!(null), json!(1)),
            (json!([1]), json!([null, {"literal": null}])),
            (json!({}), json!({"array": [{"literal": null}]})),
        ] {
            let original_source = source.clone();
            let original_target = target.clone();
            let patch = merge_diff(&source, &target)?;
            assert_eq!(merge_patch(&source, &patch), target);
            assert_eq!(source, original_source);
            assert_eq!(target, original_target);
        }
        Ok(())
    }

    #[test]
    fn preserves_existing_null_members_by_omitting_them() -> Result<(), MergeDiffError> {
        for (source, target, expected_patch) in [
            (
                json!({"keep": null, "n": 1}),
                json!({"keep": null, "n": 2}),
                json!({"n": 2}),
            ),
            (
                json!({"nested": {"keep": null, "remove": true}, "unchanged": {"": null}}),
                json!({"nested": {"keep": null}, "unchanged": {"": null}}),
                json!({"nested": {"remove": null}}),
            ),
        ] {
            let patch = merge_diff(&source, &target)?;
            assert_eq!(patch, expected_patch);
            assert_eq!(merge_patch(&source, &patch), target);
        }
        Ok(())
    }

    #[test]
    fn rejects_new_null_members_with_escaped_paths() {
        for (source, target, path) in [
            (json!({}), json!({"literal": null}), "/literal"),
            (json!({"": 1}), json!({"": null}), "/"),
            (json!(false), json!({"a/b": {"~x": null}}), "/a~1b/~0x"),
        ] {
            assert_eq!(
                merge_diff(&source, &target),
                Err(MergeDiffError::UnrepresentableNull { path: path.into() })
            );
        }
    }
}
