//! MySQL functions that SQLite does not have, or has under the same name with
//! another meaning. Only the MySQL names use them: the translator writes the
//! call, and `register` puts what it calls on the connection.
use super::{DatabaseResult, SqlValue, err, json};
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::ValueRef;
use std::borrow::Cow;
use std::cmp::Ordering;

type Answer = Option<SqlValue>;

/// What a call gives. A column's type decides how SQLite compares it with a
/// bound value, and a call has none of its own, so the type is written out.
#[derive(Clone, Copy)]
enum Gives {
    /// Compared as the text columns are, without upper and lower case.
    Text,
    Integer,
    Number,
    /// Whatever it was given: text or a number.
    Any,
}
use Gives::{Any, Integer, Number, Text};

type Function = fn(&[ValueRef<'_>]) -> Answer;

/// The name in MySQL, how many values it takes (-1 for any number), and
/// whether a NULL among them makes the answer NULL.
const FUNCTIONS: &[(&str, i32, bool, Gives, Function)] = &[
    ("GREATEST", -1, true, Any, |v| most(v, Ordering::Greater)),
    ("LEAST", -1, true, Any, |v| most(v, Ordering::Less)),
    ("LEFT", 2, true, Text, |v| left(&text(v[0]), whole(v[1]))),
    ("RIGHT", 2, true, Text, |v| right(&text(v[0]), whole(v[1]))),
    ("LPAD", 3, true, Text, |v| {
        let (value, size) = (text(v[0]), whole(v[1]));
        padding(&value, size, &text(v[2])).and_then(|pad| left(&(pad + &value), size))
    }),
    ("RPAD", 3, true, Text, |v| {
        let (value, size) = (text(v[0]), whole(v[1]));
        padding(&value, size, &text(v[2])).and_then(|pad| left(&(value.into_owned() + &pad), size))
    }),
    ("REPEAT", 2, true, Text, |v| {
        let (value, times) = (text(v[0]), whole(v[1]).max(0) as usize);
        (value.len().saturating_mul(times) <= LONGEST).then(|| value.repeat(times).into())
    }),
    ("REVERSE", 1, true, Text, |v| {
        Some(text(v[0]).chars().rev().collect::<String>().into())
    }),
    ("SUBSTRING_INDEX", 3, true, Text, |v| {
        Some(
            substring_index(&text(v[0]), &text(v[1]), whole(v[2]))
                .to_owned()
                .into(),
        )
    }),
    ("LOCATE", 2, true, Integer, |v| locate(v[1], v[0], 1)),
    ("LOCATE", 3, true, Integer, |v| {
        locate(v[1], v[0], whole(v[2]))
    }),
    ("INSTR", 2, true, Integer, |v| locate(v[0], v[1], 1)),
    ("FIND_IN_SET", 2, true, Integer, |v| {
        let (wanted, list) = (text(v[0]), text(v[1]));
        let place = list
            .split(',')
            .position(|item| item.eq_ignore_ascii_case(&wanted));
        index(place.filter(|_| !list.is_empty()))
    }),
    ("FIELD", -1, false, Integer, |v| {
        let (wanted, rest) = v.split_first()?;
        let null = matches!(wanted, ValueRef::Null);
        index(rest.iter().position(|item| {
            !null && !matches!(item, ValueRef::Null) && order(*wanted, *item).is_eq()
        }))
    }),
    ("ELT", -1, false, Any, |v| {
        let place = match v.first()? {
            ValueRef::Null => 0,
            place => whole(*place),
        };
        let chosen = usize::try_from(place).ok().filter(|place| *place > 0)?;
        v.get(chosen)
            .and_then(|value| SqlValue::try_from(*value).ok())
    }),
    ("FLOOR", 1, true, Number, |v| rounded(v[0], f64::floor)),
    ("CEIL", 1, true, Number, |v| rounded(v[0], f64::ceil)),
    ("CEILING", 1, true, Number, |v| rounded(v[0], f64::ceil)),
    ("POW", 2, true, Number, |v| {
        real(float(v[0]).powf(float(v[1])))
    }),
    ("POWER", 2, true, Number, |v| {
        real(float(v[0]).powf(float(v[1])))
    }),
    ("SQRT", 1, true, Number, |v| real(float(v[0]).sqrt())),
    ("MOD", 2, true, Number, |v| {
        match (number(v[0]), number(v[1])) {
            (SqlValue::Integer(_), SqlValue::Integer(0)) => None,
            (SqlValue::Integer(a), SqlValue::Integer(b)) => Some(a.wrapping_rem(b).into()),
            _ => real(float(v[0]) % float(v[1])),
        }
    }),
    ("TRUNCATE", 2, true, Number, |v| {
        truncate(number(v[0]), whole(v[1]))
    }),
    ("FORMAT", 2, true, Text, |v| {
        Some(grouped(v[0], whole(v[1])).into())
    }),
    ("JSON_VALUE", 2, true, Any, json::value),
    ("JSON_LENGTH", 1, true, Integer, json::length),
    ("JSON_LENGTH", 2, true, Integer, json::length),
    ("JSON_KEYS", 1, true, Text, json::keys),
    ("JSON_KEYS", 2, true, Text, json::keys),
    ("JSON_CONTAINS", 2, true, Integer, json::contains),
    ("JSON_CONTAINS", 3, true, Integer, json::contains),
    ("JSON_CONTAINS_PATH", -1, true, Integer, json::contains_path),
    // CAST(... AS SIGNED) and AS UNSIGNED, which the translator writes so.
    ("SIGNED", 1, true, Integer, |v| {
        Some(match v[0] {
            ValueRef::Real(n) => SqlValue::Integer(n.round() as i64),
            value => match leading(&text(value), false).parse::<i128>() {
                Ok(n) => SqlValue::Integer(n.clamp(i64::MIN.into(), i64::MAX.into()) as i64),
                Err(_) => SqlValue::Integer(0),
            },
        })
    }),
];

/// No answer is longer than the longest text a database may hold.
const LONGEST: usize = 16 << 20;

pub(super) fn register(db: &rusqlite::Connection) -> DatabaseResult<()> {
    // DIRECTONLY keeps them out of indexes, checks and views, so that a copy
    // of the file still opens in every other program.
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_DIRECTONLY;
    for &(name, count, strict, _, function) in FUNCTIONS {
        let call = move |context: &mut Context<'_>| {
            let values: Vec<_> = (0..context.len()).map(|i| context.get_raw(i)).collect();
            if strict && values.iter().any(|v| matches!(v, ValueRef::Null)) {
                return Ok(SqlValue::Null);
            }
            Ok(function(&values).unwrap_or(SqlValue::Null))
        };
        db.create_scalar_function(own_name(name).as_str(), count, flags, call)
            .map_err(err)?;
    }
    Ok(())
}

fn own_name(name: &str) -> String {
    format!("mysql_{}", name.to_ascii_lowercase())
}

/// Whether `call` writes the function `name`, in capitals.
pub(super) fn known(name: &str) -> bool {
    matches!(
        name,
        "CHAR_LENGTH"
            | "CHARACTER_LENGTH"
            | "LENGTH"
            | "UCASE"
            | "LCASE"
            | "ISNULL"
            | "UUID"
            | "JSON_MERGE_PATCH"
    ) || FUNCTIONS.iter().any(|function| function.0 == name)
}

/// The SQL for a call of a `known` function, with its values already in SQL.
pub(super) fn call(name: &str, values: &[String]) -> String {
    let list = values.join(", ");
    match name {
        "CHAR_LENGTH" | "CHARACTER_LENGTH" => format!("length({list})"),
        // MySQL counts bytes here.
        "LENGTH" => format!("octet_length({list})"),
        "UCASE" => format!("upper({list})"),
        "LCASE" => format!("lower({list})"),
        "ISNULL" => format!("(({list}) IS NULL)"),
        // SQLite's own, for two values at a time.
        "JSON_MERGE_PATCH" if values.len() > 1 => values
            .iter()
            .cloned()
            .reduce(|all, next| format!("json_patch({all}, {next})"))
            .unwrap_or_default(),
        "UUID" if values.is_empty() => {
            let part = |bytes| format!("hex(randomblob({bytes}))");
            format!(
                "lower({} || '-' || {} || '-4' || substr({}, 2) || '-a' || substr({}, 2) || '-' || {})",
                part(4),
                part(2),
                part(2),
                part(2),
                part(6)
            )
        }
        _ => {
            let written = format!("{}({list})", own_name(name));
            match FUNCTIONS.iter().find(|function| function.0 == name) {
                // A text of it compares as the text columns do.
                _ if name == "JSON_VALUE" => format!("({written} COLLATE NOCASE)"),
                Some((_, _, _, Text, _)) => format!("(CAST({written} AS TEXT) COLLATE NOCASE)"),
                Some((_, _, _, Integer, _)) => format!("CAST({written} AS INTEGER)"),
                Some((_, _, _, Number, _)) => format!("CAST({written} AS NUMERIC)"),
                _ => written,
            }
        }
    }
}

pub(super) fn text(value: ValueRef<'_>) -> Cow<'_, str> {
    match value {
        ValueRef::Null => "".into(),
        ValueRef::Integer(n) => n.to_string().into(),
        ValueRef::Real(n) => n.to_string().into(),
        ValueRef::Text(text) | ValueRef::Blob(text) => String::from_utf8_lossy(text),
    }
}

/// The number a text starts with, as MySQL reads it. Nothing of it is "".
fn leading(text: &str, fraction: bool) -> &str {
    let text = text.trim_start();
    let digits = |from: usize| {
        let rest = &text.as_bytes()[from..];
        from + rest.iter().take_while(|b| b.is_ascii_digit()).count()
    };
    let start = usize::from(text.starts_with(['-', '+']));
    let mut end = digits(start);
    let mut found = end > start;
    if fraction {
        if text[end..].starts_with('.') {
            let after = digits(end + 1);
            found |= after > end + 1;
            end = after;
        }
        if text[end..].starts_with(['e', 'E']) {
            let sign = usize::from(text[end + 1..].starts_with(['-', '+']));
            let after = digits(end + 1 + sign);
            if after > end + 1 + sign {
                end = after;
            }
        }
    }
    if found { &text[..end] } else { "" }
}

/// An `Integer` or a `Real`.
fn number(value: ValueRef<'_>) -> SqlValue {
    match value {
        ValueRef::Integer(n) => SqlValue::Integer(n),
        ValueRef::Real(n) => SqlValue::Real(n),
        value => {
            let text = text(value);
            let digits = leading(&text, true);
            match digits.parse::<i64>() {
                Ok(n) => SqlValue::Integer(n),
                Err(_) => SqlValue::Real(digits.parse().unwrap_or(0.0)),
            }
        }
    }
}

fn float(value: ValueRef<'_>) -> f64 {
    match number(value) {
        SqlValue::Integer(n) => n as f64,
        SqlValue::Real(n) => n,
        _ => 0.0,
    }
}

fn whole(value: ValueRef<'_>) -> i64 {
    match number(value) {
        SqlValue::Integer(n) => n,
        SqlValue::Real(n) => n.round() as i64,
        _ => 0,
    }
}

/// A result past the largest number has no value here: MySQL refuses it.
fn real(n: f64) -> Answer {
    n.is_finite().then_some(SqlValue::Real(n))
}

/// Texts compare as text, and everything else as numbers.
fn order(a: ValueRef<'_>, b: ValueRef<'_>) -> Ordering {
    if let (ValueRef::Text(a), ValueRef::Text(b)) = (a, b) {
        return a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase());
    }
    match (number(a), number(b)) {
        (SqlValue::Integer(a), SqlValue::Integer(b)) => a.cmp(&b),
        _ => float(a).total_cmp(&float(b)),
    }
}

fn most(values: &[ValueRef<'_>], wanted: Ordering) -> Answer {
    let texts = values.iter().all(|v| matches!(v, ValueRef::Text(_)));
    let best = values.iter().copied().reduce(|best, value| {
        let ahead = if texts {
            order(value, best)
        } else {
            float(value).total_cmp(&float(best))
        };
        if ahead == wanted { value } else { best }
    })?;
    if texts {
        SqlValue::try_from(best).ok()
    } else {
        Some(number(best))
    }
}

fn left(text: &str, count: i64) -> Answer {
    let count = usize::try_from(count).unwrap_or(0);
    let end = text.char_indices().nth(count).map_or(text.len(), |c| c.0);
    Some(text[..end].to_owned().into())
}

fn right(text: &str, count: i64) -> Answer {
    let count = usize::try_from(count).unwrap_or(0);
    let start = text.chars().count().saturating_sub(count);
    let start = text.char_indices().nth(start).map_or(text.len(), |c| c.0);
    Some(text[start..].to_owned().into())
}

/// What brings `value` to `size` characters.
fn padding(value: &str, size: i64, pad: &str) -> Option<String> {
    let missing = usize::try_from(size)
        .ok()?
        .saturating_sub(value.chars().count());
    if missing == 0 {
        return Some(String::new());
    }
    if pad.is_empty() || missing.saturating_mul(4) > LONGEST {
        return None;
    }
    Some(pad.chars().cycle().take(missing).collect())
}

fn substring_index<'a>(text: &'a str, mark: &str, count: i64) -> &'a str {
    if mark.is_empty() || count == 0 {
        return "";
    }
    let nth = usize::try_from(count.unsigned_abs()).unwrap_or(usize::MAX) - 1;
    if count > 0 {
        let end = text.match_indices(mark).nth(nth);
        end.map_or(text, |(at, _)| &text[..at])
    } else {
        let start = text.rmatch_indices(mark).nth(nth);
        start.map_or(text, |(at, _)| &text[at + mark.len()..])
    }
}

