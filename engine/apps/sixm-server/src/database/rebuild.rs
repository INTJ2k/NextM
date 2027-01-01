//! `ALTER TABLE ... MODIFY` and `CHANGE` for the MySQL names. SQLite can't
//! change a column in place, so the table is written again with the new column,
//! its rows are copied with MySQL's conversions, and it takes the old one's
//! place. All of it is in the statement's own transaction.
use super::translate::{at, close, parts};
use super::*;
use rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY as FOREIGN_KEYS;
use rusqlite::functions::FunctionFlags;
use std::collections::BTreeSet;

pub(super) enum Place {
    First,
    After(String),
}

/// One MODIFY or CHANGE.
pub(super) struct Change {
    /// The column as the table has it now.
    pub(super) column: String,
    /// Its name afterwards: the same one for MODIFY.
    pub(super) name: String,
    /// IF EXISTS, which MariaDB takes here.
    pub(super) conditional: bool,
    pub(super) place: Option<Place>,
    /// The new definition in SQLite's spelling, with its name.
    pub(super) definition: String,
    pub(super) kind: Kind,
    /// PRIMARY KEY is written in the change itself.
    pub(super) primary: bool,
    pub(super) counts: bool,
}

/// What a value has to be in the new column.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Integer,
    /// An integer that was a DECIMAL, which MySQL rounds another way.
    IntegerOfDecimal,
    /// Digits after the point.
    Decimal(usize),
    Real,
    Text,
    /// Digits of a second.
    Stamp(usize),
    Date,
}

impl Kind {
    /// Of a MySQL definition: a name, a type and its options.
    pub(super) fn of(definition: &[&str]) -> Self {
        let kind = definition.get(1).copied().unwrap_or_default();
        let option = |place: usize| {
            let open = at(definition, 2, &["("]);
            let digits = definition.get(place).filter(|_| open);
            digits.and_then(|n| n.parse().ok()).unwrap_or(0)
        };
        match kind.to_ascii_uppercase().as_str() {
            "DATETIME" | "TIMESTAMP" => Self::Stamp(option(3)),
            "DATE" => Self::Date,
            // DECIMAL ( 10 , 2 )
            "DECIMAL" | "NUMERIC" => Self::Decimal(option(5)),
            "FLOAT" | "DOUBLE" | "REAL" => Self::Real,
            "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "MEDIUMINT" | "TINYINT" | "BOOL"
            | "BOOLEAN" => Self::Integer,
            _ => Self::Text,
        }
    }

    /// The value as MySQL would keep it, or None where its strict mode refuses.
    fn convert(self, value: SqlValue) -> Option<SqlValue> {
        // From here on a real can't tell every whole number from the next.
        const EXACT: f64 = 9_007_199_254_740_992.0;
        let value = match (self, value) {
            (_, SqlValue::Null) => return Some(SqlValue::Null),
            (_, SqlValue::Blob(_)) => return None,
            (Self::Integer | Self::IntegerOfDecimal, SqlValue::Text(text)) => {
                SqlValue::Integer(text.trim_ascii().parse().ok()?)
            }
            (Self::Decimal(_) | Self::Real, SqlValue::Text(text)) => {
                let text = text.trim_ascii();
                if let Ok(whole) = text.parse() {
                    SqlValue::Integer(whole)
                } else {
                    // Rust also reads `inf` and `nan`.
                    let number = |b: u8| b.is_ascii_digit() || b"+-.eE".contains(&b);
                    let real = text.parse::<f64>().ok();
                    let real = real.filter(|n| n.is_finite() && text.bytes().all(number))?;
                    if self != Self::Real && real.abs() >= EXACT {
                        return None;
                    }
                    SqlValue::Real(real)
                }
            }
            (_, value) => value,
        };
        Some(match (self, value) {
            (Self::Integer | Self::IntegerOfDecimal, SqlValue::Real(n)) => {
                let limit = i64::MAX as f64;
                let whole = match self {
                    // 2.5 is 2 from a DOUBLE and 3 from a DECIMAL.
                    Self::Integer => n.round_ties_even(),
                    _ => n.round(),
                };
                if !(-limit..limit).contains(&whole) {
                    return None;
                }
                SqlValue::Integer(whole as i64)
            }
            (Self::Decimal(digits), SqlValue::Real(n)) => SqlValue::Real(rounded(n, digits)),
            (Self::Text, SqlValue::Integer(n)) => SqlValue::Text(n.to_string()),
            (Self::Text, SqlValue::Real(n)) => {
                // MySQL writes an exponent from here on, too.
                let plain = n == 0.0 || (1e-15..1e15).contains(&n.abs());
                SqlValue::Text(if plain {
                    n.to_string()
                } else {
                    format!("{n:e}")
                })
            }
            (Self::Stamp(digits), SqlValue::Text(text)) => {
                let mut text = text.trim_ascii().replacen('T', " ", 1);
                if text.len() == 16 {
                    text += ":00";
                }
                typed::utc_ms(&text).filter(|_| !text.ends_with('Z'))?;
                SqlValue::Text(match text.len() {
                    10 => text + " 00:00:00",
                    length if digits == 0 => text[..length.min(19)].to_owned(),
                    length => text[..length.min(20 + digits)].to_owned(),
                })
            }
            (Self::Date, SqlValue::Text(text)) => {
                let text = text.trim_ascii();
                typed::utc_ms(text)?;
                SqlValue::Text(text[..10].to_owned())
            }
            (Self::Stamp(_) | Self::Date, _) => return None,
            (_, value) => value,
        })
    }
}

// Half away from zero, on the digits the number is written with, as MySQL
// rounds: 1.005 is 1.01, though the real is a little less than it says.
fn rounded(n: f64, digits: usize) -> f64 {
    let text = n.abs().to_string();
    let Some((whole, fraction)) = text.split_once('.') else {
        return n;
    };
    if fraction.len() <= digits {
        return n;
    }
    let up = u128::from(fraction.as_bytes()[digits] >= b'5');
    let Ok(kept) = format!("{whole}{}", &fraction[..digits]).parse::<u128>() else {
        return n;
    };
    let result = format!("{}e-{digits}", kept + up)
        .parse()
        .unwrap_or(n.abs());
    f64::copysign(result, n)
}

// The words of a stored CREATE TABLE. The translator's own lexer reads MySQL's
// backslashes and comments, which SQLite doesn't have.
fn words(sql: &str) -> DatabaseResult<Vec<&str>> {
    let bytes = sql.as_bytes();
    let mut words = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let byte = bytes[index];
        index += 1;
        match byte {
            b if b.is_ascii_whitespace() => continue,
            b'-' if bytes.get(index) == Some(&b'-') => {
                index = sql[index..]
                    .find('\n')
                    .map_or(bytes.len(), |end| index + end);
                continue;
            }
            b'/' if bytes.get(index) == Some(&b'*') => {
                let end = sql[index + 1..].find("*/");
                index = end.map_or(bytes.len(), |end| index + end + 3);
                continue;
            }
            b'\'' | b'"' | b'`' | b'[' => {
                let end = if byte == b'[' { b']' } else { byte };
                loop {
                    let current = *bytes.get(index).ok_or("unexpected table definition")?;
                    index += 1;
                    if current == end {
                        if end == b']' || bytes.get(index) != Some(&end) {
                            break;
                        }
                        index += 1;
                    }
                }
            }
            b if b.is_ascii_alphanumeric() || b == b'_' || b >= 128 => {
                while bytes.get(index).is_some_and(|b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || *b >= 128
                }) {
                    index += 1;
                }
            }
            _ => {}
        }
        words.push(&sql[start..index]);
    }
    Ok(words)
}

