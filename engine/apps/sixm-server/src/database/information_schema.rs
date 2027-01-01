//! MySQL's `information_schema.TABLES`, `COLUMNS` and `STATISTICS` for the
//! MySQL names (`MySQL.*`, `oxmysql`), read from this database's own schema.
//! The translator names each view a statement reads; here its rows are read
//! with the pragmas the authorizer allows and put in front of the statement as
//! a `WITH` of literal rows, so the script's own `WHERE`, `GROUP BY` and
//! subqueries run on them as SQL. `TABLE_SCHEMA` is `main`, which is what
//! `DATABASE()` gives.

use rusqlite::Connection;

pub(super) const TABLES: &str = "mysql_schema_tables";
pub(super) const COLUMNS: &str = "mysql_schema_columns";
pub(super) const STATISTICS: &str = "mysql_schema_statistics";

/// The view a name after `information_schema.` stands for, if it is one here.
pub(super) fn view(name: &str) -> Option<&'static str> {
    match name.to_ascii_uppercase().as_str() {
        "TABLES" => Some(TABLES),
        "COLUMNS" => Some(COLUMNS),
        "STATISTICS" => Some(STATISTICS),
        _ => None,
    }
}

/// At most this many rows of all views together, and this much SQL text.
const MOST_ROWS: usize = 100_000;
const MOST_TEXT: usize = 8 << 20;

fn text(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}
fn number(n: Option<i64>) -> String {
    n.map_or_else(|| "NULL".into(), |n| n.to_string())
}
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

