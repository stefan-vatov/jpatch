use num_bigint::BigInt;
use serde_json::Value;

pub(crate) fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            left == right
                || matches!(
                    (Decimal::parse(left.as_str()), Decimal::parse(right.as_str())),
                    (Some(left), Some(right)) if left == right
                )
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, value)| right.get(key).is_some_and(|other| equal(value, other)))
        }
        _ => left == right,
    }
}

/// A decimal coefficient with no leading or trailing zeros, times a power of ten.
#[derive(PartialEq, Eq)]
struct Decimal {
    negative: bool,
    digits: String,
    exponent: BigInt,
}

impl Decimal {
    fn parse(number: &str) -> Option<Self> {
        let (negative, unsigned) = match number.strip_prefix('-') {
            Some(unsigned) => (true, unsigned),
            None => (false, number),
        };
        let (coefficient, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((coefficient, exponent)) => (coefficient, exponent.parse::<BigInt>().ok()?),
            None => (unsigned, BigInt::ZERO),
        };
        let (digits, fraction_len) = match coefficient.split_once('.') {
            Some((whole, fraction)) => (format!("{whole}{fraction}"), fraction.len()),
            None => (coefficient.to_owned(), 0),
        };
        let without_leading = digits.trim_start_matches('0');
        let significant = without_leading.trim_end_matches('0');
        if significant.is_empty() {
            return Some(Self {
                negative: false,
                digits: String::new(),
                exponent: BigInt::ZERO,
            });
        }

        // Adjust the exponent without expanding the decimal, even for huge exponents.
        let trailing = without_leading.len() - significant.len();
        let exponent = exponent + trailing - fraction_len;
        Some(Self {
            negative,
            digits: significant.to_owned(),
            exponent,
        })
    }
}
