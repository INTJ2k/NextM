//! MySQL spelling compatibility only. SQLite still prepares and authorizes every
//! statement. The caller executes generated indexes in the same transaction.
use super::functions;

type ResultOf<T> = Result<T, String>;

pub(super) fn at(tokens: &[&str], position: usize, words: &[&str]) -> bool {
    tokens
        .get(position..position + words.len())
        .is_some_and(|part| {
            part.iter()
                .zip(words)
                .all(|(token, word)| token.eq_ignore_ascii_case(word))
        })
}

fn lex(sql: &str) -> ResultOf<Vec<&str>> {
    tokenize(sql, false)
}
pub(super) fn tokenize(sql: &str, dump: bool) -> ResultOf<Vec<&str>> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    let mut depth = 0usize;
    while index < bytes.len() {
        let start = index;
        let byte = bytes[index];
        index += 1;
        match byte {
            c if c.is_ascii_whitespace() => continue,
            b'#' | b'-' if byte == b'#' || bytes.get(index) == Some(&b'-') => {
                if byte == b'-'
                    && bytes
                        .get(index + 1)
                        .is_some_and(|c| !c.is_ascii_whitespace())
                {
                    return Err("separate subtraction signs with spaces".into());
                }
                while index < bytes.len() && !matches!(bytes[index], b'\n' | b'\r') {
                    index += 1;
                }
                continue;
            }
            b'/' if bytes.get(index) == Some(&b'*') => {
                if bytes.get(index + 1) == Some(&b'!') {
                    return Err("expand version comments first".into());
                }
                index += 1;
                index += sql[index..].find("*/").ok_or("close the comment")? + 2;
                continue;
            }
            b'\'' | b'"' | 96 => loop {
                let current = *bytes.get(index).ok_or("close the quoted value")?;
                index += 1;
                if current == b'\\' && byte != 96 {
                    match bytes.get(index) {
                        Some(b'0') => return Err("NUL escape is not supported".into()),
                        Some(b'\'' | b'"' | b'\\' | b'n' | b'r' | b't' | b'%' | b'_') => index += 1,
                        _ => return Err("unsupported MySQL string escape; bind a value".into()),
                    }
                    continue;
                }
                if current == byte {
                    if bytes.get(index) != Some(&byte) {
                        break;
                    }
                    index += 1;
                }
            },
            b'(' => {
                depth += 1;
                if depth > 64 {
                    return Err("reduce nesting".into());
                }
            }
            b')' => depth = depth.checked_sub(1).ok_or("unmatched parenthesis")?,
            b';' => {
                if depth != 0 {
                    return Err("one statement per call".into());
                }
            }
            b'0'..=b'9' | b'.'
                if byte != b'.' || bytes.get(index).is_some_and(u8::is_ascii_digit) =>
            {
                while bytes
                    .get(index)
                    .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
                {
                    index += 1;
                }
                if matches!(bytes.get(index), Some(b'e' | b'E')) {
                    index += 1;
                    if matches!(bytes.get(index), Some(b'+' | b'-')) {
                        index += 1;
                    }
                    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                        index += 1;
                    }
                }
            }
            b'@' | b':' | b'$' | b'?' | b'_' | b'a'..=b'z' | b'A'..=b'Z' | 128..=255 => {
                while bytes.get(index).is_some_and(|b| {
                    b.is_ascii_alphanumeric() || *b >= 128 || matches!(*b, b'_' | b'$')
                }) {
                    index += 1;
                }
            }
            _ => {
                for operator in [
                    "<=>", "->>", "->", "<=", ">=", "!=", "<>", "<<", ">>", "||", "&&", ":=",
                ] {
                    if sql[start..].starts_with(operator) {
                        if matches!(operator, "||" | "&&" | ":=") {
                            return Err("use OR, AND or explicit assignment".into());
                        }
                        index = start + operator.len();
                        break;
                    }
                }
            }
        }
        if !dump && tokens.last() == Some(&";") {
            return Err("one statement per call".into());
        }
        if tokens.len() >= 1 << 20 {
            return Err("split statement: over one million tokens".into());
        }
        tokens.push(&sql[start..index]);
    }
    if !dump && tokens.last() == Some(&";") {
        tokens.pop();
    }
    if tokens.is_empty() || depth != 0 {
        return Err("provide one balanced statement".into());
    }
    Ok(tokens)
}

pub(super) fn close(tokens: &[&str], start: usize) -> ResultOf<usize> {
    if !at(tokens, start, &["("]) {
        return Err("expected parenthesized list".into());
    }
    let mut depth = 0;
    for (position, token) in tokens.iter().enumerate().skip(start) {
        match *token {
            "(" => depth += 1,
            ")" => {
                depth -= 1;
                if depth == 0 {
                    return Ok(position);
                }
            }
            _ => {}
        }
    }
    Err("unclosed list".into())
}

pub(super) fn parts<'a>(tokens: &'a [&'a str]) -> ResultOf<Vec<&'a [&'a str]>> {
    let mut items = Vec::new();
    let mut start = 0;
    let mut position = 0;
    while position < tokens.len() {
        match tokens[position] {
            "(" => position = close(tokens, position)?,
            "," => {
                items.push(&tokens[start..position]);
                start = position + 1;
            }
            _ => {}
        }
        position += 1;
    }
    items.push(&tokens[start..]);
    if items.iter().any(|item| item.is_empty()) {
        return Err("empty list item".into());
    }
    Ok(items)
}

pub(super) fn identifier(token: &str) -> ResultOf<&str> {
    let name = token
        .strip_prefix(char::from(96))
        .and_then(|s| s.strip_suffix(char::from(96)))
        .unwrap_or(token);
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("use a simple identifier".into());
    }
    Ok(name)
}

// A resource's own tables. SQLite keeps some beside them.
const TABLES: &str =
    "main.sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'";

// `value` some units later, or earlier. None for a unit there is not.
fn moved(value: &str, earlier: bool, count: &str, unit: &str) -> Option<String> {
    let (times, unit) = match unit {
        "week" => (" * 7", "day"),
        "quarter" => (" * 3", "month"),
        "second" | "minute" | "hour" | "day" | "month" | "year" => ("", unit),
        _ => return None,
    };
    let sign = if earlier { "-" } else { "" };
    let floor = if matches!(unit, "month" | "year") {
        ", 'floor'"
    } else {
        ""
    };
    Some(format!(
        "datetime({value}, ({sign}({count}){times}) || ' {unit}'{floor})"
    ))
}

fn expression(tokens: &[&str], mut upsert: bool) -> ResultOf<String> {
    let mut output = Vec::new();
    let mut position = 0;
    while position < tokens.len() {
        let word = tokens[position].to_ascii_uppercase();
        if at(tokens, position, &["ON", "DUPLICATE", "KEY", "UPDATE"]) {
            output.push("ON CONFLICT DO UPDATE SET".to_string());
            upsert = true;
            position += 4;
            continue;
        }
        // `value + INTERVAL n unit` and `- INTERVAL`, as DATE_ADD and DATE_SUB,
        // on a value of one word: a column, a text or NOW().
        if (word == "+" || word == "-") && at(tokens, position + 1, &["INTERVAL"]) {
            let operand = output.pop().ok_or("use DATE_SUB(value, INTERVAL n unit)")?;
            // The value stands alone: no `a + b` whose sum MySQL would move.
            let alone = output.last().is_none_or(|before| {
                matches!(
                    before.as_str(),
                    "(" | "," | "=" | "<" | ">" | "<=" | ">=" | "!=" | "<>"
                ) || [
                    "SELECT", "WHERE", "AND", "OR", "NOT", "WHEN", "THEN", "ELSE", "SET", "ON",
                    "HAVING", "BETWEEN",
                ]
                .iter()
                .any(|w| before.eq_ignore_ascii_case(w))
            });
            let simple = alone
                && (operand.eq_ignore_ascii_case("CURRENT_TIMESTAMP")
                    || operand.eq_ignore_ascii_case("CURRENT_DATE")
                    || operand.starts_with('\'')
                    || identifier(&operand).is_ok());
            let (Some(count), Some(unit)) = (tokens.get(position + 2), tokens.get(position + 3))
            else {
                return Err("use DATE_SUB(value, INTERVAL n unit)".into());
            };
            let unit = unit.to_ascii_lowercase();
            let unit = unit.strip_suffix('s').unwrap_or(&unit);
            if !simple || !(count.bytes().all(|b| b.is_ascii_digit()) || *count == "?") {
                return Err("use DATE_SUB(value, INTERVAL n unit)".into());
            }
            output.push(
                moved(&operand, word == "-", count, unit)
                    .ok_or("use DATE_SUB(value, INTERVAL n unit)")?,
            );
            position += 4;
            continue;
        }
        if position == 0 && at(tokens, 0, &["INSERT", "IGNORE", "INTO"]) {
            output.push("INSERT OR IGNORE INTO".into());
            position += 3;
            continue;
        }
        // A table can have such a name too: INSERT INTO field (...).
        if at(tokens, position + 1, &["("])
            && functions::known(&word)
            && !(position > 0
                && ["INTO", "REFERENCES", "."]
                    .iter()
                    .any(|before| tokens[position - 1].eq_ignore_ascii_case(before)))
        {
            let end = close(tokens, position + 1)?;
            let body = &tokens[position + 2..end];
            let values = if body.is_empty() {
                Vec::new()
            } else {
                expressions(body, upsert)?
            };
            output.push(functions::call(&word, &values));
            position = end + 1;
            continue;
        }
        if at(tokens, position + 1, &["("])
            && (matches!(
                word.as_str(),
                "CURDATE"
                    | "CURRENT_DATE"
                    | "UTC_DATE"
                    | "CURTIME"
                    | "CURRENT_TIME"
                    | "UTC_TIME"
                    | "SYSDATE"
                    | "UTC_TIMESTAMP"
                    | "LOCALTIME"
                    | "LOCALTIMESTAMP"
                    | "LAST_INSERT_ID"
                    | "JSON_UNQUOTE"
                    | "NOW"
                    | "CURRENT_TIMESTAMP"
                    | "UNIX_TIMESTAMP"
                    | "DATE_ADD"
                    | "DATE_SUB"
                    | "RAND"
                    | "CONCAT"
                    | "GROUP_CONCAT"
                    | "CAST"
                    | "IF"
            ) || (upsert && word == "VALUES"))
        {
            let end = close(tokens, position + 1)?;
            let body = &tokens[position + 2..end];
            let replacement = match word.as_str() {
                "LAST_INSERT_ID" => return Err("use MySQL.insert for the inserted id".into()),
                "CURDATE" | "CURRENT_DATE" | "UTC_DATE" if body.is_empty() => "CURRENT_DATE".into(),
                "CURTIME" | "CURRENT_TIME" | "UTC_TIME" if body.is_empty() => "CURRENT_TIME".into(),
                "JSON_UNQUOTE" => {
                    if parts(body)?.len() != 1 {
                        return Err("JSON_UNQUOTE needs one value".into());
                    }
                    // json_extract already removes the JSON quotes on a text scalar.
                    let arg = expression(body, upsert)?;
                    if at(body, 0, &["JSON_EXTRACT", "("]) && close(body, 1)? + 1 == body.len() {
                        format!("CAST(({arg}) AS TEXT)")
                    } else {
                        format!(
                            "(SELECT CASE WHEN json_valid(v) THEN CASE WHEN json_type(v)='text' THEN json_extract(v,'$') ELSE CAST(v AS TEXT) END ELSE CAST(v AS TEXT) END FROM (SELECT ({arg}) AS v))"
                        )
                    }
                }
                "NOW" | "CURRENT_TIMESTAMP" | "SYSDATE" | "UTC_TIMESTAMP" | "LOCALTIME"
                | "LOCALTIMESTAMP"
                    if body.is_empty() =>
                {
                    "CURRENT_TIMESTAMP".into()
                }
                "UNIX_TIMESTAMP" => format!("unixepoch({})", expression(body, upsert)?),
                "RAND" if body.is_empty() => {
                    "((random() & 9007199254740991) / 9007199254740992.0)".into()
                }
                "IF" => format!("iif({})", expression(body, upsert)?),
                "VALUES" if body.len() == 1 => format!("excluded.{}", body[0]),
                "CONCAT" => concat(body, upsert)?,
                "GROUP_CONCAT" => group_concat(body, upsert)?,
                "CAST" => match body {
                    [value @ .., word, kind] | [value @ .., word, kind, _]
                        if word.eq_ignore_ascii_case("AS")
                            && ["SIGNED", "UNSIGNED"]
                                .iter()
                                .any(|name| kind.eq_ignore_ascii_case(name)) =>
                    {
                        functions::call("SIGNED", &[expression(value, upsert)?])
                    }
                    _ => format!("CAST({})", expression(body, upsert)?),
                },
                "DATE_ADD" | "DATE_SUB" => {
                    let args = parts(body)?;
                    let [value, [interval, count @ .., unit]] = args[..] else {
                        return Err("use datetime(value, modifier)".into());
                    };
                    if !interval.eq_ignore_ascii_case("INTERVAL") || count.is_empty() {
                        return Err("use datetime(value, modifier)".into());
                    }
                    moved(
                        &expression(value, upsert)?,
                        word == "DATE_SUB",
                        &expression(count, upsert)?,
                        &unit.to_ascii_lowercase(),
                    )
                    .ok_or("use a supported datetime modifier")?
                }
                _ => return Err("use SQLite timestamp or random functions".into()),
            };
            output.push(replacement);
            position = end + 1;
        } else if at(tokens, position + 1, &["("])
            && super::dates::known(&word)
            // A table can have such a name too: INSERT INTO day (...).
            && !(position > 0
                && ["INTO", "REFERENCES", "."]
                    .iter()
                    .any(|before| tokens[position - 1].eq_ignore_ascii_case(before)))
        {
            let end = close(tokens, position + 1)?;
            let values = parts(&tokens[position + 2..end])?
                .into_iter()
                .map(|item| expression(item, upsert))
                .collect::<ResultOf<Vec<_>>>()?;
            output.push(super::dates::call(&word, &values)?);
            position = end + 1;
        } else {
            output.push(tokens[position].to_string());
            position += 1;
        }
    }
    Ok(output.join(" "))
}