// These words as they stand in `sql`, of which each is a piece.
fn written<'a>(sql: &'a str, words: &[&str]) -> &'a str {
    let offset = |word: &str| word.as_ptr() as usize - sql.as_ptr() as usize;
    match (words.first(), words.last()) {
        (Some(first), Some(last)) => &sql[offset(first)..offset(last) + last.len()],
        _ => "",
    }
}

fn unquoted(word: &str) -> String {
    let end = match word.as_bytes().first() {
        Some(b'[') => "]",
        Some(b'"') => "\"",
        Some(b'`') => "`",
        _ => return word.to_owned(),
    };
    word[1..word.len() - 1].replace(&end.repeat(2), end)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

// Where the column constraint at `start` ends.
fn constraint_end(words: &[&str], start: usize) -> DatabaseResult<usize> {
    let is = |place: usize, word: &str| at(words, place, &[word]);
    let conflict = |place: usize| {
        place
            + if at(words, place, &["ON", "CONFLICT"]) {
                3
            } else {
                0
            }
    };
    let end = match words[start].to_ascii_uppercase().as_str() {
        "CONSTRAINT" if start + 2 < words.len() => constraint_end(words, start + 2)?,
        "PRIMARY" => {
            let end = start + 2;
            let end = conflict(end + usize::from(is(end, "ASC") || is(end, "DESC")));
            end + usize::from(is(end, "AUTOINCREMENT"))
        }
        "NOT" if is(start + 1, "NULL") => conflict(start + 2),
        "NULL" | "UNIQUE" => conflict(start + 1),
        "CHECK" => close(words, start + 1)? + 1,
        "DEFAULT" if is(start + 1, "(") => close(words, start + 1)? + 1,
        "DEFAULT" => {
            let mut end = start + 2 + usize::from(is(start + 1, "-") || is(start + 1, "+"));
            // A number is several words here: 0.5, 1e-3.
            while end < words.len()
                && (is(end, ".")
                    || is(end - 1, ".")
                    || (is(end, "-") || is(end, "+")) && words[end - 1].ends_with(['e', 'E'])
                    || matches!(words[end - 1], "-" | "+"))
            {
                end += 1;
            }
            end
        }
        "COLLATE" => start + 2,
        "REFERENCES" => {
            let mut end = start + 2;
            if is(end, "(") {
                end = close(words, end)? + 1;
            }
            loop {
                end += if is(end, "ON") && (is(end + 2, "SET") || is(end + 2, "NO")) {
                    4
                } else if is(end, "ON") {
                    3
                } else if is(end, "MATCH") || is(end, "INITIALLY") {
                    2
                } else if at(words, end, &["NOT", "DEFERRABLE"]) {
                    2
                } else if is(end, "DEFERRABLE") {
                    1
                } else {
                    break end;
                };
            }
        }
        _ => return Err("use a plain column: a type, NULL, DEFAULT, CHECK and COLLATE".into()),
    };
    if end > words.len() {
        return Err("unfinished column definition".into());
    }
    Ok(end)
}

/// A column's definition, taken apart.
struct Column<'a> {
    kind: &'a [&'a str],
    constraints: Vec<&'a [&'a str]>,
}

impl<'a> Column<'a> {
    fn new(words: &'a [&'a str]) -> DatabaseResult<Self> {
        let starts = [
            "CONSTRAINT",
            "PRIMARY",
            "NOT",
            "NULL",
            "UNIQUE",
            "CHECK",
            "DEFAULT",
            "COLLATE",
            "REFERENCES",
            "GENERATED",
            "AS",
        ];
        let kind = (1..words.len())
            .find(|&place| starts.iter().any(|word| at(words, place, &[word])))
            .unwrap_or(words.len());
        let mut constraints = Vec::new();
        let mut place = kind;
        while place < words.len() {
            let end = constraint_end(words, place)?;
            constraints.push(&words[place..end]);
            place = end;
        }
        Ok(Self {
            kind: &words[1..kind],
            constraints,
        })
    }

    fn find(&self, word: &str) -> Option<&'a [&'a str]> {
        let named =
            |c: &[&str]| at(c, 0, &[word]) || at(c, 0, &["CONSTRAINT"]) && at(c, 2, &[word]);
        self.constraints.iter().copied().find(|c| named(c))
    }

    /// How values are kept and compared: the type and the collation.
    fn store(&self) -> (String, String) {
        let kind = match plain(self.kind).as_str() {
            "INTEGER" => "INT".into(),
            "TIMESTAMP TEXT" => "DATETIME TEXT".into(),
            kind => kind.to_owned(),
        };
        (kind, self.find("COLLATE").map(plain).unwrap_or_default())
    }

    /// Equal for two spellings of the same column.
    fn meaning(&self) -> BTreeSet<String> {
        let mut all: BTreeSet<_> = self.constraints.iter().map(|c| plain(c)).collect();
        all.remove("NULL");
        all.remove("DEFAULT NULL");
        if self.find("PRIMARY").is_some() {
            all.remove("NOT NULL");
        }
        all.insert(format!("TYPE {}", plain(self.kind)));
        all
    }
}

