use std::str::FromStr;

use serde_json::Value;
use thiserror::Error;

/// A parsed RFC 6901 JSON Pointer in string form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointer(Vec<String>);

/// A failure to parse a pointer or resolve it to a JSON value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum PointerError {
    /// A nonempty pointer must start with `/`.
    #[error("a nonempty pointer must start with '/'")]
    MissingLeadingSlash,
    /// A tilde must be followed by `0` or `1`.
    #[error("a pointer escape must be '~0' or '~1'")]
    InvalidEscape,
    /// An array index must be an unsigned decimal integer without leading zeros.
    #[error("invalid array index")]
    InvalidArrayIndex,
    /// The index is outside the allowed range for this array operation.
    #[error("array index is out of bounds")]
    ArrayIndexOutOfBounds,
    /// The object does not have the requested member.
    #[error("object member does not exist")]
    MissingMember,
    /// A path continued past a scalar or null value.
    #[error("expected an object or array")]
    ExpectedContainer,
}

impl Pointer {
    /// Parses a pointer, with the empty string denoting the root.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing leading slash or a malformed tilde escape.
    ///
    /// # Examples
    ///
    /// ```
    /// use jpatch::{Pointer, PointerError};
    /// use serde_json::json;
    ///
    /// # fn main() -> Result<(), PointerError> {
    /// let document = json!({"a/b": [42]});
    /// let pointer = Pointer::parse("/a~1b/0")?;
    /// assert_eq!(pointer.resolve(&document)?, &json!(42));
    /// # Ok(())
    /// # }
    /// ```
    pub fn parse(path: &str) -> Result<Self, PointerError> {
        if path.is_empty() {
            return Ok(Self(Vec::new()));
        }
        let tokens = path
            .strip_prefix('/')
            .ok_or(PointerError::MissingLeadingSlash)?;
        tokens
            .split('/')
            .map(decode_token)
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Resolves the pointer to an existing value in `document`.
    ///
    /// # Errors
    ///
    /// Returns an error if any token fails to select an existing member or element.
    pub fn resolve<'a>(&self, document: &'a Value) -> Result<&'a Value, PointerError> {
        self.0
            .iter()
            .try_fold(document, |value, token| match value {
                Value::Object(object) => object.get(token).ok_or(PointerError::MissingMember),
                Value::Array(array) => array
                    .get(array_index(token)?)
                    .ok_or(PointerError::ArrayIndexOutOfBounds),
                _ => Err(PointerError::ExpectedContainer),
            })
    }

    pub(crate) fn tokens(&self) -> &[String] {
        &self.0
    }
}

impl FromStr for Pointer {
    type Err = PointerError;

    fn from_str(path: &str) -> Result<Self, Self::Err> {
        Self::parse(path)
    }
}

fn decode_token(token: &str) -> Result<String, PointerError> {
    let mut decoded = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(character) = chars.next() {
        decoded.push(match character {
            '~' => match chars.next() {
                Some('0') => '~',
                Some('1') => '/',
                _ => return Err(PointerError::InvalidEscape),
            },
            character => character,
        });
    }
    Ok(decoded)
}

pub(crate) fn resolve_mut<'a>(
    document: &'a mut Value,
    tokens: &[String],
) -> Result<&'a mut Value, PointerError> {
    tokens
        .iter()
        .try_fold(document, |value, token| match value {
            Value::Object(object) => object.get_mut(token).ok_or(PointerError::MissingMember),
            Value::Array(array) => array
                .get_mut(array_index(token)?)
                .ok_or(PointerError::ArrayIndexOutOfBounds),
            _ => Err(PointerError::ExpectedContainer),
        })
}

pub(crate) fn array_index(token: &str) -> Result<usize, PointerError> {
    if token.is_empty()
        || (token.len() > 1 && token.starts_with('0'))
        || !token.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(PointerError::InvalidArrayIndex);
    }
    token
        .parse()
        .map_err(|_| PointerError::ArrayIndexOutOfBounds)
}

#[cfg(test)]
mod tests {
    use super::{Pointer, PointerError, array_index};

    #[test]
    fn parses_tokens_and_rejects_malformed_pointers() -> Result<(), PointerError> {
        assert!(Pointer::parse("")?.tokens().is_empty());
        assert_eq!(
            Pointer::parse("//~01/~1/~0/λ")?.tokens(),
            ["", "~1", "/", "~", "λ"]
        );
        for path in ["foo", "#/foo"] {
            assert_eq!(Pointer::parse(path), Err(PointerError::MissingLeadingSlash));
        }
        for path in ["/~", "/~2", "/~~0", "/foo~/bar"] {
            assert_eq!(Pointer::parse(path), Err(PointerError::InvalidEscape));
        }
        Ok(())
    }

    #[test]
    fn distinguishes_invalid_and_unrepresentable_indices() {
        assert_eq!(array_index("0"), Ok(0));
        assert_eq!(array_index("10"), Ok(10));
        for token in ["", "-", "00", "01", "-1", "+1", " 1", "1.0", "١"] {
            assert_eq!(array_index(token), Err(PointerError::InvalidArrayIndex));
        }
        assert_eq!(
            array_index(&format!("{}0", usize::MAX)),
            Err(PointerError::ArrayIndexOutOfBounds)
        );
    }
}