// Each value of a list.
fn expressions(tokens: &[&str], upsert: bool) -> ResultOf<Vec<String>> {
    parts(tokens)?
        .into_iter()
        .map(|item| expression(item, upsert))
        .collect()
}

fn concat(tokens: &[&str], upsert: bool) -> ResultOf<String> {
    // SQLite concat() skips NULL, MySQL propagates it.
    let args = expressions(tokens, upsert)?;
    Ok(format!("(CAST(({}) AS TEXT))", args.join(") || (")))
}

// GROUP_CONCAT([DISTINCT] value, ... [ORDER BY ...] [SEPARATOR 'text']): several
// values are one text, where SQLite takes the second as the separator.
fn group_concat(tokens: &[&str], upsert: bool) -> ResultOf<String> {
    let distinct = at(tokens, 0, &["DISTINCT"]);
    let end = find(tokens, &["SEPARATOR"])?.unwrap_or(tokens.len());
    let separator = match &tokens[end..] {
        [] => "','",
        [_, text] if text.starts_with('\'') => *text,
        _ => return Err("use GROUP_CONCAT(value SEPARATOR 'text')".into()),
    };
    let order = find(&tokens[..end], &["ORDER", "BY"])?.unwrap_or(end);
    let values = &tokens[usize::from(distinct)..order];
    let value = match parts(values)?.len() {
        1 => expression(values, upsert)?,
        _ => concat(values, upsert)?,
    };
    let order = expression(&tokens[order..end], upsert)?;
    if !distinct {
        return Ok(format!("group_concat({value}, {separator} {order})"));
    }
    if separator != "','" {
        return Err("GROUP_CONCAT(DISTINCT value) joins with a comma only".into());
    }
    Ok(format!("group_concat(DISTINCT {value} {order})"))
}

fn column(tokens: &[&str], meta: &mut Extras) -> ResultOf<String> {
    let name = tokens[0];
    let kind = tokens
        .get(1)
        .ok_or("give the column a type")?
        .to_ascii_uppercase();
    let mut position = 2;
    let options = if at(tokens, position, &["("]) {
        let end = close(tokens, position)?;
        let options = &tokens[position + 1..end];
        position = end + 1;
        options
    } else {
        &tokens[0..0]
    };
    let mut definition = match kind.as_str() {
        "TINYINT" if options == ["1"] => "TINYINT(1)".into(),
        "DATETIME" | "TIMESTAMP" => format!("{kind} TEXT"),
        "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "MEDIUMINT" | "TINYINT" => {
            "INTEGER".to_string()
        }
        "VARCHAR" | "CHAR" | "TEXT" | "LONGTEXT" | "MEDIUMTEXT" | "TINYTEXT" | "DATE" | "JSON" => {
            "TEXT COLLATE NOCASE".into()
        }
        "ENUM" => {
            if !parts(options)?
                .iter()
                .all(|item| item.len() == 1 && item[0].starts_with('\''))
            {
                return Err("use ENUM with literal choices".into());
            }
            format!(
                "TEXT COLLATE NOCASE CHECK ({name} IN ({}))",
                options.join(" ")
            )
        }
        "DECIMAL" | "NUMERIC" => "NUMERIC".into(),
        "FLOAT" | "DOUBLE" | "REAL" => "REAL".into(),
        "BOOL" | "BOOLEAN" => "BOOLEAN".into(),
        _ => return Err("use INTEGER, TEXT, REAL or NUMERIC".into()),
    };
    if kind != "ENUM"
        && options
            .iter()
            .any(|word| *word != "," && word.parse::<u32>().is_err())
    {
        return Err("use a numeric column width".into());
    }
    let mut extra = Vec::new();
    let mut automatic = false;
    let mut primary = false;
    while position < tokens.len() {
        let word = tokens[position].to_ascii_uppercase();
        match word.as_str() {
            "UNSIGNED"
                if matches!(
                    definition.as_str(),
                    "INTEGER" | "NUMERIC" | "REAL" | "TINYINT(1)" | "BOOLEAN"
                ) =>
            {
                definition.push_str(&format!(" CHECK ({name} >= 0)"))
            }
            "AUTO_INCREMENT" => automatic = true,
            "PRIMARY" if at(tokens, position, &["PRIMARY", "KEY"]) => {
                primary = true;
                position += 1;
            }
            "COMMENT"
                if tokens
                    .get(position + 1)
                    .is_some_and(|s| s.starts_with('\'')) =>
            {
                position += 1
            }
            "COLLATE" | "CHARSET" | "CHARACTER" => {
                if word == "CHARACTER" && at(tokens, position + 1, &["SET"]) {
                    position += 1;
                }
                if at(tokens, position + 1, &["="]) {
                    position += 1;
                }
                let option = tokens
                    .get(position + 1)
                    .ok_or("missing collation")?
                    .trim_matches(char::from(39))
                    .to_ascii_lowercase();
                if option == "binary" || option.ends_with("_bin") {
                    definition = definition.replace("COLLATE NOCASE", "COLLATE BINARY");
                } else if option != "nocase"
                    && !option.ends_with("_ci")
                    && !matches!(option.as_str(), "utf8" | "utf8mb3" | "utf8mb4" | "latin1")
                {
                    return Err("use a supported UTF-8 collation".into());
                }
                position += 1;
            }
            "ON" if at(tokens, position, &["ON", "UPDATE"]) => {
                if !at(tokens, position + 2, &["CURRENT_TIMESTAMP"]) {
                    return Err("set updated time in UPDATE explicitly".into());
                }
                position += 2;
                if at(tokens, position + 1, &["("]) {
                    if !at(tokens, position + 1, &["(", ")"]) {
                        return Err("use CURRENT_TIMESTAMP without precision".into());
                    }
                    position += 2;
                }
                meta.notice = true;
            }
            "(" => {
                let end = close(tokens, position)?;
                extra.extend_from_slice(&tokens[position..=end]);
                position = end;
            }
            _ => extra.push(tokens[position]),
        }
        position += 1;
    }
    if automatic && !(primary && definition.starts_with("INTEGER")) {
        return Err("use a single INTEGER PRIMARY KEY for AUTO_INCREMENT".into());
    }
    if !automatic && definition.starts_with("INTEGER") {
        // Spelled INTEGER, a key with no value would get a number of its own,
        // and the row would be somebody else's. Only a counter may do that.
        definition.replace_range(.."INTEGER".len(), "INT");
    }
    let key = if automatic {
        " PRIMARY KEY AUTOINCREMENT"
    } else if primary {
        // MySQL's keys are never empty, SQLite's may be.
        " PRIMARY KEY NOT NULL"
    } else {
        ""
    };
    Ok(format!(
        "{name} {definition}{key} {}",
        expression(&extra, false)?
    ))
}

pub(super) fn index_name(table: &str, key: &str) -> ResultOf<String> {
    let table = identifier(table)?;
    let key = identifier(key)?;
    Ok(format!("mysql_{}_{}_{}", table.len(), table, key))
}

/// MySQL's name for a key without one: its first column's, with `_2`, `_3` and
/// so on after it when another key has that name.
pub(super) fn key_name(
    column: &str,
    mut taken: impl FnMut(&str) -> ResultOf<bool>,
) -> ResultOf<String> {
    if !column.eq_ignore_ascii_case("PRIMARY") && !taken(column)? {
        return Ok(column.to_owned());
    }
    // MySQL takes 64 keys in a table.
    for n in 2..=64 {
        let name = format!("{column}_{n}");
        if !taken(&name)? {
            return Ok(name);
        }
    }
    Err("too many keys on one column".into())
}

/// A key beside the primary one.
struct Key<'a> {
    unique: bool,
    /// IF NOT EXISTS, which MariaDB takes here.
    conditional: bool,
    name: Option<&'a str>,
    columns: &'a [&'a str],
}

impl Key<'_> {
    fn first_column(&self) -> ResultOf<&str> {
        identifier(self.columns.first().ok_or("name the indexed column")?)
    }

    fn sql(&self, table: &str, name: &str, conditional: bool) -> ResultOf<String> {
        Ok(format!(
            "CREATE {}INDEX {}{} ON {table} ({})",
            if self.unique { "UNIQUE " } else { "" },
            if conditional { "IF NOT EXISTS " } else { "" },
            index_name(table, name)?,
            indexed(self.columns, self.unique)?
        ))
    }
}

/// Takes UNIQUE out of a column's definition: MySQL keeps it as a key of its
/// own, with a name to drop it by.
fn take_unique(definition: &mut Vec<&str>) -> bool {
    // The first word is the column's name.
    let Some(start) =
        (1..definition.len()).find(|&word| definition[word].eq_ignore_ascii_case("UNIQUE"))
    else {
        return false;
    };
    let end = start + 1 + usize::from(at(definition, start + 1, &["KEY"]));
    definition.drain(start..end);
    true
}

// Past an index's type and comment, which change nothing here.
fn index_options(tokens: &[&str], mut position: usize) -> usize {
    while at(tokens, position, &["USING", "BTREE"])
        || at(tokens, position, &["USING", "HASH"])
        || (at(tokens, position, &["COMMENT"])
            && tokens
                .get(position + 1)
                .is_some_and(|t| t.starts_with('\'')))
    {
        position += 2;
    }
    position
}