/// A place counted from 1, and 0 for none.
fn index(place: Option<usize>) -> Answer {
    Some(SqlValue::Integer(place.map_or(0, |n| n as i64 + 1)))
}

fn locate(within: ValueRef<'_>, wanted: ValueRef<'_>, from: i64) -> Answer {
    // ASCII letters keep their length, so a place in one is one in the other.
    let within = text(within).to_ascii_lowercase();
    let wanted = text(wanted).to_ascii_lowercase();
    let Some(skip) = usize::try_from(from).ok().and_then(|n| n.checked_sub(1)) else {
        return index(None);
    };
    let start = match within.char_indices().nth(skip) {
        Some((at, _)) => at,
        None if within.chars().count() == skip => within.len(),
        None => return index(None),
    };
    let found = within[start..].find(&wanted);
    index(found.map(|at| skip + within[start..start + at].chars().count()))
}

fn rounded(value: ValueRef<'_>, round: fn(f64) -> f64) -> Answer {
    Some(match number(value) {
        SqlValue::Real(n) => {
            let n = round(n);
            // Whole numbers of this size are exact in both.
            if n.abs() < 9e15 {
                SqlValue::Integer(n as i64)
            } else {
                SqlValue::Real(n)
            }
        }
        whole => whole,
    })
}