// Without what doesn't matter: case and quotes, but for a string's.
fn plain(words: &[&str]) -> String {
    let word = |word: &&str| match word.starts_with('\'') {
        true => (*word).to_owned(),
        false => unquoted(word).to_ascii_uppercase(),
    };
    words.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// A column or a constraint of the table that is written again.
struct Field {
    /// None for a constraint.
    column: Option<String>,
    sql: String,
    convert: Option<Kind>,
}

fn list(db: &Connection, sql: &str, column: usize) -> DatabaseResult<Vec<String>> {
    db.prepare(sql)
        .and_then(|mut found| found.query_map([], |row| row.get(column))?.collect())
        .map_err(err)
}

// The columns of `table` that a foreign key ties to another column, on either
// end of it.
fn linked(db: &Connection, table: &str, key: &[String]) -> DatabaseResult<BTreeSet<String>> {
    let mut linked = BTreeSet::new();
    for from in list(
        db,
        "SELECT name FROM main.sqlite_master WHERE type='table'",
        0,
    )? {
        let links = db
            .prepare(&format!("PRAGMA main.foreign_key_list({})", quoted(&from)))
            .and_then(|mut found| {
                found
                    .query_map([], |row| {
                        Ok((row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
                    })?
                    .collect::<Result<Vec<(u32, String, String, Option<String>)>, _>>()
            })
            .map_err(err)?;
        for (place, to, column, target) in links {
            if from.eq_ignore_ascii_case(table) {
                linked.insert(column.to_ascii_lowercase());
            }
            if to.eq_ignore_ascii_case(table) {
                // No target is the primary key.
                let target = target.or_else(|| key.get(place as usize).cloned());
                linked.extend(target.map(|column| column.to_ascii_lowercase()));
            }
        }
    }
    Ok(linked)
}

/// Makes these changes, all in one rewrite. Writes nothing when each column is
/// already as asked: scripts repeat such a statement at every start.
pub(super) fn apply(db: &Connection, table: &str, changes: &[Change]) -> DatabaseResult<()> {
    if !has_table(db, table)? {
        return Err(format!("no such table: {table}"));
    }
    let mut wanted = Vec::new();
    for change in changes {
        let Change { column, name, .. } = change;
        if !has_column(db, table, column)? {
            if change.conditional {
                continue;
            }
            return Err(format!("no such column: {table}.{column}"));
        }
        if column != name {
            // SQLite renames it in every key and in other tables' links, too.
            let sql = format!("ALTER TABLE main.{table} RENAME COLUMN {column} TO {name}");
            db.execute(&sql, []).map_err(err)?;
        }
        wanted.push(change);
    }
    let (table, sql): (String, String) = db
        .query_row(
            "SELECT name, sql FROM main.sqlite_master WHERE type='table' AND name=? COLLATE NOCASE",
            [table],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(err)?;
    let tokens = words(&sql)?;
    let open = tokens.iter().position(|word| *word == "(");
    let open = open.ok_or("unexpected table definition")?;
    let end = close(&tokens, open)?;
    let mut fields = Vec::new();
    for words in parts(&tokens[open + 1..end])? {
        let constraint = ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"]
            .iter()
            .any(|word| at(words, 0, &[word]));
        fields.push(Field {
            column: (!constraint).then(|| unquoted(words[0])),
            sql: written(&sql, words).to_owned(),
            convert: None,
        });
    }
    let before: Vec<String> = fields.iter().map(|field| field.sql.clone()).collect();
    for change in wanted {
        modify(db, &table, &mut fields, change)?;
    }
    if fields.iter().map(|field| &field.sql).eq(&before)
        && fields.iter().all(|field| field.convert.is_none())
    {
        return Ok(());
    }
    // Dropping the table takes them with it. Only the owner's own tools make one.
    if db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='trigger' AND tbl_name=? COLLATE NOCASE)",
            [&table],
            |row| row.get(0),
        )
        .map_err(err)?
    {
        return Err("drop the table's triggers before MODIFY or CHANGE".into());
    }
    let tail = written(&sql, &tokens[end + 1..]);
    // The pragma does nothing inside a transaction, this does. Dropping the old
    // table would otherwise delete the rows that point at it.
    let enforced = db.db_config(FOREIGN_KEYS).map_err(err)?;
    db.set_db_config(FOREIGN_KEYS, false).map_err(err)?;
    let result = replace(db, &table, &fields, tail);
    db.set_db_config(FOREIGN_KEYS, enforced).map_err(err)?;
    result
}

// Puts one change into the list of fields.
fn modify(
    db: &Connection,
    table: &str,
    fields: &mut Vec<Field>,
    change: &Change,
) -> DatabaseResult<()> {
    let name = &change.name;
    let find = |fields: &[Field], name: &str| {
        fields.iter().position(|field| {
            field
                .column
                .as_ref()
                .is_some_and(|column| column.eq_ignore_ascii_case(name))
        })
    };
    let place = find(fields, name).ok_or("unexpected table definition")?;
    let old_sql = fields[place].sql.clone();
    let old_words = words(&old_sql)?;
    let old = Column::new(&old_words)?;
    let mut key = db
        .prepare(&format!("PRAGMA main.table_info({})", quoted(table)))
        .and_then(|mut found| {
            found
                .query_map([], |row| Ok((row.get(5)?, row.get(1)?)))?
                .collect::<Result<Vec<(i64, String)>, _>>()
        })
        .map_err(err)?;
    key.retain(|(place, _)| *place > 0);
    key.sort();
    let key: Vec<String> = key.into_iter().map(|(_, column)| column).collect();
    if change.primary && !key.is_empty() {
        return Err("the table has a primary key already; leave PRIMARY KEY out".into());
    }
    let alone = matches!(&key[..], [only] if only.eq_ignore_ascii_case(name));
    if change.counts && !change.primary && !alone {
        return Err("AUTO_INCREMENT needs the table's own primary key column".into());
    }

    // A column's keys and links are not part of what MODIFY replaces.
    let mut sql = change.definition.trim_end().to_owned();
    if old.find("PRIMARY").is_some() && !change.counts {
        sql.push_str(" PRIMARY KEY NOT NULL");
    }
    let asked = words(&change.definition)?;
    let asked = Column::new(&asked)?;
    if let Some(link) = asked.find("REFERENCES")
        && !old
            .find("REFERENCES")
            .is_some_and(|old| plain(old) == plain(link))
    {
        return Err("put a foreign key in CREATE TABLE, it can't be added later".into());
    }
    for word in ["UNIQUE", "REFERENCES"] {
        if let Some(kept) = old.find(word)
            && asked.find(word).is_none()
        {
            sql.push(' ');
            sql.push_str(written(&old_sql, kept));
        }
    }
    let new_words = words(&sql)?;
    let new = Column::new(&new_words)?;

    let convert = if change.kind == Kind::Date {
        // SQLite's table doesn't tell a DATE from a text.
        let differs = format!(
            "SELECT EXISTS(SELECT 1 FROM main.{} WHERE mysql_convert(0, {1}) IS NOT {1})",
            quoted(table),
            quoted(name)
        );
        converting(db, vec![(name.clone(), change.kind)], || {
            db.query_row(&differs, [], |row| row.get(0))
        })?
    } else {
        old.store().0 != new.store().0
    };
    if (convert || old.store() != new.store())
        && linked(db, table, &key)?.contains(&name.to_ascii_lowercase())
    {
        return Err(format!(
            "{name} is part of a foreign key: its type and collation have to stay"
        ));
    }
    if convert {
        fields[place].convert = Some(match change.kind {
            Kind::Integer if old.store().0 == "NUMERIC" => Kind::IntegerOfDecimal,
            kind => kind,
        });
    }
    if old.meaning() != new.meaning() {
        fields[place].sql = sql;
        if change.counts {
            // SQLite counts only a key written with its column.
            let apart = [
                format!("PRIMARY KEY ( {name} )").to_ascii_uppercase(),
                format!("CHECK ( {name} IS NOT NULL )").to_ascii_uppercase(),
            ];
            let mut kept = Vec::new();
            for field in fields.drain(..) {
                let words = words(&field.sql)?;
                let named = if at(&words, 0, &["CONSTRAINT"]) { 2 } else { 0 };
                if field.column.is_some() || !apart.contains(&plain(&words[named..])) {
                    kept.push(field);
                }
            }
            *fields = kept;
        }
    }
    if let Some(to) = &change.place {
        let place = find(fields, name).ok_or("unexpected table definition")?;
        let field = fields.remove(place);
        let to = match to {
            Place::First => 0,
            Place::After(column) => {
                1 + find(fields, column).ok_or_else(|| format!("no such column: {column}"))?
            }
        };
        fields.insert(to, field);
    }
    Ok(())
}

// Runs `work` with `mysql_convert(place, value)` there for it: the value for the
// column at that place. Scripts never see it.
fn converting<T>(
    db: &Connection,
    columns: Vec<(String, Kind)>,
    work: impl FnOnce() -> rusqlite::Result<T>,
) -> DatabaseResult<T> {
    let function = move |call: &mut rusqlite::functions::Context| {
        let (column, kind) = &columns[call.get::<u32>(0)? as usize];
        kind.convert(call.get(1)?).ok_or_else(|| {
            let why = format!("a value in {column} does not fit its new type");
            rusqlite::Error::UserFunctionError(why.into())
        })
    };
    db.create_scalar_function("mysql_convert", 2, FunctionFlags::SQLITE_UTF8, function)
        .map_err(err)?;
    let result = work().map_err(err);
    db.remove_function("mysql_convert", 2).map_err(err)?;
    result
}

fn replace(db: &Connection, table: &str, fields: &[Field], tail: &str) -> DatabaseResult<()> {
    let run = |sql: &str| db.execute(sql, []).map_err(err);
    let indexes = db
        .prepare("SELECT sql FROM main.sqlite_master WHERE type='index' AND sql IS NOT NULL AND tbl_name=? COLLATE NOCASE ORDER BY rowid")
        .and_then(|mut found| {
            found
                .query_map([table], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()
        })
        .map_err(err)?;
    let counted = has_table(db, "sqlite_sequence")?;
    let last: Option<i64> = if counted {
        db.query_row(
            "SELECT max(seq) FROM main.sqlite_sequence WHERE name=? COLLATE NOCASE",
            [table],
            |row| row.get(0),
        )
        .map_err(err)?
    } else {
        None
    };
    let (old, copy) = (quoted(table), format!("mysql_rebuild_{table}"));
    let new = quoted(&copy);
    let definitions: Vec<_> = fields.iter().map(|field| field.sql.as_str()).collect();
    let create = format!(
        "CREATE TABLE main.{new} ({}\n) {tail}",
        definitions.join(", ")
    );
    run(&create)?;
    let mut converted = Vec::new();
    let mut names = Vec::new();
    let mut values = Vec::new();
    // A generated column is not listed, and takes no value.
    let there = list(db, &format!("PRAGMA main.table_info({old})"), 1)?;
    for field in fields {
        let Some(column) = field
            .column
            .as_ref()
            .filter(|column| there.contains(column))
        else {
            continue;
        };
        let name = quoted(column);
        values.push(match field.convert {
            Some(kind) => {
                converted.push((column.clone(), kind));
                format!("mysql_convert({}, {name})", converted.len() - 1)
            }
            None => name.clone(),
        });
        names.push(name);
    }
    // In the order they were put in, whatever index SQLite would read. A table
    // WITHOUT ROWID has its key for that.
    let order = match db.prepare(&format!("SELECT rowid FROM main.{old}")) {
        Ok(_) => " ORDER BY rowid",
        Err(_) => "",
    };
    let rows = format!(
        "INSERT INTO main.{new} ({}) SELECT {} FROM main.{old}{order}",
        names.join(", "),
        values.join(", ")
    );
    converting(db, converted, || db.execute(&rows, [])).map_err(|why| why.replace(&copy, table))?;
    run(&format!("DROP TABLE main.{old}"))?;
    run(&format!("ALTER TABLE main.{new} RENAME TO {old}"))?;
    for index in &indexes {
        run(index)?;
    }
    // The counter goes on from the highest number there was, not from the
    // highest row there is.
    if let Some(last) = last
        && counter_column(&create).is_some()
    {
        set_sequence(db, table, Some(last.max(0).saturating_add(1)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::Kind;

    fn open() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        harden(&db).unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON; BEGIN").unwrap();
        db.authorizer(Some(authorize)).unwrap();
        db
    }

    // These statements in turn, with `; ` between them.
    fn run(db: &Connection, sql: &str) -> DatabaseResult<Answer> {
        let settings = Settings::default();
        let mut last = Answer::Committed;
        for sql in sql.split("; ") {
            let query = Query {
                mysql: true,
                kind: "query".into(),
                sql: sql.into(),
                params: Default::default(),
            };
            last = run_query(db, &settings, &query, false, &mut Expansion::new(&settings))?;
        }
        Ok(last)
    }

    fn rows(db: &Connection, sql: &str) -> Vec<Vec<String>> {
        let Answer::Rows(rows) = run(db, sql).unwrap() else {
            panic!("rows")
        };
        let text = |cell| match cell {
            Cell::Plain(SqlValue::Null) => "NULL".into(),
            Cell::Plain(SqlValue::Integer(n)) => n.to_string(),
            Cell::Plain(SqlValue::Real(n)) => n.to_string(),
            Cell::Plain(SqlValue::Text(text)) => text,
            _ => panic!("cell"),
        };
        let row = |row: Vec<(String, Cell)>| row.into_iter().map(|(_, cell)| text(cell)).collect();
        rows.into_iter().map(row).collect()
    }

    // Table t: its columns as `name[!][=default][+]`, for NOT NULL and
    // AUTO_INCREMENT, its rows as they are stored, and its keys.
    fn table(db: &Connection) -> String {
        let columns = rows(db, "SHOW COLUMNS FROM t").into_iter().map(|c| {
            let not_null = if c[2] == "NO" { "!" } else { "" };
            let default = if c[4] == "NULL" {
                String::new()
            } else {
                format!("={}", c[4])
            };
            let counts = if c[5] == "auto_increment" { "+" } else { "" };
            format!("{}{not_null}{default}{counts}", c[0])
        });
        let columns = columns.collect::<Vec<_>>().join(", ");
        // || '' keeps the reader from turning dates into numbers.
        let names = rows(db, "SHOW COLUMNS FROM t")
            .into_iter()
            .map(|c| format!("IFNULL({0}, 'NULL') AS {0}", c[0]));
        let names = names.collect::<Vec<_>>().join(", ");
        let stored = rows(db, &format!("SELECT {names} FROM t"))
            .into_iter()
            .map(|row| row.join(" "));
        let stored = stored.collect::<Vec<_>>().join("; ");
        let mut keys = BTreeMap::<String, Vec<String>>::new();
        for key in rows(db, "SHOW INDEX FROM t") {
            let unique = if key[1] == "0" { "*" } else { "" };
            keys.entry(key[2].clone() + unique)
                .or_default()
                .push(key[4].clone());
        }
        let keys = keys
            .iter()
            .map(|(name, columns)| format!("{name} ({})", columns.join(" ")));
        format!(
            "{columns} | {stored} | {}",
            keys.collect::<Vec<_>>().join(", ")
        )
    }

    const PLAIN: &str = "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, x VARCHAR(20) NOT NULL DEFAULT 'a', n INT, KEY kx (x), UNIQUE KEY un (n)); INSERT INTO t VALUES (3, 'b', 5), (4, 'c', 6)";

    /// Each table is MariaDB's after the same statements.
    #[test]
    fn a_changed_column_is_as_mysql_leaves_it() {
        for (change, wanted) in [
            // PLAIN
            (
                "MODIFY x VARCHAR(40)",
                "id!+, x, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY COLUMN `x` TEXT NULL",
                "id!+, x, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY x VARCHAR(40) NOT NULL DEFAULT 'z' COMMENT 'why'",
                "id!+, x!=z, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY n BIGINT NOT NULL",
                "id!+, x!=a, n! | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY n INT NOT NULL DEFAULT 9, MODIFY x VARCHAR(9)",
                "id!+, x, n!=9 | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY n VARCHAR(20)",
                "id!+, x!=a, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY id BIGINT NOT NULL AUTO_INCREMENT",
                "id!+, x!=a, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY id BIGINT",
                "id!, x!=a, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY n INT AFTER id",
                "id!+, n, x!=a | 3 5 b; 4 6 c | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY COLUMN n INT FIRST",
                "n, id!+, x!=a | 5 3 b; 6 4 c | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY id INT AUTO_INCREMENT AFTER n",
                "x!=a, n, id!+ | b 5 3; c 6 4 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "ADD COLUMN z INT, MODIFY n INT AFTER z",
                "id!+, x!=a, z, n | 3 b NULL 5; 4 c NULL 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY COLUMN IF EXISTS nope INT",
                "id!+, x!=a, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "MODIFY IF EXISTS n BIGINT NOT NULL",
                "id!+, x!=a, n! | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "CHANGE n m BIGINT NOT NULL",
                "id!+, x!=a, m! | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (m)",
            ),
            (
                "CHANGE COLUMN n n INT NOT NULL",
                "id!+, x!=a, n! | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "CHANGE COLUMN x y VARCHAR(5) FIRST",
                "y, id!+, n | b 3 5; c 4 6 | PRIMARY* (id), kx (y), un* (n)",
            ),
            (
                "CHANGE `n` `N` INT",
                "id!+, x!=a, N | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (N)",
            ),
            (
                "CHANGE id pk INT AUTO_INCREMENT",
                "pk!+, x!=a, n | 3 b 5; 4 c 6 | PRIMARY* (pk), kx (x), un* (n)",
            ),
            (
                "CHANGE COLUMN IF EXISTS nope q INT",
                "id!+, x!=a, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            // END
        ] {
            let db = open();
            run(&db, PLAIN).unwrap();
            run(&db, &format!("ALTER TABLE t {change}"))
                .unwrap_or_else(|why| panic!("{change}: {why}"));
            assert_eq!(table(&db), wanted, "{change}");
        }
        for (sql, wanted) in [
            // WHOLE
            (
                "CREATE TABLE t (id INT NOT NULL, x INT); INSERT INTO t VALUES (3, 1), (9, 2); ALTER TABLE t MODIFY id INT NOT NULL AUTO_INCREMENT PRIMARY KEY; INSERT INTO t (x) VALUES (3)",
                "id!+, x | 3 1; 9 2; 10 3 | PRIMARY* (id)",
            ),
            (
                "CREATE TABLE t (id INT NOT NULL, x INT, PRIMARY KEY (id)); INSERT INTO t VALUES (3, 1); ALTER TABLE t MODIFY `id` int(11) NOT NULL AUTO_INCREMENT, AUTO_INCREMENT=40; INSERT INTO t (x) VALUES (3)",
                "id!+, x | 3 1; 40 3 | PRIMARY* (id)",
            ),
            (
                "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, x INT); INSERT INTO t VALUES (3, 1), (9, 2); DELETE FROM t WHERE id = 9; ALTER TABLE t MODIFY x BIGINT NOT NULL; INSERT INTO t (x) VALUES (3)",
                "id!+, x! | 3 1; 10 3 | PRIMARY* (id)",
            ),
            (
                "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, x INT); INSERT INTO t VALUES (3, 1), (9, 2); DELETE FROM t WHERE id = 9; ALTER TABLE t MODIFY id INT AUTO_INCREMENT, AUTO_INCREMENT = 1; INSERT INTO t (x) VALUES (3)",
                "id!+, x | 3 1; 4 3 | PRIMARY* (id)",
            ),
            (
                "CREATE TABLE t (a INT, b INT, x INT, PRIMARY KEY (a, b)); INSERT INTO t VALUES (1, 2, 3), (2, 1, 1); ALTER TABLE t MODIFY x VARCHAR(5) FIRST",
                "x, a!, b! | 3 1 2; 1 2 1 | PRIMARY* (a b)",
            ),
            (
                "CREATE TABLE t (id INT, x INT, y INT); INSERT INTO t VALUES (3, 1, 4), (1, 2, 5), (2, 0, 6); CREATE INDEX every ON t (x, id, y); ALTER TABLE t MODIFY y INT NOT NULL; DROP INDEX every ON t",
                "id, x, y! | 3 1 4; 1 2 5; 2 0 6 | ",
            ),
            (
                "CREATE TABLE t (id INT, x VARCHAR(40) DEFAULT 'it''s, (a) ''x'' INT', y INT); INSERT INTO t (id) VALUES (1); ALTER TABLE t MODIFY y INT AFTER id",
                "id, y, x=it's, (a) 'x' INT | 1 NULL it's, (a) 'x' INT | ",
            ),
            (
                "CREATE TABLE t (id INT, x VARCHAR(30)); INSERT INTO t VALUES (1, '5'), (2, ' 7 '), (3, NULL), (4, '-3'); ALTER TABLE t MODIFY x INT",
                "id, x | 1 5; 2 7; 3 NULL; 4 -3 | ",
            ),
            (
                "CREATE TABLE t (id INT, x DOUBLE); INSERT INTO t VALUES (1, 1.5), (2, -1.5), (3, 0.4), (4, 7), (5, NULL); ALTER TABLE t MODIFY x INT",
                "id, x | 1 2; 2 -2; 3 0; 4 7; 5 NULL | ",
            ),
            (
                "CREATE TABLE t (id INT, x DOUBLE); INSERT INTO t VALUES (1, 12.3456), (2, 3), (3, -0.128); ALTER TABLE t MODIFY x DECIMAL(10,2) NOT NULL DEFAULT 0.5",
                "id, x!=0.5 | 1 12.35; 2 3; 3 -0.13 | ",
            ),
            (
                "CREATE TABLE t (id INT, x VARCHAR(30)); INSERT INTO t VALUES (1, '12.3456'), (2, '3'); ALTER TABLE t MODIFY x DECIMAL(10,1)",
                "id, x | 1 12.3; 2 3 | ",
            ),
            (
                "CREATE TABLE t (id INT, x DOUBLE); INSERT INTO t VALUES (1, 5), (2, 2.5); ALTER TABLE t MODIFY x VARCHAR(20)",
                "id, x | 1 5; 2 2.5 | ",
            ),
            (
                "CREATE TABLE t (id INT, x VARCHAR(30)); INSERT INTO t VALUES (1, '2024-05-01 10:11:12'), (2, '2024-05-01'), (3, NULL); ALTER TABLE t MODIFY x DATETIME",
                "id, x | 1 2024-05-01 10:11:12; 2 2024-05-01 00:00:00; 3 NULL | ",
            ),
            (
                "CREATE TABLE t (id INT, x VARCHAR(30)); INSERT INTO t VALUES (1, '2024-05-01 10:11:12'), (2, '2024-05-02'); ALTER TABLE t MODIFY x DATE",
                "id, x | 1 2024-05-01; 2 2024-05-02 | ",
            ),
            (
                "CREATE TABLE t (id INT, x DATETIME); INSERT INTO t VALUES (1, '2024-05-01 10:11:12'); ALTER TABLE t MODIFY x DATE",
                "id, x | 1 2024-05-01 | ",
            ),
            (
                "CREATE TABLE t (id INT, x DATETIME); INSERT INTO t VALUES (1, '2024-05-01 10:11:12'); ALTER TABLE t MODIFY x VARCHAR(30)",
                "id, x | 1 2024-05-01 10:11:12 | ",
            ),
            (
                "CREATE TABLE t (id INT, x VARCHAR(30)); INSERT INTO t VALUES (1, 'a'), (2, NULL); ALTER TABLE t MODIFY x ENUM('a','b') DEFAULT 'b'",
                "id, x=b | 1 a; 2 NULL | ",
            ),
            (
                "CREATE TABLE t (id INT, x ENUM('a','b')); INSERT INTO t VALUES (1, 'a'); ALTER TABLE t MODIFY x ENUM('a','b','c'); INSERT INTO t VALUES (2, 'c')",
                "id, x | 1 a; 2 c | ",
            ),
            // END
        ] {
            let db = open();
            run(&db, sql).unwrap_or_else(|why| panic!("{sql}: {why}"));
            assert_eq!(table(&db), wanted, "{sql}");
        }
    }

    /// MariaDB refuses these too, and none leaves anything behind.
    #[test]
    fn a_change_that_does_not_fit_is_refused() {
        for (values, change) in [
            // REFUSED
            ("'5', 1", "MODIFY nope INT"),
            ("'5', 1", "MODIFY n INT AFTER nope"),
            ("'5', 1", "MODIFY n INT AFTER n"),
            ("'5', 1", "CHANGE n x INT"),
            ("'5', 1", "MODIFY id INT PRIMARY KEY"),
            ("'5', 1", "MODIFY n INT AUTO_INCREMENT"),
            ("'5', 1", "MODIFY (x INT)"),
            ("'5', 1", "MODIFY x"),
            ("'5', 1", "MODIFY"),
            ("'5', 1", "CHANGE n"),
            ("'5', NULL", "MODIFY n INT NOT NULL"),
            ("'5', NULL", "MODIFY n INT NOT NULL DEFAULT 4"),
            ("'5', -1", "MODIFY n INT UNSIGNED"),
            ("'abc', 1", "MODIFY x INT"),
            ("'', 1", "MODIFY x INT"),
            ("'1.5', 1", "MODIFY x INT"),
            ("'7x', 1", "MODIFY x DECIMAL(10,2)"),
            ("'abc', 1", "MODIFY x FLOAT"),
            ("'nope', 1", "MODIFY x DATETIME"),
            ("'2024-02-30', 1", "MODIFY x DATE"),
            ("'now', 1", "MODIFY x DATETIME"),
            ("'z', 1", "MODIFY x ENUM('a','b')"),
            // END
        ] {
            let db = open();
            run(&db, &format!("CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, x VARCHAR(20), n INT); INSERT INTO t (x, n) VALUES ({values})")).unwrap();
            assert!(
                run(&db, &format!("ALTER TABLE t {change}")).is_err(),
                "{change}"
            );
        }
    }

    /// The table is written again, and no row that points at it may go with the
    /// old one.
    #[test]
    fn linked_rows_stay_and_are_still_linked() {
        let db = open();
        run(&db, "CREATE TABLE t (id INT PRIMARY KEY, license VARCHAR(60) COLLATE utf8mb4_bin, boss INT, UNIQUE KEY by_license (license), FOREIGN KEY (boss) REFERENCES t (id) ON DELETE CASCADE); \
            CREATE TABLE cars (id INT, owner INT, license VARCHAR(60), FOREIGN KEY (owner) REFERENCES t (id) ON DELETE CASCADE, FOREIGN KEY (license) REFERENCES t (license) ON DELETE SET NULL); \
            INSERT INTO t VALUES (1, 'a', NULL), (2, 'b', 1); INSERT INTO cars VALUES (10, 1, 'a'), (20, 2, 'b')").unwrap();
        run(&db, "ALTER TABLE t MODIFY id BIGINT NOT NULL, MODIFY license VARCHAR(80) COLLATE utf8mb4_bin NOT NULL, MODIFY boss INT FIRST").unwrap();
        let cars = || rows(&db, "SELECT id, owner, license FROM cars");
        assert_eq!(cars(), [["10", "1", "a"], ["20", "2", "b"]]);
        assert_eq!(
            rows(&db, "SELECT * FROM t"),
            [["NULL", "1", "a"], ["1", "2", "b"]]
        );
        // Another type could part them.
        for change in [
            "t MODIFY id VARCHAR(20)",
            "t MODIFY license VARCHAR(60) NOT NULL",
            "t MODIFY boss VARCHAR(20)",
            "cars MODIFY owner VARCHAR(20)",
        ] {
            let why = run(&db, &format!("ALTER TABLE {change}")).err().unwrap();
            assert!(why.contains("foreign key"), "{change}: {why}");
        }
        assert!(run(&db, "INSERT INTO cars VALUES (30, 3, 'a')").is_err());
        run(
            &db,
            "ALTER TABLE t CHANGE id cid BIGINT NOT NULL DEFAULT 0; DELETE FROM t WHERE cid = 1",
        )
        .unwrap();
        assert_eq!(rows(&db, "SELECT * FROM t"), Vec::<Vec<String>>::new());
        assert_eq!(cars(), Vec::<Vec<String>>::new());
    }

    /// What doesn't change the column writes nothing: scripts repeat such a line
    /// at every start.
    #[test]
    fn the_same_column_again_writes_nothing() {
        let db = open();
        run(&db, "CREATE TABLE `t` (`x` VARCHAR(20) DEFAULT 'a', n DECIMAL(10,2) NOT NULL); INSERT INTO t VALUES ('b', 1.234)").unwrap();
        let before = db.total_changes();
        run(
            &db,
            "ALTER TABLE t MODIFY COLUMN x LONGTEXT DEFAULT 'a', MODIFY `n` DECIMAL(8,1) NOT NULL",
        )
        .unwrap();
        assert_eq!(db.total_changes(), before);
        run(&db, "ALTER TABLE t MODIFY COLUMN x LONGTEXT DEFAULT 'A'").unwrap();
        assert!(db.total_changes() > before);
        assert_eq!(rows(&db, "SELECT * FROM t"), [["b", "1.234"]]);
    }

    /// Keys go on after the columns they are for, whatever the order written.
    #[test]
    fn other_changes_in_the_same_statement() {
        for (change, wanted) in [
            (
                "ADD INDEX km (m), CHANGE n m BIGINT",
                "id!+, x!=a, m | 3 b 5; 4 c 6 | PRIMARY* (id), km (m), kx (x), un* (m)",
            ),
            (
                "MODIFY x VARCHAR(9) UNIQUE",
                "id!+, x, n | 3 b 5; 4 c 6 | PRIMARY* (id), kx (x), un* (n), x* (x)",
            ),
            (
                "MODIFY n BIGINT AFTER z, ADD COLUMN z INT NOT NULL DEFAULT 7",
                "id!+, x!=a, z!=7, n | 3 b 7 5; 4 c 7 6 | PRIMARY* (id), kx (x), un* (n)",
            ),
            (
                "DROP COLUMN x, CHANGE n x INT NOT NULL, DROP INDEX kx",
                "id!+, x! | 3 5; 4 6 | PRIMARY* (id), un* (x)",
            ),
        ] {
            let db = open();
            run(&db, PLAIN).unwrap();
            run(&db, &format!("ALTER TABLE t {change}"))
                .unwrap_or_else(|why| panic!("{change}: {why}"));
            assert_eq!(table(&db), wanted, "{change}");
        }
        let db = open();
        run(&db, PLAIN).unwrap();
        run(&db, "ALTER TABLE t AUTO_INCREMENT = 40; INSERT INTO t (n) VALUES (1); ALTER TABLE t AUTO_INCREMENT = 0; INSERT INTO t (n) VALUES (2)").unwrap();
        assert_eq!(rows(&db, "SELECT max(id) FROM t"), [["41"]]);
        // From a DECIMAL a half goes up, from a DOUBLE to the even number.
        run(&db, "CREATE TABLE r (a DECIMAL(10,2), b DOUBLE); INSERT INTO r VALUES (2.5, 2.5); ALTER TABLE r MODIFY a INT, MODIFY b INT").unwrap();
        assert_eq!(rows(&db, "SELECT * FROM r"), [["3", "2"]]);
    }

    /// A table made with the native names, in SQLite's own words.
    #[test]
    fn what_the_translator_did_not_write_stays() {
        let db = open();
        db.execute_batch(
            "CREATE TABLE p (id INTEGER PRIMARY KEY);
             CREATE TABLE \"t\" ( -- the cars, (all) of them
               [a b] TEXT DEFAULT 'C:\\' UNIQUE, x /* , */ REAL DEFAULT -1.5e-3 CHECK (x < 9),
               p INT CONSTRAINT owner REFERENCES p (id) ON DELETE SET NULL ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED,
               twice AS (x * 2), code TEXT PRIMARY KEY, CHECK (code <> 'no')) WITHOUT ROWID;
             INSERT INTO p VALUES (1);
             INSERT INTO t VALUES ('one', 2.5, 1, 'k')",
        )
        .unwrap();
        run(
            &db,
            "ALTER TABLE t MODIFY x INT, MODIFY p BIGINT DEFAULT 1, CHANGE code word VARCHAR(9)",
        )
        .unwrap();
        assert_eq!(rows(&db, "SELECT * FROM t"), [["one", "2", "1", "4", "k"]]);
        assert!(run(&db, "INSERT INTO t (word) VALUES ('no')").is_err());
        run(&db, "INSERT INTO t (word) VALUES ('yes')").unwrap();
        assert_eq!(
            rows(&db, "SELECT * FROM t WHERE word = 'yes'"),
            [["C:\\", "NULL", "1", "NULL", "yes"]]
        );
        assert!(run(&db, "INSERT INTO t (`a b`, word) VALUES ('one', 'z')").is_err());
        assert!(run(&db, "ALTER TABLE t MODIFY twice INT").is_err());
        run(&db, "DELETE FROM p").unwrap();
        assert_eq!(rows(&db, "SELECT p FROM t"), [["NULL"], ["NULL"]]);
    }

    /// Foreign keys are off only while the table is written again.
    #[test]
    fn foreign_keys_are_on_again_after_a_refused_change() {
        let db = open();
        run(&db, "CREATE TABLE t (id INT PRIMARY KEY, x INT); CREATE TABLE c (t INT, FOREIGN KEY (t) REFERENCES t (id)); INSERT INTO t VALUES (1, NULL)").unwrap();
        let why = run(&db, "ALTER TABLE t MODIFY x INT NOT NULL")
            .err()
            .unwrap();
        assert!(why.contains("t.x") && !why.contains("rebuild"), "{why}");
        assert!(run(&db, "INSERT INTO c VALUES (2)").is_err());
        // The conversion is not left there for a script.
        assert!(run(&db, "SELECT mysql_convert(0, 1)").is_err());
    }

    fn run_file(root: &Path, statements: &[&str]) -> DatabaseResult<Answer> {
        let settings = Settings::default();
        let query = |sql: &&str| Query {
            mysql: true,
            kind: "query".into(),
            sql: (*sql).into(),
            params: Default::default(),
        };
        let ticket = Ticket {
            _admission: None,
            _write: None,
            owner: "cars".into(),
            transaction: false,
            at: Instant::now(),
            file: "cars.db".into(),
            queries: statements.iter().map(query).collect(),
            reply: mpsc::channel().0,
        };
        let mut db = super::super::open(root, &settings, &ticket)?;
        perform(&mut db, &settings, &ticket)
    }

    /// As the server runs it, on a file, where a refused change leaves nothing.
    #[test]
    fn a_file_keeps_its_rows_or_its_old_table() {
        let root = std::env::temp_dir().join(format!("sixm-rebuild-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let run = |statements: &[&str]| run_file(&root, statements);
        let shown = || {
            let Ok(Answer::Rows(rows)) =
                run(&["SELECT owners.*, cars.* FROM cars JOIN owners ON owner = owners.id"])
            else {
                panic!("rows")
            };
            let row = rows[0].iter().map(|(name, cell)| match cell {
                Cell::Plain(value) => format!("{name} {value:?}"),
                Cell::Flag(flag) => format!("{name} {flag}"),
            });
            (rows.len(), row.collect::<Vec<_>>().join(", "))
        };
        run(&[
            "CREATE TABLE owners (id INT AUTO_INCREMENT PRIMARY KEY, cash VARCHAR(20))",
            "CREATE TABLE cars (owner INT, plate VARCHAR(8), FOREIGN KEY (owner) REFERENCES owners (id) ON DELETE CASCADE)",
            "INSERT INTO owners (cash) VALUES ('5'), ('none')",
            "INSERT INTO cars VALUES (1, 'A')",
        ])
        .unwrap_or_else(|why| panic!("{why}"));
        let before = shown();
        let why = run(&["ALTER TABLE owners CHANGE cash money INT, ADD INDEX (money)"])
            .err()
            .unwrap();
        assert!(why.contains("money does not fit"), "{why}");
        assert_eq!(shown(), before);
        run(&[
            "DELETE FROM owners WHERE cash = 'none'",
            "ALTER TABLE owners CHANGE cash money INT, ADD INDEX (money)",
        ])
        .unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(
            shown(),
            (
                1,
                "id Integer(1), money Integer(5), owner Integer(1), plate Text(\"A\")".into()
            )
        );
        run(&["DELETE FROM owners"]).unwrap_or_else(|why| panic!("{why}"));
        assert!(matches!(run(&["SELECT * FROM cars"]), Ok(Answer::Rows(rows)) if rows.is_empty()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_garage_migration_preserves_rows_keys_and_the_next_id() {
        let root =
            std::env::temp_dir().join(format!("sixm-garage-migration-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let run = |statements: &[&str]| run_file(&root, statements);
        run(&[
            "CREATE TABLE drivers (id INT AUTO_INCREMENT PRIMARY KEY, balance VARCHAR(20), KEY balance_key (balance))",
            "CREATE TABLE garage (owner INT, plate VARCHAR(16) UNIQUE, FOREIGN KEY (owner) REFERENCES drivers (id) ON DELETE CASCADE)",
        ])
        .unwrap_or_else(|why| panic!("{why}"));
        let reopen = || Connection::open(root.join("db").join("cars.db")).unwrap();
        {
            let db = reopen();
            db.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
                 INSERT INTO drivers(balance) SELECT CAST(i AS TEXT) FROM n;
                 INSERT INTO garage(owner,plate) SELECT id, 'CAR' || id FROM drivers;
                 INSERT INTO drivers(id,balance) VALUES(15000,'invalid');",
            )
            .unwrap();
        }
        let change = "ALTER TABLE drivers CHANGE balance cash INT";
        let why = run(&[change]).err().unwrap();
        assert!(why.contains("does not fit"), "{why}");
        let scalar = |sql: &str| -> i64 { reopen().query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(
            scalar("SELECT count(*) FROM drivers WHERE balance='invalid'"),
            1
        );
        assert_eq!(scalar("SELECT count(*) FROM garage"), 10000);

        run(&["DELETE FROM drivers WHERE id=15000", change]).unwrap_or_else(|why| panic!("{why}"));
        for _ in 0..2 {
            run(&["ALTER TABLE drivers MODIFY cash INT"]).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(
                scalar(
                    "SELECT count(*) FROM drivers JOIN garage ON drivers.id=garage.owner WHERE cash=id AND typeof(cash)='integer' AND plate='CAR' || id"
                ),
                10000
            );
            assert_eq!(scalar("SELECT count(*) FROM pragma_foreign_key_check"), 0);
            assert_eq!(
                scalar(
                    "SELECT count(*) FROM pragma_index_list('drivers') AS i JOIN pragma_index_info(i.name) AS c WHERE c.name='cash'"
                ),
                1
            );
        }
        run(&["INSERT INTO drivers (cash) VALUES (45)"]).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(scalar("SELECT max(id) FROM drivers"), 15001);
        assert_eq!(scalar("SELECT count(*) FROM drivers"), 10001);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// `cargo test --release -p sixm-server --bin sixm-server rebuild_time -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn rebuild_time() {
        let db = open();
        run(
            &db,
            "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, x VARCHAR(20), y TEXT, KEY kx (x))",
        )
        .unwrap();
        db.execute_batch("INSERT INTO t (x, y) WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100000) SELECT i, hex(zeroblob(100)) FROM n").unwrap();
        let start = Instant::now();
        run(&db, "ALTER TABLE t MODIFY x INT").unwrap();
        println!("100000 rows: {:?}", start.elapsed());
    }

    #[test]
    fn values_are_converted_as_mysql_does() {
        let text = |s: &str| SqlValue::Text(s.into());
        for (kind, from, to) in [
            // As MariaDB 10.11 answers, but for the last one.
            (
                Kind::Decimal(2),
                SqlValue::Real(1.005),
                Some(SqlValue::Real(1.01)),
            ),
            (
                Kind::Decimal(2),
                SqlValue::Real(-2.675),
                Some(SqlValue::Real(-2.68)),
            ),
            (Kind::Decimal(0), text("2.5"), Some(SqlValue::Real(3.0))),
            (Kind::Decimal(2), text(".5"), Some(SqlValue::Real(0.5))),
            (
                Kind::Integer,
                text("9223372036854775807"),
                Some(SqlValue::Integer(i64::MAX)),
            ),
            (
                Kind::Integer,
                text("-9223372036854775808"),
                Some(SqlValue::Integer(i64::MIN)),
            ),
            (Kind::Integer, text("9223372036854775808"), None),
            (Kind::Integer, SqlValue::Real(1e19), None),
            (Kind::Integer, text("1e3"), None),
            (Kind::Integer, text("5.0"), None),
            (Kind::Integer, text("+5"), Some(SqlValue::Integer(5))),
            (
                Kind::Stamp(0),
                text("2024-05-01 10:11"),
                Some(text("2024-05-01 10:11:00")),
            ),
            (Kind::Stamp(0), text("2024-05-01T10:11:12Z"), None),
            (Kind::Real, text("1e3"), Some(SqlValue::Real(1000.0))),
            (Kind::Real, text("nan"), None),
            (Kind::Text, SqlValue::Real(0.1), Some(text("0.1"))),
            (Kind::Text, SqlValue::Real(1e300), Some(text("1e300"))),
            (
                Kind::Stamp(0),
                text("2024-05-01T10:11:12.75"),
                Some(text("2024-05-01 10:11:12")),
            ),
            (
                Kind::Stamp(3),
                text("2024-05-01 10:11:12.7512"),
                Some(text("2024-05-01 10:11:12.751")),
            ),
            (Kind::Stamp(0), text("2024-05-01 25:00:00"), None),
            // MariaDB reads this number as a date. It's more often a Unix time.
            (Kind::Stamp(0), SqlValue::Integer(20240501), None),
        ] {
            assert_eq!(kind.convert(from.clone()), to, "{from:?}");
        }
        // Not MySQL's: a number this long would silently be another one.
        assert_eq!(Kind::Decimal(2).convert(text("9007199254740993.5")), None);
        assert_eq!(Kind::Date.convert(SqlValue::Null), Some(SqlValue::Null));
    }
}