/// `[CONSTRAINT [name]] UNIQUE [KEY | INDEX]`, `KEY` or `INDEX`, and then
/// `[IF NOT EXISTS] [name] [options] (columns) [options]`, in CREATE TABLE and
/// after ALTER TABLE's ADD. None for a column or another constraint.
fn second_key<'a>(field: &'a [&'a str]) -> ResultOf<Option<Key<'a>>> {
    let (mut position, mut name) = (0, None);
    if at(field, 0, &["CONSTRAINT"]) {
        position = 1;
        if !at(field, 1, &["UNIQUE"]) {
            name = field.get(1).copied();
            position = 2;
        }
        if !at(field, position, &["UNIQUE"]) {
            return Ok(None);
        }
    }
    let unique = at(field, position, &["UNIQUE"]);
    position += usize::from(unique);
    if at(field, position, &["KEY"]) || at(field, position, &["INDEX"]) {
        position += 1;
    } else if !unique {
        return Ok(None);
    }
    let conditional = at(field, position, &["IF", "NOT", "EXISTS"]);
    if conditional {
        position += 3;
    }
    if !at(field, position, &["("]) && !at(field, position, &["USING"]) {
        name = Some(*field.get(position).ok_or("name the index")?);
        position += 1;
    }
    let start = index_options(field, position);
    let end = close(field, start)?;
    if index_options(field, end + 1) != field.len() {
        return Err("use a plain index".into());
    }
    Ok(Some(Key {
        unique,
        conditional,
        name,
        columns: &field[start + 1..end],
    }))
}

fn create(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    let conditional = at(tokens, 2, &["IF", "NOT", "EXISTS"]);
    let position = if conditional { 5 } else { 2 };
    let table = *tokens.get(position).ok_or("missing table")?;
    let end = close(tokens, position + 1)?;
    let fields = parts(&tokens[position + 2..end])?;
    let auto: Vec<_> = fields
        .iter()
        .filter(|item| {
            item.iter()
                .any(|w| w.eq_ignore_ascii_case("AUTO_INCREMENT"))
        })
        .map(|item| item[0])
        .collect();
    if auto.len() > 1 {
        return Err("only one AUTO_INCREMENT allowed".into());
    }
    let mut definitions = Vec::new();
    let mut indexes = Vec::new();
    // Bound expansion while building the list, before the transaction-wide limit.
    let mut remaining = 1usize << 20;
    let mut merged = false;
    let mut names = std::collections::HashSet::new();
    let mut index = |key: Key| -> ResultOf<()> {
        let name = match key.name {
            Some(name) => identifier(name)?.to_owned(),
            None => key_name(key.first_column()?, |name| {
                Ok(names.contains(&name.to_ascii_lowercase()))
            })?,
        };
        let generated = key.sql(table, &name, conditional || key.conditional)?;
        names.insert(name.to_ascii_lowercase());
        remaining = remaining
            .checked_sub(generated.len())
            .ok_or("split indexes into smaller calls")?;
        indexes.push(generated);
        Ok(())
    };
    for field in fields {
        if at(field, 0, &["FULLTEXT"]) {
            return Err("full text index isn't there, leave the line out".into());
        }
        let field = if at(field, 0, &["PRIMARY", "KEY"])
            && field.len() >= 5
            && at(field, field.len() - 2, &["USING", "BTREE"])
        {
            &field[..field.len() - 2]
        } else {
            field
        };
        if at(field, 0, &["PRIMARY", "KEY"]) && !auto.is_empty() {
            let last = close(field, 2)?;
            if merged || last + 1 != field.len() {
                return Err("use one plain primary key".into());
            }
            merged = true;
            let counter = identifier(auto[0])?;
            let columns = parts(&field[3..last])?;
            if columns.len() != 1 || !identifier(columns[0][0])?.eq_ignore_ascii_case(counter) {
                // A key of its own next to a counting column, like QBCore's players.
                // Only SQLite's primary key can count, so the counter gets that place
                // and the declared key stays what it means: unique and never empty.
                definitions.push(format!("UNIQUE ({})", indexed(&field[3..last], true)?));
                for item in columns {
                    if !identifier(item[0])?.eq_ignore_ascii_case(counter) {
                        definitions.push(format!("CHECK ({} IS NOT NULL)", item[0]));
                    }
                }
            }
            continue;
        }
        if let Some(key) = second_key(field)? {
            index(key)?;
        } else if ["PRIMARY", "FOREIGN", "CONSTRAINT", "CHECK"]
            .iter()
            .any(|word| at(field, 0, &[word]))
        {
            definitions.push(expression(field, false)?);
            let named = if at(field, 0, &["CONSTRAINT"]) { 2 } else { 0 };
            if at(field, named, &["PRIMARY", "KEY"]) {
                let last = close(field, named + 2)?;
                for item in parts(&field[named + 3..last])? {
                    definitions.push(format!("CHECK ({} IS NOT NULL)", item[0]));
                }
            }
        } else {
            let mut body = field.to_vec();
            if auto.first() == Some(&field[0])
                && !field.windows(2).any(|w| at(w, 0, &["PRIMARY", "KEY"]))
            {
                if !tokens.windows(2).any(|w| at(w, 0, &["PRIMARY", "KEY"])) {
                    return Err("declare the AUTO_INCREMENT field PRIMARY KEY".into());
                }
                body.extend(["PRIMARY", "KEY"]);
            }
            let unique = take_unique(&mut body);
            definitions.push(column(&body, meta)?);
            if unique {
                index(Key {
                    unique,
                    conditional,
                    name: None,
                    columns: &field[..1],
                })?;
            }
        }
    }
    let mut cursor = end + 1;
    while cursor < tokens.len() {
        if at(tokens, cursor, &["DEFAULT"]) {
            cursor += 1;
        }
        let option = tokens
            .get(cursor)
            .ok_or("incomplete table option")?
            .to_ascii_uppercase();
        cursor += 1;
        if option == "CHARACTER" && at(tokens, cursor, &["SET"]) {
            cursor += 1;
        }
        if at(tokens, cursor, &["="]) {
            cursor += 1;
        }
        let value = tokens
            .get(cursor)
            .ok_or("incomplete table option")?
            .to_ascii_lowercase();
        let value = value
            .strip_prefix(char::from(39))
            .and_then(|inner| inner.strip_suffix(char::from(39)))
            .unwrap_or(&value);
        match option.as_str() {
            "ROW_FORMAT"
                if matches!(
                    value,
                    "default" | "dynamic" | "compact" | "fixed" | "redundant" | "compressed"
                ) =>
            {
                ()
            }
            "AUTO_INCREMENT" => {
                let n = value
                    .parse::<i64>()
                    .map_err(|_| "invalid AUTO_INCREMENT start")?;
                if n < 1 || meta.seed.is_some() {
                    return Err("give one positive start for an AUTO_INCREMENT column".into());
                }
                // MySQL also takes it for a table that counts nothing, where it means nothing.
                if !auto.is_empty() {
                    meta.seed = Some((identifier(table)?.to_owned(), n));
                }
            }
            "ENGINE" if matches!(value, "innodb" | "myisam") => (),
            "CHARSET" | "CHARACTER"
                if matches!(value, "utf8" | "utf8mb3" | "utf8mb4" | "latin1") => {}
            "COLLATE" if value.ends_with("_ci") => (),
            "COMMENT" if tokens[cursor].starts_with('\'') => (),
            _ => return Err("remove unsupported table options".into()),
        }
        cursor += 1;
    }
    let table_sql = format!(
        "{} ({})",
        tokens[..=position].join(" "),
        definitions.join(", ")
    );
    indexes.insert(0, table_sql);
    Ok(indexes)
}

pub(super) fn conditional_table(sql: &str) -> ResultOf<Option<&str>> {
    let tokens = lex(sql)?;
    if at(&tokens, 0, &["CREATE", "TABLE", "IF", "NOT", "EXISTS"]) {
        return Ok(Some(identifier(*tokens.get(5).ok_or("missing table")?)?));
    }
    Ok(None)
}
fn indexed(tokens: &[&str], unique: bool) -> ResultOf<String> {
    let mut result = Vec::new();
    for item in parts(tokens)? {
        identifier(item[0])?;
        let mut offset = 1;
        if at(item, 1, &["("]) {
            if unique {
                return Err("remove prefix lengths from UNIQUE indexes".into());
            }
            if !at(item, 3, &[")"]) || item[2].parse::<u32>().unwrap_or(0) == 0 {
                return Err("use a positive index prefix".into());
            }
            offset = 4;
        }
        let direction = &item[offset..];
        if !direction.is_empty()
            && !(direction.len() == 1
                && (at(direction, 0, &["ASC"]) || at(direction, 0, &["DESC"])))
        {
            return Err("use plain indexed columns".into());
        }
        let mut name = item[0].to_string();
        if let Some(order) = direction.first() {
            name.push(' ');
            name.push_str(order);
        }
        result.push(name);
    }
    Ok(result.join(", "))
}

fn alter(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    let table = *tokens.get(2).ok_or("missing ALTER table")?;
    let name = identifier(table)?;
    let mut changes = parts(&tokens[3..])?;
    if changes.len() > 64 || name.len() > 255 {
        return Err("split ALTER TABLE into smaller calls".into());
    }
    // MySQL drops a table's indexes before it adds any, in whatever order they
    // are written.
    let drops_index =
        |change: &[&str]| at(change, 0, &["DROP", "INDEX"]) || at(change, 0, &["DROP", "KEY"]);
    let changes_column = |change: &[&str]| at(change, 0, &["MODIFY"]) || at(change, 0, &["CHANGE"]);
    // Changed columns go in one rewrite: after the columns it can be placed
    // behind, and before the keys that can be on a new name.
    changes.sort_by_key(|change| {
        let adds_key = at(change, 0, &["ADD"])
            && ["KEY", "INDEX", "UNIQUE", "CONSTRAINT"]
                .iter()
                .any(|word| at(change, 1, &[word]));
        match () {
            _ if drops_index(change) => 0,
            _ if changes_column(change) => 2,
            _ if adds_key => 3,
            _ => 1,
        }
    });
    meta.table = name.to_owned();
    let mut output = Vec::new();
    let add_index = |key: Key, output: &mut Vec<String>, meta: &mut Extras| -> ResultOf<()> {
        let column = key.first_column()?;
        if key.name.is_none() && !key.conditional {
            // Its name depends on the keys the table has when it is added.
            meta.unnamed
                .push((output.len(), name.to_owned(), column.to_owned()));
        }
        output.push(key.sql(table, key.name.unwrap_or(column), key.conditional)?);
        meta.add.push(None);
        Ok(())
    };
    for change in &changes {
        let mut guard = None;
        let mut unique = None;
        let body = if at(change, 0, &["ADD"]) {
            if let Some(key) = second_key(&change[1..])? {
                add_index(key, &mut output, meta)?;
                continue;
            }
            if at(change, 1, &["FULLTEXT"]) {
                return Err("full text index isn't there, leave the line out".into());
            }
            if ["PRIMARY", "FOREIGN", "CONSTRAINT", "CHECK"]
                .iter()
                .any(|word| at(change, 1, &[word]))
            {
                return Err(
                    "put PRIMARY KEY, FOREIGN KEY and CHECK in CREATE TABLE, they can't be added later"
                        .into(),
                );
            }
            let mut start = 1 + usize::from(at(change, 1, &["COLUMN"]));
            let conditional = at(change, start, &["IF", "NOT", "EXISTS"]);
            if conditional {
                start += 3;
            }
            let field = *change.get(start).ok_or("name the added column")?;
            let field_name = identifier(field)?;
            if conditional {
                guard = Some((name.into(), field_name.into()));
            }
            // `AFTER col` or `FIRST` only places the column: SQLite adds it
            // last, and the MySQL names read columns by name.
            let mut definition = placed(&change[start..]).0.to_vec();
            unique = take_unique(&mut definition).then(|| Key {
                unique: true,
                conditional,
                name: None,
                columns: &change[start..=start],
            });
            format!("ADD COLUMN {}", column(&definition, meta)?)
        } else if at(change, 0, &["AUTO_INCREMENT"]) {
            let &[number] = &change[1 + usize::from(at(change, 1, &["="]))..] else {
                return Err("use AUTO_INCREMENT = number".into());
            };
            let next: i64 = number.parse().map_err(|_| "invalid AUTO_INCREMENT start")?;
            // MySQL takes a 0, too. No number goes below the rows there are.
            meta.seed = Some((name.to_owned(), next.max(1)));
            continue;
        } else if drops_index(change) {
            output.push(drop_index(table, &change[2..])?);
            meta.add.push(None);
            continue;
        } else if at(change, 0, &["DROP", "COLUMN"])
            || at(change, 0, &["RENAME", "COLUMN"])
            || (changes.len() == 1 && at(change, 0, &["RENAME", "TO"]))
        {
            if at(change, 1, &["TO"])
                && let Some(Ok(new)) = change.get(2).map(|new| identifier(new))
            {
                meta.renamed = Some((name.to_owned(), new.to_owned()));
            }
            change.join(" ")
        } else if at(change, 0, &["DROP"]) && change.len() == 2 {
            identifier(change[1])?;
            format!("DROP COLUMN {}", change[1])
        } else if changes_column(change) {
            let unique = change_column(change, meta)?;
            if meta.changes.len() == 1 {
                meta.change_at = output.len();
            }
            if let Some(key) = unique {
                add_index(key, &mut output, meta)?;
            }
            continue;
        } else {
            return Err("use ADD, DROP, RENAME, MODIFY or CHANGE COLUMN".into());
        };
        meta.add.push(guard);
        output.push(format!("ALTER TABLE {table} {body}"));
        if let Some(key) = unique {
            add_index(key, &mut output, meta)?;
        }
    }
    Ok(output)
}

// A column's definition without `FIRST` or `AFTER col` at its end.
fn placed<'a, 'b>(definition: &'b [&'a str]) -> (&'b [&'a str], Option<(bool, &'a str)>) {
    match definition {
        [rest @ .., after, column] if after.eq_ignore_ascii_case("AFTER") => {
            (rest, Some((false, *column)))
        }
        [rest @ .., first] if first.eq_ignore_ascii_case("FIRST") => (rest, Some((true, ""))),
        _ => (definition, None),
    }
}

// `MODIFY [COLUMN] [IF EXISTS] name definition [FIRST | AFTER column]`, and
// CHANGE with the old name first. Gives the key that UNIQUE in it adds.
fn change_column<'a>(change: &'a [&'a str], meta: &mut Extras) -> ResultOf<Option<Key<'a>>> {
    use super::rebuild::{Change, Kind, Place};
    let renames = at(change, 0, &["CHANGE"]);
    let mut start = 1 + usize::from(at(change, 1, &["COLUMN"]));
    let conditional = at(change, start, &["IF", "EXISTS"]);
    if conditional {
        start += 2;
    }
    let old = identifier(change.get(start).ok_or("name the changed column")?)?;
    start += usize::from(renames);
    let (field, place) = placed(change.get(start..).unwrap_or_default());
    let name = identifier(field.first().ok_or("name the changed column")?)?;
    let mut definition = field.to_vec();
    let unique = take_unique(&mut definition).then(|| Key {
        unique: true,
        conditional: false,
        name: None,
        columns: &change[start..=start],
    });
    let counts = definition
        .iter()
        .any(|word| word.eq_ignore_ascii_case("AUTO_INCREMENT"));
    let primary = definition
        .windows(2)
        .any(|words| at(words, 0, &["PRIMARY", "KEY"]));
    if counts && !primary {
        // It counts when the table's own key is this column, which only the
        // table can tell.
        definition.extend(["PRIMARY", "KEY"]);
    }
    let place = match place {
        Some((true, _)) => Some(Place::First),
        Some((false, column)) => Some(Place::After(identifier(column)?.to_owned())),
        None => None,
    };
    let kind = Kind::of(&definition);
    let definition = self::column(&definition, meta)?;
    meta.changes.push(Change {
        column: old.to_owned(),
        name: name.to_owned(),
        conditional,
        place,
        kind,
        definition,
        primary,
        counts,
    });
    Ok(unique)
}

// `[IF EXISTS] name`, of a table's index.
fn drop_index(table: &str, key: &[&str]) -> ResultOf<String> {
    let conditional = at(key, 0, &["IF", "EXISTS"]);
    let &[name] = &key[if conditional { 2 } else { 0 }..] else {
        return Err("use DROP INDEX name".into());
    };
    Ok(format!(
        "DROP INDEX {}{}",
        if conditional { "IF EXISTS " } else { "" },
        index_name(table, name)?
    ))
}

// Find only top-level keywords; nested SELECTs may have their own clauses.
fn find(tokens: &[&str], words: &[&str]) -> ResultOf<Option<usize>> {
    let mut i = 0;
    while i < tokens.len() {
        if at(tokens, i, words) {
            return Ok(Some(i));
        }
        if tokens[i] == "(" {
            i = close(tokens, i)?;
        }
        i += 1;
    }
    Ok(None)
}

fn insert_set(tokens: &[&str], table: usize) -> ResultOf<Vec<String>> {
    identifier(tokens[table])?;
    let end = find(tokens, &["ON", "DUPLICATE", "KEY", "UPDATE"])?.unwrap_or(tokens.len());
    if end <= table + 2 {
        return Err("use INSERT SET column=value".into());
    }
    let mut fields = Vec::new();
    let mut values = Vec::new();
    for pair in parts(&tokens[table + 2..end])? {
        if pair.len() < 3 || pair[1] != "=" {
            return Err("use INSERT SET column=value".into());
        }
        identifier(pair[0])?;
        fields.push(pair[0]);
        values.push(expression(&pair[2..], false)?);
    }
    Ok(vec![format!(
        "{} ({}) VALUES ({}) {}",
        expression(&tokens[..=table], false)?,
        fields.join(", "),
        values.join(", "),
        expression(&tokens[end..], false)?
    )])
}

// A table of a FROM, and what the statement calls it.
struct Named<'a> {
    table: &'a str,
    name: &'a str,
    alias: Option<&'a str>,
}

// The tables between commas and JOINs. None for anything this does not read,
// like a subquery, which stays as it was written.
fn named_tables<'a>(tokens: &[&'a str]) -> ResultOf<Option<Vec<Named<'a>>>> {
    const AFTER: &[&str] = &[
        "ON",
        "USING",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "FULL",
        "OUTER",
        "CROSS",
        "NATURAL",
        "WHERE",
        "ORDER",
        "LIMIT",
        "SET",
        "RETURNING",
        "INDEXED",
        "NOT",
    ];
    let mut tables = Vec::new();
    let mut position = 0;
    loop {
        let Some(table) = tokens
            .get(position)
            .filter(|token| identifier(token).is_ok())
        else {
            return Ok(None);
        };
        position += 1 + usize::from(at(tokens, position + 1, &["AS"]));
        let alias = tokens.get(position).copied().filter(|token| {
            identifier(token).is_ok() && !AFTER.iter().any(|word| token.eq_ignore_ascii_case(word))
        });
        position += usize::from(alias.is_some());
        if at(tokens, position, &["."]) {
            return Ok(None);
        }
        tables.push(Named {
            table,
            name: identifier(alias.unwrap_or(table))?,
            alias,
        });
        // Its ON or USING, up to the next table.
        while position < tokens.len() && tokens[position] != "," && !at(tokens, position, &["JOIN"])
        {
            if tokens[position] == "(" {
                position = close(tokens, position)?;
            }
            position += 1;
        }
        if position == tokens.len() {
            return Ok(Some(tables));
        }
        position += 1;
    }
}

