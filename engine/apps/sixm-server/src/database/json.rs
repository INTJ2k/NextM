//! MySQL's JSON functions that SQLite does not have, for the table in
//! `functions.rs`. A text that is no JSON, a path that is not one and a place
//! that is not there give NULL, as in MariaDB.
use super::SqlValue;
use rusqlite::types::ValueRef;
use serde_json::Value;

type Answer = Option<SqlValue>;

/// More comparisons than this in one JSON_CONTAINS have no answer: a function
/// runs on past the statement's own time limit.
const STEPS: u32 = 5_000_000;

fn read(value: ValueRef<'_>) -> Option<Value> {
    serde_json::from_str(&super::functions::text(value)).ok()
}

/// One step of a path such as `$.grade."pay day"[0]`.
#[derive(Debug, PartialEq)]
enum Step {
    Key(String),
    Item(usize),
}

/// No `*`, `**` and `last`, which can name several places or need the length.
fn path(value: ValueRef<'_>) -> Option<Vec<Step>> {
    let text = super::functions::text(value);
    let mut rest = text.trim().strip_prefix('$')?;
    let mut steps = Vec::new();
    while !rest.is_empty() {
        if let Some(item) = rest.strip_prefix('[') {
            let (number, after) = item.split_once(']')?;
            steps.push(Step::Item(number.trim().parse().ok()?));
            rest = after;
        } else if let Some(quoted) = rest.strip_prefix(".\"") {
            let mut escaped = false;
            let end = quoted.find(|c| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            })?;
            let key = serde_json::from_str(&format!("\"{}\"", &quoted[..end])).ok()?;
            steps.push(Step::Key(key));
            rest = &quoted[end + 1..];
        } else {
            let key = rest.strip_prefix('.')?;
            let end = key.find(['.', '[']).unwrap_or(key.len());
            if end == 0 || key[..end].contains(['*', '"', ' ']) {
                return None;
            }
            steps.push(Step::Key(key[..end].to_owned()));
            rest = &key[end..];
        }
    }
    Some(steps)
}

fn place<'a>(mut value: &'a Value, path: &[Step]) -> Option<&'a Value> {
    for step in path {
        value = match (step, value) {
            (Step::Key(key), Value::Object(fields)) => fields.get(key)?,
            (Step::Item(item), Value::Array(items)) => items.get(*item)?,
            // A single value is also the first of itself.
            (Step::Item(0), value) => value,
            _ => return None,
        };
    }
    Some(value)
}

/// The document, or what its path in the value at `at` leads to.
fn part(values: &[ValueRef<'_>], at: usize) -> Option<Value> {
    let document = read(values[0])?;
    match values.get(at) {
        Some(given) => place(&document, &path(*given)?).cloned(),
        None => Some(document),
    }
}

/// A single value without its quotes. A number stays one.
pub(super) fn value(values: &[ValueRef<'_>]) -> Answer {
    match part(values, 1)? {
        Value::String(text) => Some(text.into()),
        Value::Bool(yes) => Some(i64::from(yes).into()),
        Value::Number(n) => Some(match (n.as_i64(), n.is_u64()) {
            (Some(n), _) => n.into(),
            (None, true) => n.to_string().into(),
            _ => n.as_f64()?.into(),
        }),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

pub(super) fn length(values: &[ValueRef<'_>]) -> Answer {
    let length = match part(values, 1)? {
        Value::Array(items) => items.len(),
        Value::Object(fields) => fields.len(),
        _ => 1,
    };
    Some((length as i64).into())
}

pub(super) fn keys(values: &[ValueRef<'_>]) -> Answer {
    let Value::Object(fields) = part(values, 1)? else {
        return None;
    };
    let keys: Vec<_> = fields.keys().collect();
    serde_json::to_string(&keys).ok().map(Into::into)
}

pub(super) fn contains(values: &[ValueRef<'_>]) -> Answer {
    let (document, wanted) = (read(values[0])?, read(values[1])?);
    let within = match values.get(2) {
        Some(given) => place(&document, &path(*given)?),
        None => Some(&document),
    };
    let mut steps = STEPS;
    let found = match within {
        Some(within) => holds(within, &wanted, &mut steps)?,
        None => false,
    };
    Some(i64::from(found).into())
}

/// Whether all of `wanted` is in `within`, or nothing after too many steps.
fn holds(within: &Value, wanted: &Value, steps: &mut u32) -> Option<bool> {
    *steps = steps.checked_sub(1)?;
    let mut some = |items: &[Value], wanted: &Value| -> Option<bool> {
        for item in items {
            if holds(item, wanted, steps)? {
                return Some(true);
            }
        }
        Some(false)
    };
    Some(match (within, wanted) {
        (Value::Array(items), Value::Array(all)) => {
            for wanted in all {
                if !some(items, wanted)? {
                    return Some(false);
                }
            }
            true
        }
        (Value::Array(items), wanted) => some(items, wanted)?,
        (Value::Object(fields), Value::Object(all)) => {
            for (key, wanted) in all {
                match fields.get(key) {
                    Some(value) if holds(value, wanted, steps)? => {}
                    _ => return Some(false),
                }
            }
            true
        }
        // 1 and 1.0 are the same number.
        (Value::Number(a), Value::Number(b)) => {
            // Adjacent integer IDs above 2^53 can share a floating-point value.
            // Only convert a mixed pair, and compare in the integer domain.
            if a.is_f64() == b.is_f64() {
                a == b
            } else {
                let (real, integer) = if a.is_f64() { (a, b) } else { (b, a) };
                let real = real.as_f64()?;
                let integer = integer
                    .as_i64()
                    .map(i128::from)
                    .or_else(|| integer.as_u64().map(i128::from))?;
                real.fract() == 0.0 && real as i128 == integer
            }
        }
        (within, wanted) => within == wanted,
    })
}

pub(super) fn contains_path(values: &[ValueRef<'_>]) -> Answer {
    let [document, amount, paths @ ..] = values else {
        return None;
    };
    let document = read(*document)?;
    let amount = super::functions::text(*amount);
    let mut found = Vec::new();
    for given in paths {
        found.push(place(&document, &path(*given)?).is_some());
    }
    let all = amount.eq_ignore_ascii_case("all");
    if found.is_empty() || !(all || amount.eq_ignore_ascii_case("one")) {
        return None;
    }
    let answer = if all {
        !found.contains(&false)
    } else {
        found.contains(&true)
    };
    Some(i64::from(answer).into())
}