struct Column {
    name: String,
    kind: String,
    not_null: bool,
    default: Option<String>,
    key: i64,
}
struct Index {
    name: String,
    unique: bool,
    columns: Vec<String>,
}
struct Table {
    name: String,
    view: bool,
    sql: Option<String>,
    columns: Vec<Column>,
    indexes: Vec<Index>,
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

fn read(db: &Connection, need_columns: bool) -> Result<Vec<Table>, String> {
    let mut tables = Vec::new();
    {
        let mut list = db
            .prepare(
                "SELECT name, type, sql FROM main.sqlite_master WHERE type IN ('table','view') \
                 AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
            )
            .map_err(err)?;
        let rows = list
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(err)?;
        for row in rows {
            let (name, kind, sql) = row.map_err(err)?;
            tables.push(Table {
                name,
                view: kind == "view",
                sql,
                columns: vec![],
                indexes: vec![],
            });
        }
    }
    if !need_columns {
        return Ok(tables);
    }
    for table in &mut tables {
        // A stale view may refer to a dropped table. It contributes no columns.
        let columns = (|| -> rusqlite::Result<Vec<Column>> {
            let mut info =
                db.prepare(&format!("PRAGMA main.table_info({})", quoted(&table.name)))?;
            info.query_map([], |r| {
                Ok(Column {
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    not_null: r.get(3)?,
                    default: r.get(4)?,
                    key: r.get(5)?,
                })
            })?
            .collect()
        })();
        table.columns = match columns {
            Ok(columns) => columns,
            Err(_) if table.view => continue,
            Err(e) => return Err(err(e)),
        };
        if table.view {
            continue;
        }
        let mut list = db
            .prepare(&format!("PRAGMA main.index_list({})", quoted(&table.name)))
            .map_err(err)?;
        let found = list
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        for (name, unique, origin) in found {
            // The key a table declares is its PRIMARY row, from table_info.
            if origin == "pk" {
                continue;
            }
            let mut info = db
                .prepare(&format!("PRAGMA main.index_info({})", quoted(&name)))
                .map_err(err)?;
            let columns = info
                .query_map([], |r| r.get::<_, Option<String>>(2))
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            // An index on an expression has no column to name.
            if columns.iter().any(Option::is_none) {
                continue;
            }
            table.indexes.push(Index {
                name: unscoped(&table.name, &name),
                unique,
                columns: columns.into_iter().flatten().collect(),
            });
        }
    }
    Ok(tables)
}

/// The name a script gave an index: the translator keeps it as
/// `mysql_<length>_<table>_<name>`, so names stay apart between tables.
pub(super) fn unscoped(table: &str, index: &str) -> String {
    let prefix = format!("mysql_{}_{}_", table.len(), table);
    // The statement may have written the table's name in another case.
    match index.split_at_checked(prefix.len()) {
        Some((start, name)) if start.eq_ignore_ascii_case(&prefix) => name.to_owned(),
        _ => index.to_owned(),
    }
}

/// MySQL's DATA_TYPE, CHARACTER_MAXIMUM_LENGTH, NUMERIC_PRECISION,
/// NUMERIC_SCALE and COLLATION_NAME for a declared type, as the translator
/// keeps it (`varchar(50)`, `decimal(10,2)`, `int`).
fn described(
    kind: &str,
) -> (
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<&'static str>,
) {
    let kind = kind.trim().to_ascii_lowercase();
    let base = kind.split(['(', ' ']).next().unwrap_or("").to_owned();
    let args: Vec<i64> = kind
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(inside, _)| {
            inside
                .split(',')
                .filter_map(|a| a.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default();
    let length = match base.as_str() {
        "char" | "varchar" | "binary" | "varbinary" => args.first().copied(),
        "tinytext" => Some(255),
        "text" => Some(65_535),
        "mediumtext" => Some(16_777_215),
        "longtext" => Some(4_294_967_295),
        _ => None,
    };
    let (precision, scale) = match base.as_str() {
        "decimal" | "numeric" => (
            Some(args.first().copied().unwrap_or(10)),
            Some(args.get(1).copied().unwrap_or(0)),
        ),
        _ => (None, None),
    };
    let collation = matches!(
        base.as_str(),
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set"
    )
    .then_some("utf8mb4_general_ci");
    (base, length, precision, scale, collation)
}

/// The default as MySQL shows it: the value, not SQLite's SQL text for it.
fn shown_default(default: &Option<String>) -> String {
    match default {
        Some(d) if !d.eq_ignore_ascii_case("NULL") => text(
            &d.strip_prefix('\'')
                .and_then(|d| d.strip_suffix('\''))
                .map_or_else(|| d.clone(), |d| d.replace("''", "'")),
        ),
        _ => "NULL".into(),
    }
}

fn cte(name: &str, columns: &[&str], rows: &[Vec<String>]) -> String {
    // Keep case-insensitive table and column lookup for every schema view.
    let nulls = vec!["NULL COLLATE NOCASE"; columns.len()].join(",");
    let mut sql = format!("{name}({}) AS (SELECT {nulls} WHERE 0", columns.join(","));
    if !rows.is_empty() {
        sql.push_str(" UNION ALL VALUES ");
        let lines: Vec<String> = rows.iter().map(|r| format!("({})", r.join(","))).collect();
        sql.push_str(&lines.join(","));
    }
    sql.push(')');
    sql
}

/// `sql` with the rows of `views` put in front of it as a `WITH`.
pub(super) fn with(db: &Connection, views: &[&'static str], sql: &str) -> Result<String, String> {
    let tables = read(db, views.contains(&STATISTICS) || views.contains(&COLUMNS))?;
    let mut parts = Vec::new();
    let mut count = 0;
    for &name in views {
        let mut rows = Vec::new();
        match name {
            TABLES => {
                for t in &tables {
                    rows.push(vec![
                        text("def"),
                        text("main"),
                        text(&t.name),
                        text(if t.view { "VIEW" } else { "BASE TABLE" }),
                        if t.view {
                            "NULL".into()
                        } else {
                            text("InnoDB")
                        },
                        if t.view {
                            "NULL".into()
                        } else {
                            text("utf8mb4_general_ci")
                        },
                    ]);
                }
                parts.push(cte(
                    name,
                    &[
                        "TABLE_CATALOG",
                        "TABLE_SCHEMA",
                        "TABLE_NAME",
                        "TABLE_TYPE",
                        "ENGINE",
                        "TABLE_COLLATION",
                    ],
                    &rows,
                ));
            }
            COLUMNS => {
                for t in &tables {
                    let counter = t.sql.as_deref().and_then(super::counter_column);
                    for (i, c) in t.columns.iter().enumerate() {
                        let (data, length, precision, scale, collation) = described(&c.kind);
                        let key = if c.key > 0 {
                            "PRI"
                        } else if t
                            .indexes
                            .iter()
                            .any(|x| x.unique && x.columns == [c.name.clone()])
                        {
                            "UNI"
                        } else if t.indexes.iter().any(|x| x.columns.first() == Some(&c.name)) {
                            "MUL"
                        } else {
                            ""
                        };
                        let counted = c.key > 0
                            && counter
                                .as_ref()
                                .is_some_and(|n| n.eq_ignore_ascii_case(&c.name));
                        rows.push(vec![
                            text("def"),
                            text("main"),
                            text(&t.name),
                            text(&c.name),
                            (i + 1).to_string(),
                            shown_default(&c.default),
                            text(if c.not_null || c.key > 0 { "NO" } else { "YES" }),
                            text(&data),
                            number(length),
                            number(precision),
                            number(scale),
                            collation.map_or_else(|| "NULL".into(), text),
                            text(&c.kind.to_ascii_lowercase()),
                            text(key),
                            text(if counted { "auto_increment" } else { "" }),
                        ]);
                    }
                }
                parts.push(cte(
                    name,
                    &[
                        "TABLE_CATALOG",
                        "TABLE_SCHEMA",
                        "TABLE_NAME",
                        "COLUMN_NAME",
                        "ORDINAL_POSITION",
                        "COLUMN_DEFAULT",
                        "IS_NULLABLE",
                        "DATA_TYPE",
                        "CHARACTER_MAXIMUM_LENGTH",
                        "NUMERIC_PRECISION",
                        "NUMERIC_SCALE",
                        "COLLATION_NAME",
                        "COLUMN_TYPE",
                        "COLUMN_KEY",
                        "EXTRA",
                    ],
                    &rows,
                ));
            }
            _ => {
                for t in tables.iter().filter(|t| !t.view) {
                    let mut keyed: Vec<&Column> = t.columns.iter().filter(|c| c.key > 0).collect();
                    keyed.sort_by_key(|c| c.key);
                    let primary = Index {
                        name: "PRIMARY".into(),
                        unique: true,
                        columns: keyed.iter().map(|c| c.name.clone()).collect(),
                    };
                    for index in std::iter::once(&primary).chain(&t.indexes) {
                        for (seq, column) in index.columns.iter().enumerate() {
                            let nullable = t
                                .columns
                                .iter()
                                .find(|c| &c.name == column)
                                .is_some_and(|c| !c.not_null && c.key == 0);
                            rows.push(vec![
                                text("def"),
                                text("main"),
                                text(&t.name),
                                if index.unique { "0" } else { "1" }.into(),
                                text("main"),
                                text(&index.name),
                                (seq + 1).to_string(),
                                text(column),
                                "NULL".into(),
                                text(if nullable { "YES" } else { "" }),
                                text("BTREE"),
                            ]);
                        }
                    }
                }
                parts.push(cte(
                    name,
                    &[
                        "TABLE_CATALOG",
                        "TABLE_SCHEMA",
                        "TABLE_NAME",
                        "NON_UNIQUE",
                        "INDEX_SCHEMA",
                        "INDEX_NAME",
                        "SEQ_IN_INDEX",
                        "COLUMN_NAME",
                        "SUB_PART",
                        "NULLABLE",
                        "INDEX_TYPE",
                    ],
                    &rows,
                ));
            }
        }
        count += rows.len();
        if count > MOST_ROWS {
            return Err("information_schema: too many tables and columns to read".into());
        }
    }
    let ctes = parts.join(", ");
    let statement = sql.trim_start();
    let words: Vec<&str> = statement.splitn(3, ' ').collect();
    let out = if words.len() == 3
        && words[0].eq_ignore_ascii_case("WITH")
        && words[1].eq_ignore_ascii_case("RECURSIVE")
    {
        format!("WITH RECURSIVE {ctes}, {}", words[2])
    } else if words
        .first()
        .is_some_and(|w| w.eq_ignore_ascii_case("WITH"))
    {
        format!("WITH {ctes}, {}", &statement[5..])
    } else {
        format!("WITH {ctes} {statement}")
    };
    if out.len() > MOST_TEXT {
        return Err("information_schema: too many tables and columns to read".into());
    }
    Ok(out)
}