/// Cut in its decimal digits: 1.13 times 100 is not quite 113.
fn truncate(value: SqlValue, places: i64) -> Answer {
    if places < 0 {
        let unit = u32::try_from(places.unsigned_abs())
            .ok()
            .and_then(|places| 10i64.checked_pow(places));
        let n = match value {
            SqlValue::Integer(n) => n,
            SqlValue::Real(n) => n as i64,
            _ => 0,
        };
        return Some(unit.map_or(0, |unit| n / unit * unit).into());
    }
    let SqlValue::Real(n) = value else {
        return Some(value);
    };
    let digits = n.to_string();
    let end = match digits.find('.') {
        Some(point) if places == 0 => point,
        Some(point) => digits.len().min(point + 1 + places.min(400) as usize),
        None => digits.len(),
    };
    real(digits[..end].parse().ok()?)
}

/// 1234.5 with two places is 1,234.50, rounded half up in its decimal digits.
fn grouped(value: ValueRef<'_>, places: i64) -> String {
    let places = places.clamp(0, 30) as usize;
    let digits = match number(value) {
        SqlValue::Integer(n) => n.to_string(),
        _ => float(value).to_string(),
    };
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", digits.as_str()),
    };
    let (before, after) = digits.split_once('.').unwrap_or((digits, ""));
    let mut kept: Vec<u8> = before.bytes().collect();
    kept.extend(after.bytes().chain(std::iter::repeat(b'0')).take(places));
    if after.as_bytes().get(places).is_some_and(|b| *b >= b'5') {
        let mut place = kept.len();
        loop {
            if place == 0 {
                kept.insert(0, b'1');
                break;
            }
            place -= 1;
            if kept[place] == b'9' {
                kept[place] = b'0';
            } else {
                kept[place] += 1;
                break;
            }
        }
    }
    let whole = kept.len() - places;
    let mut result = String::new();
    if kept.iter().any(|b| *b != b'0') {
        result.push_str(sign);
    }
    for (i, digit) in kept.iter().enumerate() {
        if i == whole {
            result.push('.');
        } else if i > 0 && i < whole && (whole - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(char::from(*digit));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::translate;
    use rusqlite::types::ValueRef;

    /// An expression, and what MariaDB answers to `SELECT` with it.
    const ANSWERS: &[(&str, &str)] = &[
        ("GREATEST(1, 5, 3)", "5"),
        ("GREATEST(10 - 25, 0)", "0"),
        ("GREATEST(1, NULL)", "NULL"),
        ("GREATEST('b', 'C', 'a')", "C"),
        ("GREATEST('5', 10)", "10"),
        ("LEAST(4, 2)", "2"),
        ("LEAST(2.5, 3)", "2.5"),
        ("LEAST(NULL, 3)", "NULL"),
        ("LEAST('10', 9)", "9"),
        ("LEFT('hello', 2)", "he"),
        ("LEFT('héllo', 2)", "hé"),
        ("LEFT('hello', 0)", ""),
        ("LEFT('hello', -1)", ""),
        ("LEFT('hello', 99)", "hello"),
        ("LEFT(12345, 2)", "12"),
        ("LEFT(NULL, 2)", "NULL"),
        ("LEFT('Bob', 1) = 'b'", "1"),
        ("RIGHT('hello', 2)", "lo"),
        ("RIGHT('hello', 0)", ""),
        ("RIGHT('héé', 2)", "éé"),
        ("RIGHT('hello', 99)", "hello"),
        ("CHAR_LENGTH('é')", "1"),
        ("CHARACTER_LENGTH('abc')", "3"),
        ("LENGTH('é')", "2"),
        ("UCASE('abc')", "ABC"),
        ("LCASE('ABC')", "abc"),
        ("REVERSE('abc')", "cba"),
        ("REPEAT('ab', 2)", "abab"),
        ("REPEAT('ab', 0)", ""),
        ("REPEAT('ab', -1)", ""),
        ("LPAD('5', 3, '0')", "005"),
        ("LPAD(5, 3, 0)", "005"),
        ("LPAD('hello', 3, '0')", "hel"),
        ("LPAD('5', 6, 'abc')", "abcab5"),
        ("LPAD('5', -1, '0')", "NULL"),
        ("RPAD('5', 3, '0')", "500"),
        ("RPAD('hello', 3, '0')", "hel"),
        ("SUBSTRING_INDEX('a:b:c', ':', 1)", "a"),
        ("SUBSTRING_INDEX('a:b:c', ':', 2)", "a:b"),
        ("SUBSTRING_INDEX('a:b:c', ':', -1)", "c"),
        ("SUBSTRING_INDEX('a:b:c', ':', -2)", "b:c"),
        ("SUBSTRING_INDEX('a:b:c', ':', 9)", "a:b:c"),
        ("SUBSTRING_INDEX('a:b:c', ':', -9)", "a:b:c"),
        ("SUBSTRING_INDEX('a:b:c', ':', 0)", ""),
        ("SUBSTRING_INDEX('license:abc', ':', -1)", "abc"),
        ("LOCATE('l', 'hello')", "3"),
        ("LOCATE('L', 'hello')", "3"),
        ("LOCATE('l', 'hello', 4)", "4"),
        ("LOCATE('l', 'hello', 5)", "0"),
        ("LOCATE('é', 'aéé')", "2"),
        ("LOCATE('x', 'hello')", "0"),
        ("INSTR('Hello', 'h')", "1"),
        ("INSTR('hello', 'lo')", "4"),
        ("FIND_IN_SET('b', 'a,b,c')", "2"),
        ("FIND_IN_SET('B', 'a,b,c')", "2"),
        ("FIND_IN_SET('x', 'a,b,c')", "0"),
        ("FIND_IN_SET('b', '')", "0"),
        ("FIND_IN_SET(2, '1,2')", "2"),
        ("FIND_IN_SET(NULL, 'a')", "NULL"),
        ("FIELD('b', 'a', 'b')", "2"),
        ("FIELD('x', 'a', 'b')", "0"),
        ("FIELD(3, 1, 2, 3)", "3"),
        ("FIELD(NULL, 'a')", "0"),
        ("FIELD('b', NULL, 'B')", "2"),
        ("ELT(2, 'a', 'b')", "b"),
        ("ELT(2, NULL, 'b')", "b"),
        ("ELT(3, 'a', 'b')", "NULL"),
        ("ELT(0, 'a', 'b')", "NULL"),
        ("ISNULL(NULL)", "1"),
        ("ISNULL(0)", "0"),
        ("FLOOR(2.7)", "2"),
        ("FLOOR(-2.1)", "-3"),
        ("FLOOR('2.7')", "2"),
        ("FLOOR(7)", "7"),
        ("FLOOR(NULL)", "NULL"),
        ("CEIL(2.1)", "3"),
        ("CEILING(-2.7)", "-2"),
        ("MOD(10, 3)", "1"),
        ("MOD(-10, 3)", "-1"),
        ("MOD(5.5, 2)", "1.5"),
        ("MOD(10, 0)", "NULL"),
        ("POW(2, 3)", "8"),
        ("POWER(2, 0.5) > 1.41", "1"),
        ("SQRT(9)", "3"),
        ("SQRT(-1)", "NULL"),
        ("TRUNCATE(5.789, 1)", "5.7"),
        ("TRUNCATE(1.13, 2)", "1.13"),
        ("TRUNCATE(-1.99, 0)", "-1"),
        ("TRUNCATE(129, -1)", "120"),
        ("FORMAT(1234567.891, 2)", "1,234,567.89"),
        ("FORMAT(1234567, 0)", "1,234,567"),
        ("FORMAT(-1234.5, 0)", "-1,235"),
        ("FORMAT(999.999, 2)", "1,000.00"),
        ("FORMAT(12, 2)", "12.00"),
        ("FORMAT(0.5, 1)", "0.5"),
        ("CAST('5.7' AS SIGNED)", "5"),
        ("CAST('12abc' AS UNSIGNED)", "12"),
        ("CAST('abc' AS SIGNED)", "0"),
        ("CAST(' -7' AS SIGNED INTEGER)", "-7"),
        ("CAST(5.7 AS SIGNED)", "6"),
        ("CAST(NULL AS SIGNED)", "NULL"),
        ("CAST(5 AS CHAR)", "5"),
        ("LENGTH(UUID())", "36"),
        ("UUID() = UUID()", "0"),
        (
            "GREATEST(LEAST(5, 3), CHAR_LENGTH(CONCAT('a', LEFT('bcd', 1))))",
            "3",
        ),
        (r#"JSON_VALUE('{"name":"Ann"}', '$.name')"#, r#"Ann"#),
        (r#"JSON_VALUE('{"name":"Ann"}', '$.name') = 'ann'"#, r#"1"#),
        (r#"JSON_VALUE('{"cash":500}', '$.cash')"#, r#"500"#),
        (r#"JSON_VALUE('{"cash":500}', '$.cash') > 60"#, r#"1"#),
        (
            r#"JSON_VALUE('{"a b":[1,{"c":2.5}]}', '$."a b"[1].c')"#,
            r#"2.5"#,
        ),
        (r#"JSON_VALUE('{"a":true}', '$.a')"#, r#"1"#),
        (r#"JSON_VALUE('{"a":null}', '$.a')"#, r#"NULL"#),
        (r#"JSON_VALUE('{"a":{}}', '$.a')"#, r#"NULL"#),
        (r#"JSON_VALUE('{"a":1}', '$.b')"#, r#"NULL"#),
        (r#"JSON_VALUE('{"a":{"x":3}}', '$.a[0].x')"#, r#"3"#),
        (r#"JSON_VALUE('{"a":1}', 'a')"#, r#"NULL"#),
        (r#"JSON_VALUE('5', '$')"#, r#"5"#),
        (r#"JSON_VALUE('no json', '$.a')"#, r#"NULL"#),
        (r#"JSON_LENGTH('[1,2,3]')"#, r#"3"#),
        (r#"JSON_LENGTH('{"a":1,"b":2}')"#, r#"2"#),
        (r#"JSON_LENGTH('5')"#, r#"1"#),
        (r#"JSON_LENGTH('{"a":[1,2]}', '$.a')"#, r#"2"#),
        (r#"JSON_LENGTH('{"a":[1,2]}', '$.b')"#, r#"NULL"#),
        (r#"JSON_LENGTH(NULL)"#, r#"NULL"#),
        (r#"JSON_KEYS('{"a":1,"b":2}')"#, r#"["a","b"]"#),
        (r#"JSON_KEYS('{"x":{"q":1}}', '$.x')"#, r#"["q"]"#),
        (r#"JSON_KEYS('[1]')"#, r#"NULL"#),
        (r#"JSON_CONTAINS('["a","b"]', '"b"')"#, r#"1"#),
        (r#"JSON_CONTAINS('["a","b"]', '"B"')"#, r#"0"#),
        (r#"JSON_CONTAINS('[1,2,[3]]', '[1,2]')"#, r#"1"#),
        (r#"JSON_CONTAINS('[1,2,[3]]', '3')"#, r#"1"#),
        (r#"JSON_CONTAINS('[1]', '[]')"#, r#"1"#),
        (r#"JSON_CONTAINS('1', '[1]')"#, r#"0"#),
        (r#"JSON_CONTAINS('1', '1.0')"#, r#"1"#),
        ("JSON_CONTAINS('9007199254740992', '9007199254740993')", "0"),
        (
            "JSON_CONTAINS('9007199254740993', '9007199254740992.0')",
            "0",
        ),
        ("JSON_CONTAINS('1.5', '1')", "0"),
        (
            r#"JSON_CONTAINS('{"a":1,"b":{"c":2}}', '{"b":{"c":2}}')"#,
            r#"1"#,
        ),
        (r#"JSON_CONTAINS('{"a":1}', '1')"#, r#"0"#),
        (r#"JSON_CONTAINS('{"a":1}', '1', '$.a')"#, r#"1"#),
        (r#"JSON_CONTAINS('{"a":1}', '1', '$.q')"#, r#"0"#),
        (
            r#"JSON_CONTAINS('[{"name":"police","grade":1}]', '{"name":"police"}')"#,
            r#"1"#,
        ),
        (r#"JSON_CONTAINS('[1]', NULL)"#, r#"NULL"#),
        (
            r#"JSON_CONTAINS_PATH('{"a":1}', 'one', '$.a', '$.b')"#,
            r#"1"#,
        ),
        (
            r#"JSON_CONTAINS_PATH('{"a":1}', 'all', '$.a', '$.b')"#,
            r#"0"#,
        ),
        (
            r#"JSON_MERGE_PATCH('{"a":1,"b":2}', '{"a":null,"c":3}', '{"d":4}')"#,
            r#"{"b":2,"c":3,"d":4}"#,
        ),
    ];

    fn asked(db: &rusqlite::Connection, sql: &str) -> String {
        let statement = match translate::plan(sql) {
            Ok((mut statements, _)) => statements.remove(0),
            Err(why) => return format!("refused: {why}"),
        };
        db.query_row(&statement, [], |row| {
            Ok(match row.get_ref(0)? {
                ValueRef::Null => "NULL".to_owned(),
                ValueRef::Integer(n) => n.to_string(),
                ValueRef::Real(n) => n.to_string(),
                ValueRef::Text(text) | ValueRef::Blob(text) => {
                    String::from_utf8_lossy(text).into_owned()
                }
            })
        })
        .unwrap_or_else(|why| format!("{why}"))
    }

    fn database() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        super::register(&db).unwrap();
        db
    }

    #[test]
    fn functions_answer_as_in_mysql() {
        let db = database();
        let wrong: Vec<_> = ANSWERS
            .iter()
            .filter_map(|(ask, wanted)| {
                let got = asked(&db, &format!("SELECT {ask}"));
                (got != *wanted).then(|| format!("{ask}: {got:?}, not {wanted:?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn group_concat_takes_a_separator() {
        let db = database();
        db.execute_batch(
            "CREATE TABLE p(name TEXT, job TEXT); INSERT INTO p VALUES('Bob','ems'),('Ann','police'),(NULL,'ems')",
        )
        .unwrap();
        for (ask, wanted) in [
            ("GROUP_CONCAT(name)", "Bob,Ann"),
            ("GROUP_CONCAT(name SEPARATOR '; ')", "Bob; Ann"),
            (
                "GROUP_CONCAT(name ORDER BY name SEPARATOR ' | ')",
                "Ann | Bob",
            ),
            ("GROUP_CONCAT(name ORDER BY name DESC)", "Bob,Ann"),
            ("GROUP_CONCAT(DISTINCT job ORDER BY job)", "ems,police"),
            (
                "GROUP_CONCAT(DISTINCT job ORDER BY job SEPARATOR ',')",
                "ems,police",
            ),
            (
                "GROUP_CONCAT(name, ':', job SEPARATOR ' ')",
                "Bob:ems Ann:police",
            ),
        ] {
            assert_eq!(asked(&db, &format!("SELECT {ask} FROM p")), wanted, "{ask}");
        }
        // SQLite joins distinct values with a comma only.
        assert!(
            asked(
                &db,
                "SELECT GROUP_CONCAT(DISTINCT job SEPARATOR ';') FROM p"
            )
            .contains("DISTINCT")
        );
    }

    /// `left`, `format` or `field` can also be what a table is called.
    #[test]
    fn a_table_can_have_the_name_of_a_function() {
        let db = database();
        for sql in [
            "CREATE TABLE field (id INT PRIMARY KEY, format TEXT, mod INT)",
            "INSERT INTO field (id, format, mod) VALUES (1, 'a', FLOOR(2.5))",
            "INSERT INTO field (id, format, mod) VALUES (1, 'b', 9) ON DUPLICATE KEY UPDATE mod = GREATEST(mod, VALUES(mod))",
            "CREATE TABLE crop (id INT, field INT, FOREIGN KEY (field) REFERENCES field (id))",
            "UPDATE field SET mod = LEAST(mod, 5) WHERE LEFT(format, 1) = 'A'",
        ] {
            for statement in translate::plan(sql).unwrap().0 {
                db.execute(&statement, [])
                    .unwrap_or_else(|why| panic!("{statement}: {why}"));
            }
        }
        assert_eq!(asked(&db, "SELECT mod FROM field"), "5");
    }

    /// A long answer is NULL, as past MySQL's max_allowed_packet, and does not
    /// take the memory first.
    #[test]
    fn a_call_cannot_ask_for_endless_text() {
        let db = database();
        for ask in [
            "REPEAT('abc', 9000000000000000000)",
            "LPAD('a', 9000000000, 'x')",
            "RPAD('a', 9000000000, 'x')",
        ] {
            assert_eq!(asked(&db, &format!("SELECT {ask}")), "NULL", "{ask}");
        }
    }

    /// The usual framework queries, with a value the script binds.
    #[test]
    fn json_functions_read_a_players_columns() {
        let db = database();
        db.execute_batch(
            r#"CREATE TABLE players(id INT, info TEXT, groups TEXT);
            INSERT INTO players VALUES
                (1, '{"firstname":"Ann","phone":"555"}', '["police","ems"]'),
                (2, '{"firstname":"Bob","phone":"777"}', '[]'),
                (3, NULL, 'no json')"#,
        )
        .unwrap();
        for (ask, bound, wanted) in [
            ("JSON_VALUE(info, '$.phone') = ?", "777", 2),
            ("JSON_VALUE(info, ?) LIKE 'an%'", "$.firstname", 1),
            ("JSON_CONTAINS(groups, ?)", "\"ems\"", 1),
            ("JSON_LENGTH(groups) = 0 AND id > ?", "0", 2),
        ] {
            let sql = format!("SELECT GROUP_CONCAT(id) FROM players WHERE {ask}");
            let statement = translate::plan(&sql).unwrap().0.remove(0);
            let got: Option<String> = db.query_row(&statement, [bound], |row| row.get(0)).unwrap();
            assert_eq!(got, Some(wanted.to_string()), "{ask}");
        }
        // A search without end gives up instead of holding the server.
        let long = format!("[{}]", vec!["1"; 4000].join(","));
        let none = format!("[{}]", vec!["1"; 4000].join(",") + ",2");
        let ask = format!("SELECT JSON_CONTAINS('{long}', '{none}')");
        assert_eq!(asked(&db, &ask), "0");
        let many = format!("[{}]", vec!["2"; 4000].join(",") + ",1");
        let ask = format!("SELECT JSON_CONTAINS('{many}', '{long}')");
        assert_eq!(asked(&db, &ask), "NULL");
    }
}