fn named_table<'a, 't>(tables: &'t [Named<'a>], name: &str) -> ResultOf<&'t Named<'a>> {
    let name = identifier(name)?;
    tables
        .iter()
        .find(|table| table.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("{name} is not a table of this statement"))
}

// UPDATE and DELETE as MySQL also takes them: the changed columns with their
// table's name, a short name for the table, and joins that choose the rows.
fn change(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    if at(tokens, 0, &["UPDATE"]) {
        update(tokens, meta)
    } else {
        delete(tokens, meta)
    }
}

fn update(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    let Some(set) = find(tokens, &["SET"])? else {
        return limited(tokens, meta);
    };
    let Some(tables) = named_tables(&tokens[1..set])? else {
        return limited(tokens, meta);
    };
    let mut end = tokens.len();
    for word in ["WHERE", "ORDER", "LIMIT", "RETURNING"] {
        if let Some(found) = find(&tokens[set..end], &[word])? {
            end = set + found;
        }
    }
    let fields = parts(&tokens[set + 1..end])?;
    if let [table] = &tables[..] {
        let mut plain = vec![tokens[0], table.table];
        if let Some(alias) = table.alias {
            plain.extend(["AS", alias]);
        }
        plain.push("SET");
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                plain.push(",");
            }
            if at(field, 1, &["."]) {
                named_table(&tables, field[0])?;
                plain.extend(&field[2..]);
            } else {
                plain.extend(*field);
            }
        }
        plain.extend(&tokens[end..]);
        return limited(&plain, meta);
    }

    // SQLite reads SET before the joined tables, so each mark keeps the number
    // of its value.
    let plain = tokens.iter().filter(|token| **token == "?").count();
    let named = |token: &&&str| token.len() > 1 && token.starts_with(['?', ':', '@', '$']);
    if plain > 0 && tokens.iter().any(|token| named(&token)) {
        return Err("use only ? marks, or only named ones".into());
    }
    let marks: Vec<String> = (1..=plain).map(|number| format!("?{number}")).collect();
    let mut left = marks.iter();
    let numbered: Vec<&str> = tokens
        .iter()
        .map(|token| match *token {
            "?" => left.next().map_or("?", String::as_str),
            token => token,
        })
        .collect();
    let mut target = None;
    let mut names = Vec::new();
    let mut values = Vec::new();
    for field in parts(&numbered[set + 1..end])? {
        let field = if at(field, 1, &["."]) {
            let table = named_table(&tables, field[0])?;
            if target.is_some_and(|before: &Named<'_>| !std::ptr::eq(before, table)) {
                return Err("change one table at a time".into());
            }
            target = Some(table);
            &field[2..]
        } else {
            field
        };
        if field.len() < 3 || field[1] != "=" {
            return Err("use SET table.column = value".into());
        }
        identifier(field[0])?;
        names.push(field[0]);
        values.push(expression(&field[2..], false)?);
    }
    let target = target.ok_or("write table.column in the SET of an UPDATE with a join")?;
    meta.rowid = Some(identifier(target.table)?.to_owned());
    let chosen = joined(&numbered[1..set], &numbered[end..])?;
    let assignments: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| format!("{name} = joined_rows.value_{i}"))
        .collect();
    let values: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, value)| format!("({value}) AS value_{i}"))
        .collect();
    Ok(vec![format!(
        "UPDATE {} SET {} FROM (SELECT `{}`.rowid AS row_number, {} {chosen}) AS joined_rows WHERE {}.rowid = joined_rows.row_number",
        target.table,
        assignments.join(", "),
        target.name,
        values.join(", "),
        target.table,
    )])
}

fn delete(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    if at(tokens, 1, &["FROM"]) {
        // DELETE FROM t a WHERE a.x = ...
        if let Some([alias, rest @ ..]) = tokens.get(3..)
            && identifier(alias).is_ok()
            && (rest.is_empty() || at(rest, 0, &["WHERE"]))
            && !["WHERE", "RETURNING"]
                .iter()
                .any(|word| alias.eq_ignore_ascii_case(word))
        {
            let mut plain = vec![tokens[0], tokens[1], tokens[2], "AS", *alias];
            plain.extend(rest);
            return limited(&plain, meta);
        }
        return limited(tokens, meta);
    }
    let Some(from) = find(tokens, &["FROM"])? else {
        return limited(tokens, meta);
    };
    let changed = match &tokens[1..from] {
        [name] | [name, ".", "*"] => *name,
        _ => return Err("change one table at a time".into()),
    };
    let end = find(tokens, &["WHERE"])?.unwrap_or(tokens.len());
    let Some(tables) = named_tables(&tokens[from + 1..end])? else {
        return limited(tokens, meta);
    };
    let target = named_table(&tables, changed)?;
    meta.rowid = Some(identifier(target.table)?.to_owned());
    Ok(vec![format!(
        "DELETE FROM {} WHERE rowid IN (SELECT `{}`.rowid {})",
        target.table,
        target.name,
        joined(&tokens[from + 1..end], &tokens[end..])?
    )])
}

// The FROM and WHERE that choose the rows of a change with joins.
fn joined(tables: &[&str], rest: &[&str]) -> ResultOf<String> {
    for word in ["ORDER", "LIMIT", "RETURNING"] {
        if find(rest, &[word])?.is_some() {
            return Err("LIMIT and ORDER BY need a single-table change".into());
        }
    }
    Ok(format!(
        "FROM {} {}",
        expression(tables, false)?,
        expression(rest, false)?
    ))
}

fn limited(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    let Some(limit) = find(tokens, &["LIMIT"])? else {
        return Ok(vec![expression(tokens, false)?]);
    };
    let update = at(tokens, 0, &["UPDATE"]);
    let target = if update { 1 } else { 2 };
    let start = target + 1;
    if limit < start
        || (update && !at(tokens, start, &["SET"]))
        || (!update && !at(tokens, 1, &["FROM"]))
    {
        return Err("LIMIT needs one table without aliases or joins".into());
    }
    let table = tokens[target];
    meta.rowid = Some(identifier(table)?.to_owned());
    let body = &tokens[start..limit];
    for keyword in [
        "FROM",
        "JOIN",
        "RETURNING",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "LIMIT",
    ] {
        if find(body, &[keyword])?.is_some() {
            return Err("LIMIT needs a single-table change".into());
        }
    }
    let order = find(body, &["ORDER", "BY"])?.unwrap_or(body.len());
    let split = find(body, &["WHERE"])?.unwrap_or(order);
    if split > order || (!update && split != 0) || (update && split < 4) {
        return Err("use a simple WHERE and ORDER BY before LIMIT".into());
    }
    // Preserve bind order: SET, WHERE, ORDER BY, LIMIT. A negative SQLite
    // limit means all rows, so invalid bound values must raise an error.
    let count = match &tokens[limit + 1..] {
        [arg] if arg.parse::<i64>().is_ok() => arg.to_string(),
        [arg] if *arg == "?" || arg.starts_with(['@', ':', '$']) => {
            format!(
                "(SELECT CASE WHEN typeof(n) IN ('integer','real') AND n>=0 AND n=CAST(n AS INTEGER) THEN CAST(n AS INTEGER) ELSE 'invalid limit' END FROM (SELECT {arg} AS n))"
            )
        }
        _ => return Err("use LIMIT with one nonnegative integer".into()),
    };
    Ok(vec![format!(
        "{} WHERE rowid IN (SELECT rowid FROM {table} {} LIMIT {count})",
        expression(&tokens[..start + split], false)?,
        expression(&body[split..], false)?
    )])
}

// The end of a SHOW: nothing, or LIKE 'pattern'. Gives the pattern as SQL.
fn like_pattern(tokens: &[&str]) -> Option<String> {
    match tokens {
        [] => Some(String::new()),
        [like, pattern, escape @ ..]
            if like.eq_ignore_ascii_case("LIKE")
                && pattern.starts_with('\'')
                && (escape.is_empty() || escape == ["ESCAPE '\\'"]) =>
        {
            Some(tokens[1..].join(" "))
        }
        _ => None,
    }
}

// SHOW TABLES [LIKE 'pattern'], with the column name MySQL gives it.
fn show_tables(tokens: &[&str]) -> ResultOf<Vec<String>> {
    let like = like_pattern(&tokens[2..]).ok_or("use SHOW TABLES [LIKE 'pattern']")?;
    let (name, filter) = if like.is_empty() {
        ("Tables_in_main".to_owned(), String::new())
    } else {
        let pattern = tokens[3];
        let pattern = pattern[1..pattern.len() - 1].replace("''", "'");
        (
            format!("Tables_in_main ({})", pattern.replace('"', "\"\"")),
            format!(" AND name LIKE {like}"),
        )
    };
    Ok(vec![format!(
        "SELECT name AS \"{name}\" FROM {TABLES}{filter} ORDER BY name COLLATE NOCASE"
    )])
}

// `information_schema.TABLES`, `.COLUMNS` and `.STATISTICS` become the views
// the caller puts in front of the statement (`super::information_schema`),
// and `DATABASE()` or `SCHEMA()` the name they give the database, `main`. Only
// a read takes them.
fn schema_views(tokens: &mut Vec<&str>, meta: &mut Extras) -> ResultOf<()> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let name = identifier(tokens[i]).unwrap_or("");
        if name.eq_ignore_ascii_case("information_schema")
            && at(tokens, i + 1, &["."])
            && i + 2 < tokens.len()
        {
            let table = identifier(tokens[i + 2]).unwrap_or("");
            let view = super::information_schema::view(table)
                .ok_or("information_schema has TABLES, COLUMNS and STATISTICS here")?;
            if !meta.schema.contains(&view) {
                meta.schema.push(view);
            }
            out.push(view);
            i += 3;
            continue;
        }
        if (name.eq_ignore_ascii_case("DATABASE") || name.eq_ignore_ascii_case("SCHEMA"))
            && at(tokens, i + 1, &["(", ")"])
            && !(i > 0 && at(tokens, i - 1, &["."]))
        {
            out.push("'main'");
            i += 3;
            continue;
        }
        // MySQL's NULL-safe `<=>` is SQLite's `IS`, at the same precedence.
        out.push(if tokens[i] == "<=>" { "IS" } else { tokens[i] });
        i += 1;
    }
    if !meta.schema.is_empty() && !(at(&out, 0, &["SELECT"]) || at(&out, 0, &["WITH"])) {
        return Err("information_schema is only read, in a SELECT".into());
    }
    *tokens = out;
    Ok(())
}

// SHOW INDEX FROM name [WHERE ...] (or INDEXES, KEYS): MySQL's columns of it,
// read from information_schema.STATISTICS, which the caller puts in front.
// esx_whitelist looks its key up so, by Key_name.
fn show_index(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    let usage = "use SHOW INDEX FROM name [WHERE ...]";
    if !(at(tokens, 2, &["FROM"]) || at(tokens, 2, &["IN"])) || tokens.len() < 4 {
        return Err(usage.into());
    }
    let table = identifier(tokens[3])?;
    let filter = match &tokens[4..] {
        [] => String::new(),
        [word, rest @ ..] if word.eq_ignore_ascii_case("WHERE") && !rest.is_empty() => {
            format!(" WHERE {}", rest.join(" "))
        }
        _ => return Err(usage.into()),
    };
    let view = super::information_schema::STATISTICS;
    if !meta.schema.contains(&view) {
        meta.schema.push(view);
    }
    Ok(vec![format!(
        "SELECT * FROM (SELECT TABLE_NAME AS \"Table\", NON_UNIQUE AS Non_unique, INDEX_NAME AS Key_name, \
         SEQ_IN_INDEX AS Seq_in_index, COLUMN_NAME AS Column_name, 'A' AS Collation, NULL AS Cardinality, \
         SUB_PART AS Sub_part, NULL AS Packed, NULLABLE AS \"Null\", INDEX_TYPE AS Index_type, '' AS Comment, \
         '' AS Index_comment, 'YES' AS Visible FROM {view} WHERE TABLE_NAME = '{table}' \
         ORDER BY INDEX_NAME <> 'PRIMARY', INDEX_NAME, SEQ_IN_INDEX){filter}"
    )])
}

// SHOW COLUMNS FROM name [LIKE 'pattern'], and SHOW INDEX. The caller
// reads the schema with this pragma, which the authorizer allows, and answers
// MySQL's columns.
fn show_columns(tokens: &[&str], meta: &mut Extras) -> ResultOf<Vec<String>> {
    if at(tokens, 1, &["INDEX"]) || at(tokens, 1, &["INDEXES"]) || at(tokens, 1, &["KEYS"]) {
        return show_index(tokens, meta);
    }
    let usage = "use SHOW COLUMNS FROM name [LIKE 'pattern'] or SHOW INDEX FROM name";
    if !(at(tokens, 1, &["COLUMNS"]) || at(tokens, 1, &["FIELDS"]))
        || !(at(tokens, 2, &["FROM"]) || at(tokens, 2, &["IN"]))
        || tokens.len() < 4
    {
        return Err(usage.into());
    }
    let table = identifier(tokens[3])?;
    let like = like_pattern(&tokens[4..]).ok_or(usage)?;
    meta.columns = Some((table.to_owned(), like));
    Ok(vec![format!("PRAGMA main.table_info(\"{table}\")")])
}

#[derive(Default)]
pub(super) struct Extras {
    pub(super) add: Vec<Option<(String, String)>>,
    /// The statements that add a key without a name, with their table and the
    /// key's first column: [`key_name`] names it.
    pub(super) unnamed: Vec<(usize, String, String)>,
    /// A table's old and new name: its indexes are named after it.
    pub(super) renamed: Option<(String, String)>,
    pub(super) truncate: Option<String>,
    pub(super) seed: Option<(String, i64)>,
    pub(super) notice: bool,
    pub(super) rowid: Option<String>,
    /// SHOW COLUMNS: the table, and its LIKE filter or nothing.
    pub(super) columns: Option<(String, String)>,
    /// The `information_schema` views the statement reads.
    pub(super) schema: Vec<&'static str>,
    /// The column each [`whole_mark`] is for.
    pub(super) whole: Vec<WholeColumn>,
    /// ALTER TABLE: the table, its changed columns, and before which of the
    /// statements the caller changes them.
    pub(super) table: String,
    pub(super) changes: Vec<super::rebuild::Change>,
    pub(super) change_at: usize,
}

