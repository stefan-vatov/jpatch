use std::fmt;

use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::equality::equal;
use crate::pointer::{Pointer, PointerError, array_index, resolve_mut};

/// A JSON Patch document, serialized as an ordered array of operations.
pub type Patch = Vec<Operation>;

/// A single RFC 6902 operation. Paths are validated when the patch is applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Operation {
    /// Inserts an array element or sets an object member or the root.
    Add { path: String, value: Value },
    /// Removes an existing value.
    Remove { path: String },
    /// Replaces an existing value.
    Replace { path: String, value: Value },
    /// Removes a value from `from` and adds it at `path`.
    Move { from: String, path: String },
    /// Adds a copy of the existing value at `from` to `path`.
    Copy { from: String, path: String },
    /// Checks that a value exists and is equal to `value` under RFC 6902.
    Test { path: String, value: Value },
}

#[derive(Deserialize)]
#[serde(remote = "Operation", tag = "op", rename_all = "lowercase")]
enum OperationFields {
    Add { path: String, value: Value },
    Remove { path: String },
    Replace { path: String, value: Value },
    Move { from: String, path: String },
    Copy { from: String, path: String },
    Test { path: String, value: Value },
}

impl<'de> Deserialize<'de> for Operation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OperationVisitor;

        impl<'de> Visitor<'de> for OperationVisitor {
            type Value = Operation;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON Patch operation object")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                OperationFields::deserialize(MapAccessDeserializer::new(map))
            }
        }

        // Internally tagged enums also accept positional sequences by default.
        deserializer.deserialize_map(OperationVisitor)
    }
}

impl Operation {
    fn path(&self) -> &str {
        match self {
            Self::Add { path, .. }
            | Self::Remove { path }
            | Self::Replace { path, .. }
            | Self::Move { path, .. }
            | Self::Copy { path, .. }
            | Self::Test { path, .. } => path,
        }
    }
}

/// A failure to apply an operation in a JSON Patch document.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("operation {index} failed at {path:?}: {kind}")]
#[non_exhaustive]
pub struct PatchError {
    /// Zero-based index of the failing operation.
    pub index: usize,
    /// The failing pointer, including `from` when source resolution fails.
    pub path: String,
    /// The reason the operation failed.
    #[source]
    pub kind: PatchErrorKind,
}

/// The reason a JSON Patch operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum PatchErrorKind {
    /// A pointer could not be parsed or evaluated for the operation.
    #[error(transparent)]
    Pointer(#[from] PointerError),
    /// The move's destination is a proper descendant of its source.
    #[error("cannot move a value into its own descendant")]
    MoveIntoDescendant,
    /// The existing and expected values are unequal.
    #[error("test value does not equal the existing value")]
    TestFailed,
}

/// Applies operations in order and publishes the resulting document on success.
/// A remove at the root leaves JSON null as the document's root value.
///
/// # Errors
///
/// Returns the first failed operation as a [`PatchError`] and leaves the input
/// document unchanged.
///
/// # Examples
///
/// ```
/// use jpatch::{Patch, apply};
/// use serde_json::json;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let patch: Patch = serde_json::from_str(
///     r#"[{"op":"add","path":"/items/-","value":"new"}]"#,
/// )?;
/// let mut document = json!({"items": []});
/// apply(&mut document, &patch)?;
/// assert_eq!(document, json!({"items": ["new"]}));
/// # Ok(())
/// # }
/// ```
pub fn apply(document: &mut Value, patch: &[Operation]) -> Result<(), PatchError> {
    if patch.is_empty() {
        return Ok(());
    }
    let mut working = document.clone();
    for (index, operation) in patch.iter().enumerate() {
        apply_operation(&mut working, operation).map_err(|(path, kind)| PatchError {
            index,
            path: path.to_owned(),
            kind,
        })?;
    }
    *document = working;
    Ok(())
}

fn apply_operation<'a>(
    document: &mut Value,
    operation: &'a Operation,
) -> Result<(), (&'a str, PatchErrorKind)> {
    let path = operation.path();
    let destination_error = |error: PointerError| (path, error.into());
    let pointer = Pointer::parse(path).map_err(destination_error)?;
    let tokens = pointer.tokens();

    match operation {
        Operation::Add { value, .. } => {
            add(document, tokens, value.clone()).map_err(destination_error)
        }
        Operation::Remove { .. } => remove(document, tokens)
            .map(drop)
            .map_err(destination_error),
        Operation::Replace { value, .. } => {
            *resolve_mut(document, tokens).map_err(destination_error)? = value.clone();
            Ok(())
        }
        Operation::Move { from, .. } => {
            let source_error = |error: PointerError| (from.as_str(), error.into());
            let source = Pointer::parse(from).map_err(source_error)?;
            let source_tokens = source.tokens();
            if tokens.len() > source_tokens.len() && tokens.starts_with(source_tokens) {
                return Err((path, PatchErrorKind::MoveIntoDescendant));
            }
            let value = remove(document, source_tokens).map_err(source_error)?;
            add(document, tokens, value).map_err(destination_error)
        }
        Operation::Copy { from, .. } => {
            let source_error = |error: PointerError| (from.as_str(), error.into());
            let source = Pointer::parse(from).map_err(source_error)?;
            let value = source.resolve(document).map_err(source_error)?.clone();
            add(document, tokens, value).map_err(destination_error)
        }
        Operation::Test { value, .. } => {
            let actual = pointer.resolve(document).map_err(destination_error)?;
            equal(actual, value)
                .then_some(())
                .ok_or((path, PatchErrorKind::TestFailed))
        }
    }
}

fn add(document: &mut Value, tokens: &[String], value: Value) -> Result<(), PointerError> {
    let Some((token, parent)) = tokens.split_last() else {
        *document = value;
        return Ok(());
    };
    match resolve_mut(document, parent)? {
        Value::Object(object) => {
            object.insert(token.clone(), value);
        }
        Value::Array(array) if token == "-" => array.push(value),
        Value::Array(array) => {
            let index = array_index(token)?;
            if index > array.len() {
                return Err(PointerError::ArrayIndexOutOfBounds);
            }
            array.insert(index, value);
        }
        _ => return Err(PointerError::ExpectedContainer),
    }
    Ok(())
}

fn remove(document: &mut Value, tokens: &[String]) -> Result<Value, PointerError> {
    let Some((token, parent)) = tokens.split_last() else {
        return Ok(std::mem::take(document));
    };
    match resolve_mut(document, parent)? {
        Value::Object(object) => object.remove(token).ok_or(PointerError::MissingMember),
        Value::Array(array) => {
            let index = array_index(token)?;
            if index >= array.len() {
                return Err(PointerError::ArrayIndexOutOfBounds);
            }
            Ok(array.remove(index))
        }
        _ => Err(PointerError::ExpectedContainer),
    }
}