pub(super) fn plan(sql: &str) -> ResultOf<(Vec<String>, Extras)> {
    bounded_plan(sql, 65536)
}

// SQLite turns an out-of-range integer into a REAL. Adjacent ids can then
// compare equal, even before REPLACE or INSERT IGNORE checks a unique key.
fn wide_integer(digits: &str, negative: bool) -> bool {
    digits.len() >= 19
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits
            .parse::<u64>()
            .map_or(true, |n| n > i64::MAX as u64 + u64::from(negative))
}

#[derive(Clone, Copy, PartialEq)]
enum ImportColumn {
    KeepsText,
    Real,
    IntegerOrNumeric,
}

// Follow SQLite's affinity rules in order. Look up the actual table once,
// and only for statements with a potentially lossy value.
fn import_columns(
    db: &rusqlite::Connection,
    table: &str,
    names: &[&str],
) -> ResultOf<Vec<ImportColumn>> {
    let table = super::table_sql(table)?;
    let stmt = db
        .prepare_with_flags(
            &format!("SELECT * FROM {table} LIMIT 0"),
            rusqlite::PrepFlags::SQLITE_PREPARE_NO_VTAB,
        )
        .map_err(super::err)?;
    let columns: Vec<_> = stmt
        .columns()
        .map(|column| {
            let kind = column.decl_type().unwrap_or_default().to_ascii_uppercase();
            if kind.contains("INT") {
                ImportColumn::IntegerOrNumeric
            } else if kind.is_empty()
                || ["CHAR", "CLOB", "TEXT", "BLOB"]
                    .iter()
                    .any(|s| kind.contains(s))
            {
                ImportColumn::KeepsText
            } else if ["REAL", "FLOA", "DOUB"].iter().any(|s| kind.contains(s)) {
                ImportColumn::Real
            } else {
                ImportColumn::IntegerOrNumeric
            }
        })
        .collect();
    if names.is_empty() {
        return Ok(columns);
    }
    names
        .iter()
        .map(|name| {
            stmt.column_index(name)
                .map(|i| columns[i])
                .map_err(super::err)
        })
        .collect()
}

pub(super) fn plan_import(db: &rusqlite::Connection, sql: &str) -> ResultOf<(Vec<String>, Extras)> {
    if sql.len() > 8 << 20 || sql.contains(char::from(0)) {
        return Err("oversized import".into());
    }
    let t = lex(sql)?;
    if at(&t, 0, &["INSERT"]) || at(&t, 0, &["REPLACE"]) {
        // A dump supplies rows, not queries, arbitrary expressions or functions.
        let ignore = at(&t, 0, &["INSERT", "IGNORE"]);
        let mut i = 1 + usize::from(ignore);
        if at(&t, i, &["INTO"]) {
            i += 1
        }
        let table = i;
        let name = identifier(t.get(i).ok_or("expected table")?)?;
        let mut names = Vec::new();
        let mut columns = Vec::new();
        i += 1;
        if at(&t, i, &["("]) {
            let end = close(&t, i)?;
            for key in t[i + 1..end].split(|tok| *tok == ",") {
                if key.len() != 1 {
                    return Err("expected column name".into());
                }
                names.push(identifier(key[0])?);
            }
            i = end + 1;
        }
        if !at(&t, i, &["VALUES"]) {
            return Err("export literal VALUES only".into());
        }
        i += 1;
        loop {
            let end = close(&t, i)?;
            for (column, item) in t[i + 1..end].split(|tok| *tok == ",").enumerate() {
                let too_large = "database integer outside signed 64-bit range. Use a quoted value in a text column";
                let decoded;
                let (number, negative, quoted) = match item {
                    [x] if x.starts_with(['\'', '"']) => {
                        if x.len() < 6 {
                            // Even '1e16' can be a large key.
                            continue;
                        }
                        decoded = literal(x)?;
                        let value = decoded[1..decoded.len() - 1].trim_ascii();
                        (value, value.starts_with('-'), true)
                    }
                    [x] if ["TRUE", "FALSE", "NULL"]
                        .iter()
                        .any(|s| x.eq_ignore_ascii_case(s)) =>
                    {
                        continue;
                    }
                    [x] | ["-" | "+", x] => (*x, item[0] == "-", false),
                    _ => return Err("expected a literal value".into()),
                };
                let digits = number.strip_prefix(['+', '-']).unwrap_or(number);
                let wide = wide_integer(digits, negative);
                if wide && !quoted {
                    return Err(too_large.into());
                }
                let decimal = number.contains(['.', 'e', 'E']);
                if quoted && !wide && !decimal {
                    continue;
                }
                let value = match number.parse::<f64>() {
                    Ok(n) if quoted || n.is_finite() => n,
                    _ if quoted => continue,
                    _ => return Err("expected a literal value".into()),
                };
                // SQLite parses these spellings as floating point first.
                // From 2^53 on, adjacent integer keys can compare equal.
                let may_round = decimal && value.abs() >= 9_007_199_254_740_992.0;
                if !wide && !may_round {
                    continue;
                }
                if columns.is_empty() {
                    columns = import_columns(db, name, &names)?;
                }
                let kind = columns.get(column).ok_or("expected matching columns")?;
                if wide && *kind != ImportColumn::KeepsText {
                    return Err(too_large.into());
                }
                if *kind == ImportColumn::IntegerOrNumeric {
                    return Err("database value may round in an integer or numeric column. Use plain integer digits or quoted text in a text column".into());
                }
            }
            if end + 1 == t.len() {
                break;
            }
            if !at(&t, end + 1, &[","]) {
                return Err("unexpected text after VALUES".into());
            }
            i = end + 2;
        }
        // Extended rows can have hundreds of thousands of punctuation tokens.
        // Emit directly into one buffer rather than allocating a String for each token.
        let mut out = String::with_capacity(sql.len());
        out.push_str(if ignore {
            "INSERT OR IGNORE INTO"
        } else if at(&t, 0, &["INSERT"]) {
            "INSERT INTO"
        } else {
            "REPLACE INTO"
        });
        for token in &t[table..] {
            out.push(' ');
            out.push_str(literal(token)?.as_ref());
        }
        return Ok((vec![out], Extras::default()));
    }
    if t.len() > 131072 {
        return Err("split oversized table definition".into());
    }
    drop(t);
    bounded_plan(sql, 8 << 20)
}

fn bounded_plan(sql: &str, cap: usize) -> ResultOf<(Vec<String>, Extras)> {
    if sql.len() > cap || sql.contains(char::from(0)) {
        return Err("invalid or oversized SQL".into());
    }
    let mut result = Extras::default();
    let statements = lower(sql, &mut result)?;
    result.add.resize(statements.len(), None);
    Ok((statements, result))
}
#[cfg(test)]
fn translate(sql: &str) -> ResultOf<Vec<String>> {
    plan(sql).map(|(sql, _)| sql)
}
#[cfg(test)]
fn extras(sql: &str) -> ResultOf<Extras> {
    plan(sql).map(|(_, extras)| extras)
}

// Tokenize before decoding: an escaped quote must never end its token.
// Single-quote for SQLite, which does not decode backslash escapes.
fn literal(token: &str) -> ResultOf<std::borrow::Cow<'_, str>> {
    if !token.starts_with(['"', '\'']) || (token.starts_with('\'') && !token.contains('\\')) {
        return Ok(std::borrow::Cow::Borrowed(token));
    }
    let delimiter = char::from(token.as_bytes()[0]);
    let mut chars = token[1..token.len() - 1].chars();
    let mut text = String::from("'");
    while let Some(c) = chars.next() {
        let value = if c == delimiter {
            if chars.next() != Some(delimiter) {
                return Err("unpaired string delimiter".into());
            }
            c
        } else if c == '\\' {
            match chars.next() {
                Some(v @ ('\'' | '"' | '\\')) => v,
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                // Outside a LIKE pattern, MySQL keeps the slash itself.
                Some(v @ ('%' | '_')) => {
                    text.push('\\');
                    v
                }
                _ => return Err("unsupported MySQL string escape".into()),
            }
        } else {
            c
        };
        if value == '\'' {
            text.push('\'');
        }
        text.push(value);
    }
    text.push('\'');
    Ok(std::borrow::Cow::Owned(text))
}

// MySQL names a column that was given no name by the words it was asked with:
// `SELECT COUNT(*)` answers `COUNT(*)`, which scripts read. SQLite would take
// the words as they are written here, spaced and partly replaced. Gives the
// name each such column needs, by the place of its last token.
fn unnamed_columns(sql: &str, tokens: &[&str]) -> ResultOf<Vec<(usize, String)>> {
    let mut names = Vec::new();
    if !at(tokens, 0, &["SELECT"]) && !at(tokens, 0, &["WITH"]) {
        return Ok(names);
    }
    let Some(select) = find(tokens, &["SELECT"])? else {
        return Ok(names);
    };
    let mut start = select + 1;
    if at(tokens, start, &["DISTINCT"]) || at(tokens, start, &["ALL"]) {
        start += 1;
    }
    let mut position = start;
    while position <= tokens.len() {
        let over = tokens.get(position).is_none_or(|token| {
            [
                "FROM", "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "UNION", "INTERSECT",
                "EXCEPT",
            ]
            .iter()
            .any(|word| token.eq_ignore_ascii_case(word))
                // `a IS DISTINCT FROM b` compares, and the list goes on.
                && !at(tokens, position - 1, &["DISTINCT", "FROM"])
        });
        if over || tokens[position] == "," {
            if needs_name(&tokens[start..position]) {
                // Every token is a piece of `sql`, so the words between two are its own.
                let offset = |token: &str| token.as_ptr() as usize - sql.as_ptr() as usize;
                let last = tokens[position - 1];
                let words = &sql[offset(tokens[start])..offset(last) + last.len()];
                names.push((
                    position - 1,
                    format!("AS \"{}\"", words.replace('"', "\"\"")),
                ));
            }
            if over {
                break;
            }
            start = position + 1;
        } else if tokens[position] == "(" {
            position = close(tokens, position)?;
        }
        position += 1;
    }
    Ok(names)
}

// Whether a column asked for with `item` is neither a plain column nor named.
fn needs_name(item: &[&str]) -> bool {
    let word = |token: &str| {
        token.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '`')) || token == "*"
    };
    let plain = item.iter().enumerate().all(|(i, token)| {
        if i % 2 == 0 {
            word(token)
        } else {
            *token == "."
        }
    });
    let [.., before, last] = item else {
        return false;
    };
    if plain || before.eq_ignore_ascii_case("AS") {
        return false;
    }
    // A name can stand right after the value it is for, without AS.
    let is = |token: &str, words: &[&str]| words.iter().any(|w| token.eq_ignore_ascii_case(w));
    let name = (word(last) || last.starts_with(['\'', '"']))
        && !is(last, &["*", "END", "NULL", "TRUE", "FALSE", "UNKNOWN"]);
    let value = *before == ")"
        || before.starts_with(|c: char| {
            c.is_alphanumeric() || matches!(c, '_' | '`' | '\'' | '"' | '?' | '@' | ':')
        }) && !is(
            before,
            &[
                "AND", "OR", "XOR", "NOT", "IS", "IN", "LIKE", "GLOB", "REGEXP", "RLIKE",
                "BETWEEN", "ESCAPE", "COLLATE", "BINARY", "DIV", "MOD", "CASE", "WHEN", "THEN",
                "ELSE", "OVER", "DISTINCT", "FROM",
            ],
        );
    !(name && value)
}

/// A table and its column, by name or by place.
pub(super) type WholeColumn = (String, Result<String, usize>);

/// Stands before the brackets around a value with a division in it, until the
/// caller knows the type of the column it goes to.
pub(super) fn whole_mark(place: usize) -> String {
    // Both SQL entry points reject NUL. Keep the marker distinct from a
    // quoted value and from a longer marker such as 10 when replacing 1.
    format!("\0mysql_whole_{place}\0")
}

// MySQL's `/` keeps the fraction: `7 / 2` is 3.5, where SQLite gives 3 for two
// integers. `* 1.0` in front binds as the division does, from the left. An
// integer column a division is written to gets it rounded, so its place is
// marked for the caller, who can see the table.
fn divide(tokens: &mut Vec<std::borrow::Cow<'_, str>>, meta: &mut Extras) -> ResultOf<()> {
    let words: Vec<&str> = tokens.iter().map(|token| token.as_ref()).collect();
    if !words.contains(&"/") || at(&words, 0, &["CREATE"]) || at(&words, 0, &["ALTER"]) {
        return Ok(());
    }
    // Where a value with a division starts and ends, and the column it is for.
    let mut marks: Vec<(usize, usize, WholeColumn)> = Vec::new();
    // The assignments of an UPDATE, of INSERT ... SET and after a duplicate key.
    let mut assigned = Vec::new();
    let mut table = 1;
    if at(&words, 0, &["UPDATE"]) {
        if let Some(set) = find(&words, &["SET"])? {
            let mut end = words.len();
            for word in [&["WHERE"][..], &["ORDER", "BY"], &["LIMIT"]] {
                end = find(&words[..end], word)?.unwrap_or(end);
            }
            assigned.push((set + 1, end));
        }
    } else if at(&words, 0, &["INSERT"]) || at(&words, 0, &["REPLACE"]) {
        table = find(&words, &["INTO"])?.map_or(1, |into| into + 1);
        let on = find(&words, &["ON", "DUPLICATE", "KEY", "UPDATE"])?;
        let end = on.unwrap_or(words.len());
        if let Some(on) = on {
            assigned.push((on + 4, words.len()));
        }
        if at(&words, table + 1, &["SET"]) {
            assigned.push((table + 2, end));
        } else if let Some(values) = find(&words[..end], &["VALUES"])? {
            let named = at(&words, table + 1, &["("]).then(|| parts(&words[table + 2..values - 1]));
            let named = named.transpose()?;
            let mut open = values + 1;
            while open < end && words[open] == "(" {
                let shut = close(&words, open)?;
                let mut start = open + 1;
                for (place, item) in parts(&words[open + 1..shut])?.iter().enumerate() {
                    if item.contains(&"/") {
                        let name = named.as_ref().map(|names| names.get(place));
                        let column = match name {
                            Some(Some([name])) => Ok(unquoted(name).to_owned()),
                            _ => Err(place),
                        };
                        let owner = unquoted(words[table]).to_owned();
                        marks.push((start, start + item.len(), (owner, column)));
                    }
                    start += item.len() + 1;
                }
                open = shut + 2;
            }
        }
    }
    for (mut start, end) in assigned {
        let first = start;
        for item in parts(&words[start..end])? {
            let equals = item.iter().position(|word| *word == "=");
            if let Some(equals) = equals.filter(|equals| *equals > 0)
                && item[equals..].contains(&"/")
            {
                // `c.fuel = ...` after `cars c` or `cars AS c`.
                let owner = match item[..equals] {
                    [.., owner, ".", _] => owner,
                    _ => words[table],
                };
                let named = (table + 1..first).find(|&place| words[place] == owner);
                let owner = named.map_or(owner, |alias| {
                    words[alias - 1 - usize::from(at(&words, alias - 1, &["AS"]))]
                });
                let column = Ok(unquoted(item[equals - 1]).to_owned());
                let column = (unquoted(owner).to_owned(), column);
                marks.push((start + equals + 1, start + item.len(), column));
            }
            start += item.len() + 1;
        }
    }
    marks.sort_by_key(|mark| mark.0);
    for token in tokens.iter_mut().filter(|token| *token == "/") {
        *token = "* 1.0 /".into();
    }
    meta.whole = marks.iter().map(|mark| mark.2.clone()).collect();
    for (place, (start, end, _)) in marks.into_iter().enumerate().rev() {
        tokens.insert(end, ")".into());
        tokens.insert(start, "(".into());
        tokens.insert(start, whole_mark(place).into());
    }
    Ok(())
}

/// Whether one of these words is at a place.
fn any(tokens: &[&str], position: usize, words: &[&str]) -> bool {
    words.iter().any(|word| at(tokens, position, &[word]))
}

// Words MySQL takes that change nothing here, or have another usual spelling.
// The rest of the translator then only knows the usual one.
fn usual_words(tokens: &mut Vec<&str>) -> ResultOf<()> {
    if any(tokens, 0, &["CREATE", "ALTER"]) {
        return Ok(());
    }
    if any(tokens, 0, &["DESCRIBE", "DESC", "EXPLAIN"]) && tokens.len() == 2 {
        tokens.splice(..1, ["SHOW", "COLUMNS", "FROM"]);
    }
    if any(tokens, 0, &["INSERT", "REPLACE"]) {
        let mut table = 1;
        while any(tokens, table, &["LOW_PRIORITY", "HIGH_PRIORITY", "DELAYED"]) {
            tokens.remove(table);
        }
        table += usize::from(at(tokens, 0, &["INSERT", "IGNORE"]));
        if !at(tokens, table, &["INTO"]) {
            tokens.insert(table, "INTO");
        }
        // After the table: its columns in brackets, or none.
        let mut next = table + 2;
        let empty = at(tokens, next, &["(", ")"]);
        if at(tokens, next, &["("]) {
            next = close(tokens, next)? + 1;
        }
        if at(tokens, next, &["VALUE"]) {
            tokens[next] = "VALUES";
        }
        if empty && at(tokens, next, &["VALUES"]) {
            if tokens[next + 1..] == ["(", ")"] {
                tokens.splice(table + 2.., ["DEFAULT", "VALUES"]);
            } else {
                tokens.drain(table + 2..next);
            }
        }
    }
    let mut i = 1;
    while i < tokens.len() {
        // Only the end of a statement or of a subquery can follow a lock.
        let ends = |end: usize| tokens.get(end).is_none_or(|token| *token == ")");
        let end = if at(tokens, i, &["FROM", "DUAL"]) {
            i + 2
        } else if any(tokens, i, &["USE", "FORCE", "IGNORE"])
            && any(tokens, i + 1, &["INDEX", "KEY"])
        {
            let mut list = i + 2;
            if at(tokens, list, &["FOR"]) {
                list += 2 + usize::from(!at(tokens, list + 1, &["JOIN"]));
            }
            if !at(tokens, list, &["("]) {
                return Err("name the indexes in brackets".into());
            }
            close(tokens, list)? + 1
        } else if at(tokens, i, &["FOR", "UPDATE"]) && ends(i + 2) {
            i + 2
        } else if at(tokens, i, &["LOCK", "IN", "SHARE", "MODE"]) && ends(i + 4) {
            i + 4
        } else {
            i += 1;
            continue;
        };
        tokens.drain(i..end);
    }
    Ok(())
}

fn unquoted(name: &str) -> &str {
    name.trim_matches(char::from(96))
}

fn lower(sql: &str, meta: &mut Extras) -> ResultOf<Vec<String>> {
    let mut raw = lex(sql)?;
    // Division needs the final table and VALUES positions to find integer
    // columns, including in INSERT IGNORE without INTO and singular VALUE.
    let insert = any(&raw, 0, &["INSERT", "REPLACE"]);
    if insert {
        usual_words(&mut raw)?;
    }
    let mut unnamed = unnamed_columns(sql, &raw)?.into_iter().peekable();
    let mut normalized = Vec::with_capacity(raw.len());
    for (i, &token) in raw.iter().enumerate() {
        normalized.push(literal(token)?);
        if token.eq_ignore_ascii_case("LIKE") && i + 1 < raw.len() {
            let pattern = raw[i + 1];
            if pattern.starts_with(['\'', '"'])
                && pattern.contains('\\')
                && at(&raw, i + 2, &["COLLATE"])
            {
                return Err("use explicit ESCAPE with a collated pattern".into());
            }
            if at(&raw, i + 1, &["("]) || at(&raw, i + 2, &["("]) {
                let start = if raw[i + 1] == "(" { i + 1 } else { i + 2 };
                let end = close(&raw, start)?;
                if !at(&raw, end + 1, &["ESCAPE"])
                    && raw[start + 1..end].iter().any(|s| s.contains('\\'))
                {
                    return Err("use explicit ESCAPE with a computed pattern".into());
                }
            }
        }
        if i > 0
            && at(&raw, i - 1, &["LIKE"])
            && token.starts_with(['\'', '"'])
            && token.contains('\\')
            && !at(&raw, i + 1, &["ESCAPE"])
        {
            normalized.push(std::borrow::Cow::Borrowed("ESCAPE '\\'"));
        }
        if let Some((_, name)) = unnamed.next_if(|(last, _)| *last == i) {
            normalized.push(name.into());
        }
    }
    divide(&mut normalized, meta)?;
    let mut tokens: Vec<&str> = normalized.iter().map(|token| token.as_ref()).collect();
    schema_views(&mut tokens, meta)?;
    if !insert {
        usual_words(&mut tokens)?;
    }
    let prefix = tokens
        .iter()
        .take(2)
        .filter(|s| s.bytes().all(|b| b.is_ascii_alphabetic()))
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let translated = (|| -> ResultOf<Vec<String>> {
        if at(&tokens, 0, &["CREATE", "TABLE"]) {
            return create(&tokens, meta);
        }
        if at(&tokens, 0, &["ALTER", "TABLE"]) {
            return alter(&tokens, meta);
        }
        if at(&tokens, 0, &["RENAME", "TABLE"]) {
            if tokens.len() != 5 || !at(&tokens, 3, &["TO"]) {
                return Err("use RENAME TABLE name TO name, one table in a call".into());
            }
            let change = ["ALTER", "TABLE", tokens[2], "RENAME", "TO", tokens[4]];
            return alter(&change, meta);
        }
        if at(&tokens, 0, &["DROP", "TABLE"]) && tokens.contains(&",") {
            let names = 2 + 2 * usize::from(at(&tokens, 2, &["IF", "EXISTS"]));
            return parts(&tokens[names..])?
                .into_iter()
                .map(|name| match name {
                    [name] => {
                        identifier(name)?;
                        Ok(format!("{} {name}", tokens[..names].join(" ")))
                    }
                    _ => Err("use DROP TABLE name, name".into()),
                })
                .collect();
        }
        if at(&tokens, 0, &["TRUNCATE"]) {
            let i = if at(&tokens, 1, &["TABLE"]) { 2 } else { 1 };
            if tokens.len() != i + 1 {
                return Err("use TRUNCATE TABLE name".into());
            }
            meta.truncate = Some(identifier(tokens[i])?.to_owned());
            return Ok(vec![format!("DELETE FROM {}", tokens[i])]);
        }
        if at(&tokens, 0, &["UPDATE"]) || at(&tokens, 0, &["DELETE"]) {
            return change(&tokens, meta);
        }
        if any(&tokens, 0, &["INSERT", "REPLACE"]) {
            let table = if at(&tokens, 1, &["IGNORE", "INTO"]) {
                3
            } else {
                2
            };
            if at(&tokens, table - 1, &["INTO"]) && at(&tokens, table + 1, &["SET"]) {
                return insert_set(&tokens, table);
            }
        }
        if at(&tokens, 0, &["SHOW", "TABLES"]) {
            return show_tables(&tokens);
        }
        if at(&tokens, 0, &["SHOW"]) {
            return show_columns(&tokens, meta);
        }
        if at(&tokens, 0, &["CREATE", "FULLTEXT"]) {
            return Err("full text index isn't there, leave the line out".into());
        }
        if at(&tokens, 0, &["CREATE", "INDEX"]) || at(&tokens, 0, &["CREATE", "UNIQUE", "INDEX"]) {
            let key = 2 + usize::from(at(&tokens, 1, &["UNIQUE"]));
            let key = key
                + if at(&tokens, key, &["IF", "NOT", "EXISTS"]) {
                    3
                } else {
                    0
                };
            let table = index_options(&tokens, key + 1) + 1;
            if !at(&tokens, table - 1, &["ON"]) || tokens.len() <= table {
                return Err("use CREATE INDEX name ON table (...)".into());
            }
            let end = close(&tokens, table + 1)?;
            if index_options(&tokens, end + 1) != tokens.len() {
                return Err("use a plain index".into());
            }
            let columns = indexed(&tokens[table + 2..end], at(&tokens, 1, &["UNIQUE"]))?;
            return Ok(vec![format!(
                "{} {} ON {} ({columns})",
                tokens[..key].join(" "),
                index_name(tokens[table], tokens[key])?,
                tokens[table]
            )]);
        }
        if at(&tokens, 0, &["DROP", "INDEX"])
            && let [_, _, key @ .., on, table] = tokens.as_slice()
            && on.eq_ignore_ascii_case("ON")
        {
            return Ok(vec![drop_index(table, key)?]);
        }
        Ok(vec![expression(&tokens, false)?])
    })();
    translated.map_err(|why| format!("{prefix}: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_text_is_not_sql() {
        assert_eq!(
            translate("SELECT 'NOW(); ''RAND()''' /* NOW() */ , NOW(); -- end").unwrap()[0],
            "SELECT 'NOW(); ''RAND()''' , CURRENT_TIMESTAMP AS \"NOW()\""
        );
        assert!(translate("SELECT 1; SELECT 2").is_err());
        assert!(translate("SELECT 'unterminated").is_err());
    }
    #[test]
    fn table_and_upsert() {
        let database = rusqlite::Connection::open_in_memory().unwrap();
        let statements=translate("CREATE TABLE IF NOT EXISTS notes (id INT(11) UNSIGNED NOT NULL AUTO_INCREMENT, label VARCHAR(40) COMMENT 'a', PRIMARY KEY(id), UNIQUE KEY note_label (label)) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4").unwrap();
        assert_eq!(statements.len(), 2);
        for sql in statements {
            database.execute(&sql, []).unwrap();
        }
        let statement = translate(
            "INSERT INTO notes(label) VALUES (?) ON DUPLICATE KEY UPDATE label=VALUES(label)",
        )
        .unwrap();
        for label in ["One", "ONE"] {
            database.execute(&statement[0], [label]).unwrap();
        }
        assert_eq!(
            database
                .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    #[test]
    fn double_quoted_values_never_become_columns() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute("CREATE TABLE t(owner TEXT)", []).unwrap();
        db.execute("INSERT INTO t VALUES(?)", ["wrong"]).unwrap();
        let sql = translate(r#"SELECT "owner", "it's ""fine""" FROM t"#).unwrap();
        let row: (String, String) = db
            .query_row(&sql[0], [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        assert_eq!(row, ("owner".into(), "it's \"fine\"".into()));
    }
    #[test]
    fn no_silent_rebuild() {
        assert!(translate("ALTER TABLE notes CONVERT TO CHARACTER SET utf8mb4").is_err());
        assert!(
            translate("CREATE TABLE notes (label TEXT, UNIQUE KEY by_label (label(8)))").is_err()
        );
    }

    #[test]
    fn sqlite_executes_the_forms() {
        let database = rusqlite::Connection::open_in_memory().unwrap();
        for input in [
            "CREATE TABLE log (id BIGINT PRIMARY KEY AUTO_INCREMENT, owner TINYINT(1), kind ENUM('a','b'), body LONGTEXT, stamp DATETIME, created TIMESTAMP DEFAULT CURRENT_TIMESTAMP, fee DECIMAL(10,2), KEY by_owner(owner)) ENGINE=InnoDB CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci COMMENT='KEY'",
            "INSERT IGNORE INTO log(id,owner,kind,body,stamp,fee) VALUES (1,1,'a','x',NOW(),0.25)",
            "REPLACE INTO log(id,owner,kind,body,stamp,fee) VALUES (1,2,'b','y',CURRENT_TIMESTAMP(),2.50)",
            "ALTER TABLE log ADD COLUMN city VARCHAR(64) COLLATE utf8mb4_general_ci",
            "CREATE INDEX ix USING BTREE ON log(city)",
            "DROP INDEX ix ON log",
            "CREATE UNIQUE INDEX ix ON log(body) USING BTREE",
            "DROP INDEX by_owner ON log",
            "UPDATE log SET city=IF(owner=2,CONCAT(body,' City'),'no')",
        ] {
            for statement in translate(input).unwrap() {
                database
                    .execute(&statement, [])
                    .unwrap_or_else(|error| panic!("{statement}: {error}"));
            }
        }
        let literal = "it's `ENGINE=InnoDB`; -- no";
        for (query, wanted) in [
            ("SELECT 'it''s `ENGINE=InnoDB`; -- no' /* NOW() */", literal),
            ("SELECT IFNULL(NULL,city) FROM log LIMIT 0,1", "y City"),
            (
                "SELECT DATE_ADD('2024-01-31 12:00:00', INTERVAL 1 MONTH)",
                "2024-02-29 12:00:00",
            ),
            (
                "SELECT DATE_SUB('2024-01-01 00:00:00', INTERVAL 1 DAY)",
                "2023-12-31 00:00:00",
            ),
            (
                "SELECT ('2024-03-31 08:00:00' - INTERVAL 1 MONTH)",
                "2024-02-29 08:00:00",
            ),
            (
                "SELECT ('2024-01-01 00:00:00' + INTERVAL 90 MINUTE)",
                "2024-01-01 01:30:00",
            ),
            ("SELECT typeof(NOW() - INTERVAL 6 MONTH)", "text"),
            ("SELECT typeof(UNIX_TIMESTAMP())", "integer"),
            ("SELECT typeof(RAND())", "real"),
            ("SELECT typeof(CONCAT(NULL,'x'))", "null"),
            ("SELECT body FROM `log` WHERE kind='B'", "y"),
        ] {
            let statement = translate(query).unwrap();
            let result = database
                .query_row(&statement[0], [], |row| row.get::<_, String>(0))
                .unwrap();
            assert_eq!(result, wanted);
        }
    }

    /// Scripts read a column they gave no name by its words: `row["COUNT(*)"]`.
    #[test]
    fn a_column_without_a_name_has_the_words_it_was_asked_with() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE t(id INT, name TEXT, info TEXT); INSERT INTO t VALUES(1,'a','{\"x\":2}')",
        )
        .unwrap();
        for (sql, wanted) in [
            ("SELECT COUNT(*) FROM t", vec!["COUNT(*)"]),
            (
                "select count( * ), MAX(id) from t",
                vec!["count( * )", "MAX(id)"],
            ),
            (
                "SELECT DISTINCT UPPER(name) FROM t ORDER BY UPPER(name)",
                vec!["UPPER(name)"],
            ),
            (
                "SELECT id+1, NOW(), IF(id>1,'y','n') FROM t",
                vec!["id+1", "NOW()", "IF(id>1,'y','n')"],
            ),
            (
                "SELECT info->>'$.x', name LIKE '\\_%' FROM t",
                vec!["info->>'$.x'", "name LIKE '\\_%'"],
            ),
            (
                "SELECT CASE WHEN id=1 THEN 0 ELSE 1 END, name IS NULL FROM t",
                vec!["CASE WHEN id=1 THEN 0 ELSE 1 END", "name IS NULL"],
            ),
            (
                "SELECT CONCAT(name, \"-\") FROM t",
                vec!["CONCAT(name, \"-\")"],
            ),
            (
                "SELECT (SELECT MAX(id) FROM t), 1+1",
                vec!["(SELECT MAX(id) FROM t)", "1+1"],
            ),
            (
                "SELECT COUNT(*) FROM t UNION ALL SELECT MAX(id) FROM t",
                vec!["COUNT(*)"],
            ),
            (
                "WITH a AS (SELECT id FROM t) SELECT COUNT(*) FROM a",
                vec!["COUNT(*)"],
            ),
            (
                "SELECT id IS DISTINCT FROM 2, -id FROM t",
                vec!["id IS DISTINCT FROM 2", "-id"],
            ),
            (
                "SELECT COUNT(*) OVER w, id FROM t WINDOW w AS (ORDER BY id)",
                vec!["COUNT(*) OVER w", "id"],
            ),
            // These have a name: it stays.
            (
                "SELECT COUNT(*) window, 'x' 'y', id+1 AS 'z' FROM t",
                vec!["window", "y", "z"],
            ),
            (
                "SELECT COUNT(*) AS n, MAX(id) most, MIN(id) `least`, t.id, `name` FROM t",
                vec!["n", "most", "least", "id", "name"],
            ),
            (
                "SELECT CASE WHEN id=1 THEN 0 ELSE 1 END kind, t.* FROM t",
                vec!["kind", "id", "name", "info"],
            ),
            ("SELECT * FROM t LIMIT 1", vec!["id", "name", "info"]),
        ] {
            let asked = translate(sql).unwrap();
            let asked = db
                .prepare(&asked[0])
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
            assert_eq!(asked.column_names().collect::<Vec<_>>(), wanted, "{sql}");
        }
    }

    /// ox_inventory clears old stashes with `NOW() - INTERVAL 6 MONTH`; a
    /// longer left side is not guessed at.
    #[test]
    fn interval_arithmetic_on_one_value() {
        assert!(
            translate("DELETE FROM ox_inventory WHERE lastupdated < (NOW() - INTERVAL 6 MONTH)")
                .is_ok()
        );
        for bad in [
            "SELECT a + b - INTERVAL 1 DAY FROM t",
            "SELECT (a + b) - INTERVAL 1 DAY FROM t",
            "SELECT NOW() - INTERVAL 1 FORTNIGHT",
            "SELECT NOW() - INTERVAL x DAY",
        ] {
            assert!(translate(bad).unwrap_err().contains("DATE_SUB"), "{bad}");
        }
    }

    /// esx_lib seeds its catalog with `<=>` and es_extended adds columns
    /// `AFTER` another: both run, the new column last.
    #[test]
    fn null_safe_equality_and_placed_columns() {
        let database = rusqlite::Connection::open_in_memory().unwrap();
        for input in [
            "CREATE TABLE jobs (name VARCHAR(50) NOT NULL, label VARCHAR(50) DEFAULT NULL, PRIMARY KEY (name))",
            "ALTER TABLE `jobs` ADD COLUMN `type` VARCHAR(50) NOT NULL DEFAULT 'civ' AFTER `label`",
            "ALTER TABLE jobs ADD COLUMN whitelisted TINYINT(1) NOT NULL DEFAULT 0 FIRST",
            "INSERT INTO `jobs` (`label`, `name`) SELECT 'Unemployed', 'unemployed' FROM (SELECT COUNT(*) AS matches FROM `jobs` WHERE `name` <=> 'unemployed') AS catalog_existing WHERE catalog_existing.matches = 0",
            "INSERT INTO `jobs` (`label`, `name`) SELECT 'Unemployed', 'unemployed' FROM (SELECT COUNT(*) AS matches FROM `jobs` WHERE `name` <=> 'unemployed') AS catalog_existing WHERE catalog_existing.matches = 0",
        ] {
            for statement in translate(input).unwrap() {
                database
                    .execute(&statement, [])
                    .unwrap_or_else(|error| panic!("{statement}: {error}"));
            }
        }
        let rows: i64 = database
            .query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
        let (kind, null_safe): (String, i64) = database
            .query_row(
                &translate("SELECT type, NULL <=> NULL FROM jobs").unwrap()[0],
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((kind.as_str(), null_safe), ("civ", 1));
        let last: String = database
            .query_row(
                "SELECT name FROM pragma_table_info('jobs') ORDER BY cid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(last, "whitelisted");
        assert!(
            translate("SELECT a || b FROM t")
                .unwrap_err()
                .contains("OR, AND")
        );
    }

    #[test]
    fn exported_tables_and_mutations() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let users = r#"CREATE TABLE IF NOT EXISTS `users` (
            `id` INT(11) UNSIGNED NOT NULL AUTO_INCREMENT,
            `name` VARCHAR(255) NOT NULL,
            `stored` TINYINT(1) UNSIGNED NOT NULL DEFAULT 0,
            `active` BOOLEAN DEFAULT TRUE,
            `prefs` LONGTEXT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin DEFAULT '{}' CHECK (json_valid(`prefs`)),
            `stamp` TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP(),
            PRIMARY KEY (`id`) USING BTREE,
            UNIQUE KEY `by_name` (`name`) USING BTREE,
            KEY `by_prefix` (`name`(191), `active` DESC)
        ) ENGINE=InnoDB DEFAULT CHARSET='utf8mb4' COLLATE='utf8mb4_general_ci' AUTO_INCREMENT=15 ROW_FORMAT=DYNAMIC"#;
        let vehicles = r#"CREATE TABLE `vehicles` (
            `plate` VARCHAR(24) CHARACTER SET latin1 NOT NULL,
            `owner` VARCHAR(255) DEFAULT 'unknown',
            `paint` JSON DEFAULT '{}' CHECK (JSON_VALID(`paint`)),
            `stamp` DATETIME DEFAULT CURRENT_TIMESTAMP,
            PRIMARY KEY (`plate`) USING BTREE,
            KEY `by_owner` (`owner`(191)) USING BTREE
        ) ENGINE=InnoDB CHARSET='latin1' COLLATE='latin1_general_ci' ROW_FORMAT=COMPACT"#;
        let info = extras(users).unwrap();
        assert!(info.notice);
        assert_eq!(info.seed, Some(("users".to_owned(), 15)));
        for ddl in [users, vehicles] {
            for sql in translate(ddl).unwrap() {
                db.execute(&sql, [])
                    .unwrap_or_else(|e| panic!("{sql}: {e}"));
            }
        }
        for (table, field) in [("users", "name"), ("vehicles", "plate")] {
            let insert =
                translate(&format!("INSERT INTO {table} SET {field}=?, stamp=NOW()")).unwrap();
            for key in ["a", "b"] {
                db.execute(&insert[0], [key]).unwrap();
            }
            let update = translate(&format!(
                "UPDATE {table} SET {field}=? WHERE {field}<>? ORDER BY {field} DESC LIMIT 1"
            ))
            .unwrap();
            assert_eq!(db.execute(&update[0], ["c", "d"]).unwrap(), 1);
            let upsert = translate(&format!(
                "INSERT INTO {table} SET {field}=? ON DUPLICATE KEY UPDATE {field}=VALUES({field})"
            ))
            .unwrap();
            db.execute(&upsert[0], ["C"]).unwrap();
            let select = translate(&format!(
                "SELECT {field} FROM {table} ORDER BY {field} DESC"
            ))
            .unwrap();
            assert_eq!(
                db.query_row(&select[0], [], |r| r.get::<_, String>(0))
                    .unwrap(),
                "C"
            );
            let delete =
                translate(&format!("DELETE FROM {table} WHERE {field}=? LIMIT ?")).unwrap();
            assert!(db.execute(&delete[0], rusqlite::params!["a", -1]).is_err());
            assert_eq!(
                db.execute(&delete[0], rusqlite::params!["a", 1.0]).unwrap(),
                1
            );
        }
        let alter = "ALTER TABLE users ADD COLUMN IF NOT EXISTS `city` VARCHAR(32), ADD score INT";
        assert_eq!(
            extras(alter).unwrap().add,
            vec![Some(("users".into(), "city".into())), None]
        );
        for sql in translate(alter).unwrap() {
            db.execute(&sql, []).unwrap();
        }
        let clear = "TRUNCATE TABLE `users`";
        assert_eq!(extras(clear).unwrap().truncate.as_deref(), Some("users"));
        assert_eq!(db.execute(&translate(clear).unwrap()[0], []).unwrap(), 1);
    }

    /// Newer MySQL and MariaDB servers write `utf8mb3` where a table was made
    /// with `utf8`.
    #[test]
    fn newer_servers_call_utf8_utf8mb3() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        for sql in [
            "CREATE TABLE `jobs` (
                `name` varchar(50) CHARACTER SET utf8mb3 COLLATE utf8mb3_general_ci NOT NULL,
                `code` varchar(9) CHARACTER SET utf8mb3 COLLATE utf8mb3_bin NOT NULL
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci",
            "CREATE TABLE `items` (`name` varchar(50) NOT NULL)
                ENGINE=InnoDB DEFAULT CHARSET=utf8mb3 COLLATE=utf8mb3_general_ci",
        ] {
            db.execute(&translate(sql).unwrap()[0], []).unwrap();
        }
        let rows = "INSERT INTO jobs VALUES('Police','LSPD'); INSERT INTO items VALUES('Bread')";
        db.execute_batch(rows).unwrap();
        for (search, found) in [
            ("SELECT count(*) FROM jobs WHERE name='police'", 1),
            ("SELECT count(*) FROM jobs WHERE code='lspd'", 0),
            ("SELECT count(*) FROM items WHERE name='bread'", 1),
        ] {
            let rows: i64 = db.query_row(search, [], |r| r.get(0)).unwrap();
            assert_eq!(rows, found, "{search}");
        }
    }

    #[test]
    fn expression_and_limit_guards() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let sql=translate(r#"SELECT JSON_UNQUOTE(?), JSON_UNQUOTE(json_extract('{"x":"ok"}','$.x')), CURDATE()=CURRENT_DATE()"#).unwrap();
        let row: (String, String, bool) = db
            .query_row(&sql[0], ["\"hello\""], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("hello".into(), "ok".into(), true));
        assert_eq!(
            extras("DELETE FROM `t` LIMIT 1").unwrap().rowid.as_deref(),
            Some("t")
        );
        assert!(
            translate("SELECT LAST_INSERT_ID()")
                .unwrap_err()
                .contains("MySQL.insert")
        );
        assert!(
            translate("CREATE TABLE t(x TEXT,FULLTEXT KEY xname (x))")
                .unwrap_err()
                .contains("full text index")
        );
        for sql in [
            "UPDATE a JOIN b ON a.id=b.id SET a.x=3 LIMIT 1",
            "UPDATE a SET x=3 FROM b LIMIT 1",
            "DELETE FROM a JOIN b ON a.id=b.id LIMIT 1",
            "DELETE FROM a AS b LIMIT 1",
            "DELETE FROM a LIMIT -1",
            "UPDATE a SET x=3 LIMIT 1 OFFSET 2",
            "CREATE UNIQUE INDEX idx ON a(label(191))",
        ] {
            assert!(translate(sql).is_err(), "{sql}");
        }
    }

    /// The rows left after each change are those MariaDB leaves.
    #[test]
    fn a_change_can_name_its_table_and_join_others() {
        let setup = "CREATE TABLE players (id INT PRIMARY KEY, name TEXT, cash INT, job TEXT);
            CREATE TABLE vehicles (plate TEXT PRIMARY KEY, owner INT, stored INT);
            INSERT INTO players VALUES (1,'Bob',10,'ems'),(2,'Ann',20,'police'),(3,'Cy',30,'ems');
            INSERT INTO vehicles VALUES ('A',1,0),('B',1,1),('C',2,0),('D',9,1);";
        let players = "Bob 10 ems,Ann 20 police,Cy 30 ems";
        let vehicles = "A 1 0,B 1 1,C 2 0,D 9 1";
        for (sql, changed, left) in [
            (
                "UPDATE players p SET p.cash = 1 WHERE p.id = 1",
                1,
                "Bob 1 ems,Ann 20 police,Cy 30 ems",
            ),
            (
                "UPDATE players AS p SET p.cash = p.cash + 1, job = 'x' WHERE p.id = 1",
                1,
                "Bob 11 x,Ann 20 police,Cy 30 ems",
            ),
            (
                "UPDATE players SET players.cash = 3 WHERE players.id = 1",
                1,
                "Bob 3 ems,Ann 20 police,Cy 30 ems",
            ),
            (
                "UPDATE `players` SET `players`.`cash` = 3 WHERE id > 1 ORDER BY id DESC LIMIT 1",
                1,
                "Bob 10 ems,Ann 20 police,Cy 3 ems",
            ),
            (
                "UPDATE players p JOIN vehicles v ON v.owner = p.id SET p.cash = 0 WHERE v.stored = 1",
                1,
                "Bob 0 ems,Ann 20 police,Cy 30 ems",
            ),
            (
                "UPDATE vehicles v INNER JOIN players p ON v.owner = p.id SET v.stored = p.cash WHERE p.job = 'ems'",
                2,
                "A 1 10,B 1 10,C 2 0,D 9 1",
            ),
            (
                "UPDATE vehicles v LEFT JOIN players p ON v.owner = p.id SET v.stored = 7 WHERE p.id IS NULL",
                1,
                "A 1 0,B 1 1,C 2 0,D 9 7",
            ),
            (
                "UPDATE players p, vehicles v SET p.cash = 5 WHERE v.owner = p.id",
                2,
                "Bob 5 ems,Ann 5 police,Cy 30 ems",
            ),
            (
                "UPDATE players p JOIN vehicles v ON v.owner = p.id SET p.cash = p.cash + 1",
                2,
                "Bob 11 ems,Ann 21 police,Cy 30 ems",
            ),
            (
                "UPDATE players JOIN vehicles ON owner = id SET players.cash = 8, job = 'x' WHERE plate = 'C'",
                1,
                "Bob 10 ems,Ann 8 x,Cy 30 ems",
            ),
            (
                "DELETE p FROM players p WHERE p.id = 2",
                1,
                "Bob 10 ems,Cy 30 ems",
            ),
            (
                "DELETE p.* FROM players AS p WHERE p.id = 2",
                1,
                "Bob 10 ems,Cy 30 ems",
            ),
            (
                "DELETE players FROM players WHERE id = 2",
                1,
                "Bob 10 ems,Cy 30 ems",
            ),
            (
                "DELETE FROM players p WHERE p.id = 2",
                1,
                "Bob 10 ems,Cy 30 ems",
            ),
            (
                "DELETE v FROM vehicles v LEFT JOIN players p ON v.owner = p.id WHERE p.id IS NULL",
                1,
                "A 1 0,B 1 1,C 2 0",
            ),
            (
                "DELETE vehicles FROM vehicles INNER JOIN players ON players.id = vehicles.owner WHERE players.job = 'ems'",
                2,
                "C 2 0,D 9 1",
            ),
        ] {
            let database = rusqlite::Connection::open_in_memory().unwrap();
            database.execute_batch(setup).unwrap();
            let count = translate(sql)
                .and_then(|made| {
                    database
                        .execute(&made[0], [])
                        .map_err(|why| why.to_string())
                })
                .unwrap_or_else(|why| panic!("{sql}: {why}"));
            let rows =
                |query: &str| -> String { database.query_row(query, [], |r| r.get(0)).unwrap() };
            let now = [
                rows(
                    "SELECT group_concat(name || ' ' || cash || ' ' || job, ',' ORDER BY id) FROM players",
                ),
                rows(
                    "SELECT group_concat(plate || ' ' || owner || ' ' || stored, ',' ORDER BY plate) FROM vehicles",
                ),
            ];
            let wanted = if left.starts_with('B') {
                [left, vehicles]
            } else {
                [players, left]
            };
            assert_eq!((count, now), (changed, wanted.map(String::from)), "{sql}");
        }
        for (sql, why) in [
            (
                "UPDATE players p JOIN vehicles v ON v.owner = p.id SET p.cash = 0, v.stored = 5",
                "one table",
            ),
            (
                "UPDATE players p JOIN vehicles v ON v.owner = p.id SET cash = 0",
                "table.column",
            ),
            (
                "UPDATE players p JOIN vehicles v ON v.owner = p.id SET x.cash = 0",
                "x is not",
            ),
            (
                "UPDATE players p JOIN vehicles v ON v.owner = p.id SET p.cash = 0 LIMIT 1",
                "LIMIT",
            ),
            (
                "UPDATE players p JOIN vehicles v ON v.owner = :id SET p.cash = ?",
                "marks",
            ),
            (
                "DELETE p, v FROM players p JOIN vehicles v ON v.owner = p.id",
                "one table",
            ),
            (
                "DELETE x FROM players p JOIN vehicles v ON v.owner = p.id",
                "x is not",
            ),
        ] {
            let refused = translate(sql).unwrap_err();
            assert!(refused.contains(why), "{sql}: {refused}");
        }
    }

    #[test]
    fn mysql_escapes_are_decoded_once() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let raw = r#"SELECT '{\"k\":\"a;b\"}', 'it\'s ''fine''\\\n\r\t\%\_', "it\'s \"fine\"""#;
        let (a, b, c): (String, String, String) = db
            .query_row(&translate(raw).unwrap()[0], [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(a, r#"{"k":"a;b"}"#);
        assert_eq!(b, "it's 'fine'\\\n\r\t\\%\\_");
        assert_eq!(c, "it's \"fine\"");
        for (sql, result) in [
            (r"SELECT 'a%b' LIKE 'a\%b'", true),
            (r"SELECT 'axb' LIKE 'a\_b'", false),
            (r"SELECT 'axb' NOT LIKE 'a\%b'", true),
            (r"SELECT 'a_b' LIKE 'a\_b' ESCAPE '\\'", true),
        ] {
            assert_eq!(
                db.query_row(&translate(sql).unwrap()[0], [], |r| r.get::<_, bool>(0))
                    .unwrap(),
                result
            );
        }
        assert!(translate(r"SELECT '\0'").is_err());
        assert!(translate(r"SELECT 'x' LIKE CONCAT('x','\_')").is_err());
        assert!(translate(r"SELECT 'it\'s'; SELECT 2").is_err());
    }

    /// QBCore's players: citizenid is the key, id only counts.
    #[test]
    fn a_counter_beside_the_primary_key() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let sql = "CREATE TABLE IF NOT EXISTS `players` (
            `id` INT(11) NOT NULL AUTO_INCREMENT,
            `citizenid` VARCHAR(50) NOT NULL,
            `money` DECIMAL(10,2) UNSIGNED NOT NULL DEFAULT 0.00,
            PRIMARY KEY (`citizenid`),
            KEY `id` (`id`)
        ) ENGINE=InnoDB AUTO_INCREMENT=1";
        for sql in translate(sql).unwrap() {
            db.execute(&sql, []).unwrap();
        }
        let save = "INSERT INTO players (citizenid, money) VALUES (?, ?) ON DUPLICATE KEY UPDATE money = VALUES(money)";
        let save = &translate(save).unwrap()[0];
        for (who, money) in [("A", 5), ("B", 6), ("A", 7)] {
            db.execute(save, rusqlite::params![who, money]).unwrap();
        }
        let rows: String = db
            .query_row("SELECT group_concat(id || citizenid || money, ' ') FROM (SELECT * FROM players ORDER BY id)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, "1A7 2B6");
        assert!(db.execute("INSERT INTO players (citizenid) VALUES (NULL)", []).is_err());
        assert!(db.execute("INSERT INTO players (citizenid) VALUES ('A')", []).is_err());
        // Two columns as the key, one of them the counter.
        for sql in translate("CREATE TABLE logs (id INT AUTO_INCREMENT, day DATE, PRIMARY KEY (id, day))").unwrap() {
            db.execute(&sql, []).unwrap();
        }
        db.execute("INSERT INTO logs (day) VALUES ('2026-01-01')", []).unwrap();
        assert!(db.execute("INSERT INTO logs (day) VALUES (NULL)", []).is_err());
    }

    /// QBCore's phone_gallery names a first number, though none of its columns counts.
    #[test]
    fn a_first_number_without_a_counter_is_ignored() {
        let gallery = "CREATE TABLE IF NOT EXISTS `phone_gallery` (
            `citizenid` VARCHAR(11) NOT NULL,
            `image` VARCHAR(255) NOT NULL,
            `date` TIMESTAMP NULL DEFAULT CURRENT_TIMESTAMP()
        ) ENGINE=InnoDB AUTO_INCREMENT=1 DEFAULT CHARSET=utf8mb4";
        let db = rusqlite::Connection::open_in_memory().unwrap();
        for sql in translate(gallery).unwrap() {
            db.execute(&sql, []).unwrap();
        }
        let save = "INSERT INTO phone_gallery (citizenid, image) VALUES ('A', 'x.png')";
        assert_eq!(db.execute(save, []).unwrap(), 1);
        // No counter gets the number, or the table would be refused for lack of one.
        assert_eq!(extras(gallery).unwrap().seed, None);
        for start in ["0", "-1", "x"] {
            let sql = format!("CREATE TABLE t (id INT) AUTO_INCREMENT={start}");
            assert!(translate(&sql).is_err(), "{start}");
        }
    }

    /// MySQL refuses an empty key; SQLite alone would keep the row, and the
    /// player would never be found again.
    #[test]
    fn a_primary_key_is_never_empty() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        for (table, sql) in [
            ("a", "CREATE TABLE a (who VARCHAR(60) PRIMARY KEY, n INT)"),
            ("b", "CREATE TABLE b (who VARCHAR(60), n INT, PRIMARY KEY (`who`))"),
            ("c", "CREATE TABLE c (who VARCHAR(60), n INT, CONSTRAINT k PRIMARY KEY (n, who))"),
        ] {
            for sql in translate(sql).unwrap() {
                db.execute(&sql, []).unwrap();
            }
            let save = format!("INSERT INTO {table} (who, n) VALUES (?, 1)");
            db.execute(&save, ["x"]).unwrap();
            assert!(db.execute(&save, [None::<String>]).is_err(), "{table}");
        }
        for (table, sql) in [
            ("d", "CREATE TABLE d (who BIGINT UNSIGNED PRIMARY KEY, n INT)"),
            ("e", "CREATE TABLE e (who INT(11) NOT NULL, n INT, PRIMARY KEY (`who`))"),
            ("f", "CREATE TABLE f (who INTEGER, n INT, CONSTRAINT k PRIMARY KEY (who))"),
        ] {
            for sql in translate(sql).unwrap() {
                db.execute(&sql, []).unwrap();
            }
            let save = format!("INSERT INTO {table} (who, n) VALUES (?, 1)");
            db.execute(&save, [7]).unwrap();
            assert!(db.execute(&save, [None::<i64>]).is_err(), "{table}");
            assert!(db.execute(&save, [7]).is_err(), "{table}");
            assert!(db.execute(&format!("INSERT INTO {table} (n) VALUES (2)"), []).is_err(), "{table}");
            let all = format!("SELECT group_concat(who) FROM {table}");
            assert_eq!(db.query_row(&all, [], |r| r.get::<_, String>(0)).unwrap(), "7");
        }
        // A counter still counts.
        for sql in translate("CREATE TABLE g (id INT AUTO_INCREMENT, n INT, PRIMARY KEY (id))").unwrap() {
            db.execute(&sql, []).unwrap();
        }
        db.execute("INSERT INTO g (id, n) VALUES (NULL, 1)", []).unwrap();
        assert_eq!(db.query_row("SELECT id FROM g", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    /// ox_inventory runs SHOW COLUMNS FROM `table` to look for its columns.
    #[test]
    fn show_columns_reads_the_schema() {
        let (sql, meta) = plan("SHOW COLUMNS FROM `owned_vehicles`").unwrap();
        assert_eq!(sql, ["PRAGMA main.table_info(\"owned_vehicles\")"]);
        assert_eq!(meta.columns, Some(("owned_vehicles".into(), String::new())));
        let (sql, meta) = plan(r"show fields in users LIKE 'glove\_box'").unwrap();
        assert_eq!(sql, ["PRAGMA main.table_info(\"users\")"]);
        assert_eq!(
            meta.columns,
            Some(("users".into(), r"'glove\_box' ESCAPE '\'".into()))
        );
        assert_eq!(
            extras("SHOW COLUMNS FROM t LIKE \"trunk\"")
                .unwrap()
                .columns
                .unwrap()
                .1,
            "'trunk'"
        );
        for bad in [
            "SHOW COLUMNS",
            "SHOW COLUMNS t",
            "SHOW COLUMNS FROM t FROM other",
            "SHOW COLUMNS FROM other.t",
            "SHOW COLUMNS FROM `t\"`",
            "SHOW COLUMNS FROM t LIKE ?",
            "SHOW COLUMNS FROM t LIKE 'a' OR 1",
            "SHOW COLUMNS FROM t WHERE Field = 'a'",
            "SHOW FULL COLUMNS FROM t",
            "SHOW TABLES WHERE 1",
            "SHOW FULL TABLES",
        ] {
            assert!(plan(bad).is_err(), "{bad}");
        }
    }
}
