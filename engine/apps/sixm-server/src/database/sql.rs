fn authorize(context: AuthContext<'_>) -> Authorization {
    let allowed = match context.action {
        Action::Select | Action::Recursive => true,
        // A query that takes no ordinary column, like count(*) or only the rowid:
        // SQLite asks with an empty column and leaves the database out unless the
        // statement names it. Only main and temp exist, nothing can be attached.
        Action::Read {
            column_name: "", ..
        } if context.database_name.is_none() => true,
        Action::CreateTable { .. }
        | Action::DropTable { .. }
        | Action::CreateIndex { .. }
        | Action::DropIndex { .. }
        | Action::Insert { .. }
        | Action::Update { .. }
        | Action::Delete { .. }
        | Action::Read { .. }
        | Action::Reindex { .. } => {
            context.database_name == Some("main")
                || (context.database_name == Some("temp")
                    && matches!(
                        context.action,
                        Action::Read {
                            table_name: "sqlite_temp_master",
                            ..
                        } | Action::Update {
                            table_name: "sqlite_temp_master",
                            ..
                        }
                    ))
        }
        Action::AlterTable { database_name, .. } => database_name == "main",
        Action::Pragma {
            pragma_name,
            pragma_value,
        } => match pragma_name.to_ascii_lowercase().as_str() {
            "table_info" | "index_list" | "index_info" | "foreign_key_list" => true,
            // One table's rows against a column ALTER TABLE adds with a
            // CHECK: SQLite asks it so. The whole file's check stays out.
            "quick_check" => pragma_value.is_some_and(|table| table.parse::<u64>().is_err()),
            _ => false,
        },
        Action::Function { function_name } => !matches!(
            function_name.to_ascii_lowercase().as_str(),
            "load_extension" | "readfile" | "writefile" | "fts3_tokenizer"
        ),
        _ => false,
    };
    if allowed {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}
struct Query {
    mysql: bool,
    kind: String,
    sql: String,
    params: BTreeMap<String, SqlValue>,
}
enum Answer {
    Committed,
    Count(i64),
    Rows(Vec<Vec<(String, Cell)>>),
    One(Option<Vec<(String, Cell)>>),
    Scalar(Cell),
}
struct Ticket {
    _admission: Option<Arc<Admission>>,
    _write: Option<WriteCount>,
    owner: String,
    transaction: bool,
    at: Instant,
    file: String,
    queries: Vec<Query>,
    reply: mpsc::Sender<DatabaseResult<Answer>>,
}
fn no_link(p: &Path) -> DatabaseResult<()> {
    match p.symlink_metadata() {
        Ok(m) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes()&0x400 /* FILE_ATTRIBUTE_REPARSE_POINT */!=0 {
                    return Err("database reparse point".into());
                }
            }
            if m.file_type().is_symlink() {
                return Err("database link".into());
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("database metadata unavailable".into()),
    }
}
fn err(e: rusqlite::Error) -> String {
    match e.sqlite_extended_error_code().map(|n| n & 255) {
        Some(11 | 26) => "database corrupt: preserve file and journal for owner".into(),
        Some(13) => "database disk or quota full".into(),
        Some(23) => "database action not permitted".into(),
        Some(10 | 14) => "database storage unavailable".into(),
        Some(9) => "database interrupted".into(),
        _ => match e {
            rusqlite::Error::SqlInputError { msg, .. } => msg,
            other => other.to_string(),
        }
        .chars()
        .take(240)
        .filter(|ch| !ch.is_control())
        .collect(),
    }
}
fn harden(db: &Connection) -> DatabaseResult<()> {
    // SAFETY: owned handle on this worker, no prepared statements or concurrent calls.
    let mut enabled: i32 = 1;
    if unsafe {
        rusqlite::ffi::sqlite3_db_config(
            db.handle(),
            1005, /* SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION */
            0i32,
            &mut enabled as *mut i32,
        )
    } != rusqlite::ffi::SQLITE_OK
        || enabled != 0
    {
        return Err("extension lock unavailable".into());
    }
    db.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(err)?;
    Ok(())
}
fn open(root: &Path, settings: &Settings, ticket: &Ticket) -> DatabaseResult<Connection> {
    let dir = root.join("db");
    no_link(root)?;
    no_link(&dir)?;
    std::fs::create_dir_all(&dir).map_err(|_| "cannot create database folder")?;
    for suffix in ["", "-journal", "-wal", "-shm"] {
        no_link(&dir.join(format!("{}{suffix}", ticket.file)))?;
    }
    use rusqlite::OpenFlags;
    let db = Connection::open_with_flags(
        dir.join(&ticket.file),
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| "database storage unavailable")?;
    harden(&db)?;
    functions::register(&db)?;
    db.busy_timeout(Duration::ZERO).map_err(err)?;
    dates::register(&db)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL").map_err(err)?;
    let mode: String = db
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .map_err(err)?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err("database WAL unavailable".into());
    }
    let page: i64 = db
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .map_err(err)?;
    // SQLite counts in signed numbers, and a page is never smaller than 512 bytes.
    let max = (settings.file_bytes / page.max(512) as u64) as i64;
    let actual: i64 = db
        .query_row(&format!("PRAGMA max_page_count={max}"), [], |r| r.get(0))
        .map_err(err)?;
    if actual > max || actual <= 0 {
        return Err("database file limit".into());
    }
    use rusqlite::limits::Limit::*;
    db.set_limit(
        SQLITE_LIMIT_VARIABLE_NUMBER,
        settings.values.min(32766) as i32,
    )
    .map_err(err)?;
    db.set_limit(SQLITE_LIMIT_LENGTH, settings.bytes.min(16 << 20) as i32)
        .map_err(err)?;
    db.set_limit(SQLITE_LIMIT_COLUMN, 128).map_err(err)?;
    db.set_limit(SQLITE_LIMIT_EXPR_DEPTH, 64).map_err(err)?;
    db.set_limit(SQLITE_LIMIT_ATTACHED, 0).map_err(err)?;
    db.set_prepared_statement_cache_capacity(16);
    Ok(db)
}
thread_local! {
    /// The first row the running statement put in, for the id of a save with
    /// several rows. A worker has its connections on its own thread.
    static FIRST_NEW: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}
fn perform(db: &mut Connection, settings: &Settings, ticket: &Ticket) -> DatabaseResult<Answer> {
    db.update_hook(Some(|what: rusqlite::hooks::Action, _: &str, _: &str, id: i64| {
        if what == rusqlite::hooks::Action::SQLITE_INSERT && FIRST_NEW.get().is_none() {
            FIRST_NEW.set(Some(id));
        }
    }))
    .map_err(err)?;
    db.execute_batch("BEGIN").map_err(err)?;
    db.authorizer(Some(authorize)).map_err(err)?;
    let mut result = Answer::Count(0);
    let mut budget = Expansion::new(settings);
    // One time limit for the whole request: every other file on this worker
    // waits for it, and so does a server that stops.
    let start = Instant::now();
    let run = Duration::from_millis(settings.run_ms);
    db.progress_handler(500, Some(move || start.elapsed() >= run))
        .map_err(err)?;
    for query in &ticket.queries {
        let expired =
            !ticket.transaction && ticket.at.elapsed() > Duration::from_millis(settings.wait_ms);
        result = run_query(db, settings, query, expired, &mut budget).map_err(|why| {
            format!(
                "{} [{}]",
                why,
                query
                    .sql
                    .chars()
                    .take(80)
                    .map(|x| if x.is_control() { ' ' } else { x })
                    .collect::<String>()
            )
        })?;
        if start.elapsed() >= run {
            return Err("database query timeout".into());
        }
    }
    db.progress_handler(0, None::<fn() -> bool>).map_err(err)?;
    db.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .map_err(err)?;

    if let Err(failure) = db.execute_batch("COMMIT") {
        // A deferred constraint can fail COMMIT without ending the transaction.
        // SQLite still gives us the choice of rolling it back in this case.
        if db.is_autocommit() {
            return Err("database commit outcome unknown; reconcile before retry".into());
        }
        let reason = err(failure);
        let _ = db.execute_batch("ROLLBACK"); // The worker also closes this connection.
        let prefix = ticket.queries.last().map_or_else(String::new, |last| {
            last.sql
                .chars()
                .take(80)
                .filter(|ch| !ch.is_control())
                .collect()
        });
        return Err(format!("{reason} [{prefix}]"));
    }
    Ok(if ticket.transaction {
        Answer::Committed
    } else {
        result
    })
}
struct Expansion {
    count: usize,
    bytes: usize,
}
impl Expansion {
    fn new(settings: &Settings) -> Self {
        Self {
            count: settings.statements,
            bytes: settings.bytes,
        }
    }
    fn charge(&mut self, sql: &str) -> DatabaseResult<()> {
        self.count = self
            .count
            .checked_sub(1)
            .ok_or("too many translated statements")?;
        self.bytes = self
            .bytes
            .checked_sub(sql.len())
            .ok_or("translated SQL too large")?;
        Ok(())
    }
}
// SQLite does not allow binding an identifier. Use only names the translator
// already recognized as plain identifiers, then quote again on this boundary.
fn table_sql(name: &str) -> DatabaseResult<String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err("use a simple table name".into());
    }
    Ok(format!("main.\"{name}\""))
}
fn has_column(db: &Connection, table: &str, field: &str) -> DatabaseResult<bool> {
    let table = table_sql(table)?;
    let statement = db
        .prepare_with_flags(
            &format!("SELECT * FROM {table} LIMIT 0"),
            rusqlite::PrepFlags::SQLITE_PREPARE_NO_VTAB,
        )
        .map_err(err)?;
    Ok(statement
        .column_names()
        .any(|column| column.eq_ignore_ascii_case(field)))
}
// Whether a column is an integer one. False for a column that is not there:
// the statement itself then says so.
fn is_integer(db: &Connection, table: &str, field: &Result<String, usize>) -> bool {
    let Ok(table) = table_sql(table) else {
        return false;
    };
    db.prepare_with_flags(
        &format!("SELECT * FROM {table} LIMIT 0"),
        rusqlite::PrepFlags::SQLITE_PREPARE_NO_VTAB,
    )
    .is_ok_and(|statement| {
        let mut columns = statement.columns();
        let column = match field {
            Ok(name) => columns.find(|column| column.name().eq_ignore_ascii_case(name)),
            Err(place) => columns.nth(*place),
        };
        column.is_some_and(|column| {
            let kind = column.decl_type().unwrap_or_default().to_ascii_uppercase();
            kind.contains("INT") || kind.contains("BOOL")
        })
    })
}

fn has_table(db: &Connection, name: &str) -> DatabaseResult<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name=? COLLATE NOCASE)",[name],|r|r.get(0)).map_err(err)
}
fn check_rowid(db: &Connection, name: &str) -> DatabaseResult<()> {
    let real:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name=? COLLATE NOCASE)",[name],|r|r.get(0)).map_err(err)?;
    if !real || has_column(db, name, "rowid")? {
        return Err("LIMIT or a join requires a table with an unshadowed rowid".into());
    }
    let table = table_sql(name)?;
    // WITHOUT ROWID tables cannot prepare this projection.
    let _projection = db
        .prepare_with_flags(
            &format!("SELECT rowid FROM {table} LIMIT 0"),
            rusqlite::PrepFlags::SQLITE_PREPARE_NO_VTAB,
        )
        .map_err(|_| "LIMIT or a join requires a rowid table")?;
    Ok(())
}
// One column of a table, in the words MySQL uses for it.
struct Described {
    name: String,
    kind: String,
    nullable: &'static str,
    key: &'static str,
    default: Option<String>,
    extra: &'static str,
}
// The columns of `table`, read with its table_info pragma.
fn described(db: &Connection, pragma: &str, table: &str) -> DatabaseResult<Vec<Described>> {
    let schema: Vec<Option<String>> = db
        .prepare("SELECT sql FROM main.sqlite_master WHERE type='table' AND name=? COLLATE NOCASE")
        .map_err(err)?
        .query_map([table], |r| r.get(0))
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)?;
    let counter = schema.first().and_then(|s| counter_column(s.as_deref()?));
    db.prepare(pragma)
        .map_err(err)?
        .query_map([], |row| {
            let name: String = row.get(1)?;
            let kind: String = row.get(2)?;
            let not_null: bool = row.get(3)?;
            let default: Option<String> = row.get(4)?;
            let key = row.get::<_, i64>(5)? > 0;
            let counted = key
                && counter
                    .as_ref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&name));
            Ok(Described {
                name,
                kind: kind.to_ascii_lowercase(),
                nullable: if not_null || key { "NO" } else { "YES" },
                key: if key { "PRI" } else { "" },
                // SQLite keeps the default as SQL text; MySQL shows the value.
                default: default
                    .filter(|d| !d.eq_ignore_ascii_case("NULL"))
                    .map(|d| {
                        d.strip_prefix('\'')
                            .and_then(|d| d.strip_suffix('\''))
                            .map(|d| d.replace("''", "'"))
                            .unwrap_or(d)
                    }),
                extra: if counted { "auto_increment" } else { "" },
            })
        })
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)
}
// MySQL's SHOW COLUMNS, answered from the table_info pragma the translator gave.
// The rows are made here under the limits execute keeps for a SELECT: going back
// through SQL would bind six values a column and run into the parameter limit.
#[allow(clippy::too_many_arguments)]
fn show_columns(
    db: &Connection,
    settings: &Settings,
    query: &Query,
    pragma: &str,
    table: &str,
    like: &str,
    expired: bool,
    budget: &mut Expansion,
) -> DatabaseResult<Answer> {
    let flexible = matches!(query.kind.as_str(), "query" | "prepare" | "rawExecute");
    if !flexible && !matches!(query.kind.as_str(), "all" | "one" | "scalar") {
        return Err("SHOW COLUMNS answers rows; use a query".into());
    }
    if expired {
        return Err("read queue expired".into());
    }
    let columns = described(db, pragma, table)?;
    if columns.is_empty() {
        return Err(format!("no such table: {table}"));
    }
    // SQLite's own LIKE, one column name at a time, so the pattern means the same.
    let mut matcher = if like.is_empty() {
        None
    } else {
        let sql = format!("SELECT ? LIKE {like}");
        budget.charge(&sql)?;
        Some(
            db.prepare_with_flags(&sql, rusqlite::PrepFlags::SQLITE_PREPARE_NO_VTAB)
                .map_err(err)?,
        )
    };
    let names = ["Field", "Type", "Null", "Key", "Default", "Extra"];
    let text = |s: &str| SqlValue::Text(s.to_owned());
    let mut out = vec![];
    let mut left = settings.bytes;
    for column in columns {
        if let Some(matcher) = &mut matcher
            && !matcher
                .query_row([&column.name], |r| r.get::<_, bool>(0))
                .map_err(err)?
        {
            continue;
        }
        if out.len() >= settings.rows {
            return Err("too many rows".into());
        }
        let values = [
            text(&column.name),
            text(&column.kind),
            text(column.nullable),
            text(column.key),
            column.default.as_deref().map_or(SqlValue::Null, text),
            text(column.extra),
        ];
        let mut line = vec![];
        for (name, value) in names.into_iter().zip(values) {
            let len = match &value {
                SqlValue::Text(s) => s.len(),
                _ => 8,
            };
            left = left
                .checked_sub(len + name.len() + 8)
                .ok_or("answer too large")?;
            line.push((name.to_owned(), Cell::Plain(value)));
            if query.kind == "scalar" {
                break;
            }
        }
        out.push(line);
        if matches!(query.kind.as_str(), "scalar" | "one") {
            break;
        }
    }
    Ok(shaped(&query.kind, names.len(), out))
}
// The tokens of a stored CREATE TABLE in SQLite's spelling: a word, a quoted
// name or string without its quotes, or a mark. SQLite takes a string as a
// name where it expects one. Comments are left out, so a word inside them or
// inside quotes is never read as a keyword.
#[derive(PartialEq)]
enum Token<'a> {
    Word(&'a str),
    Name(String),
    Mark(u8),
}
fn schema_tokens(sql: &str) -> Option<Vec<Token<'_>>> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let byte = bytes[index];
        index += 1;
        match byte {
            c if c.is_ascii_whitespace() => {}
            b'-' if bytes.get(index) == Some(&b'-') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index) == Some(&b'*') => {
                index = sql[index + 1..]
                    .find("*/")
                    .map_or(bytes.len(), |end| index + end + 3);
            }
            b'\'' | b'"' | b'`' | b'[' => {
                let close = if byte == b'[' { b']' } else { byte };
                loop {
                    let current = *bytes.get(index)?;
                    index += 1;
                    if current == close {
                        if close == b']' || bytes.get(index) != Some(&close) {
                            break;
                        }
                        index += 1;
                    }
                }
                let doubled = char::from(close).to_string().repeat(2);
                tokens.push(Token::Name(
                    sql[start + 1..index - 1].replace(&doubled, &doubled[1..]),
                ));
            }
            c if c.is_ascii_alphanumeric() || c == b'_' || c >= 128 => {
                while bytes.get(index).is_some_and(|b| {
                    b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'$') || *b >= 128
                }) {
                    index += 1;
                }
                tokens.push(Token::Word(&sql[start..index]));
            }
            mark => tokens.push(Token::Mark(mark)),
        }
    }
    Some(tokens)
}
// The column a stored CREATE TABLE declares AUTOINCREMENT. SQLite takes the
// keyword only after PRIMARY KEY, in the column's own definition or in the
// brackets of the table's PRIMARY KEY (...) that names it.
fn counter_column(sql: &str) -> Option<String> {
    let tokens = schema_tokens(sql)?;
    let open = tokens.iter().position(|t| *t == Token::Mark(b'('))?;
    let mut depth = 0;
    // The first token of the definition being read.
    let mut start = open + 1;
    for (at, token) in tokens.iter().enumerate().skip(open + 1) {
        match token {
            Token::Mark(b'(') => depth += 1,
            Token::Mark(b')') if depth > 0 => depth -= 1,
            Token::Mark(b')') => return None,
            Token::Mark(b',') if depth == 0 => start = at + 1,
            Token::Word(word) if depth == 0 && word.eq_ignore_ascii_case("PRIMARY") => {
                if let Some(name) = counted(&tokens[start..], at - start) {
                    return Some(name);
                }
            }
            _ => {}
        }
    }
    None
}
// The column the definition's PRIMARY KEY at `key` counts, if it does:
// name ... PRIMARY KEY [ASC|DESC] [ON CONFLICT action] AUTOINCREMENT
// ... PRIMARY KEY (name ... AUTOINCREMENT) [ON CONFLICT action]
// SQLite takes the keyword in the brackets only last and on their one column,
// which may have brackets of its own, COLLATE and ASC or DESC.
fn counted(definition: &[Token], key: usize) -> Option<String> {
    let is = |at: usize, words: &[&str]| match definition.get(at) {
        Some(Token::Word(w)) => words.iter().any(|x| w.eq_ignore_ascii_case(x)),
        _ => false,
    };
    if !is(key + 1, &["KEY"]) {
        return None;
    }
    let (name, at) = if definition.get(key + 2) == Some(&Token::Mark(b'(')) {
        let mut depth = 0;
        let close = (key + 2..definition.len()).find(|&at| {
            match definition[at] {
                Token::Mark(b'(') => depth += 1,
                Token::Mark(b')') => depth -= 1,
                _ => {}
            }
            depth == 0
        })?;
        let name = (key + 3..close).find(|&at| definition[at] != Token::Mark(b'('))?;
        (name, close - 1)
    } else if key > 0 {
        let at = key + 2 + usize::from(is(key + 2, &["ASC", "DESC"]));
        (0, if is(at, &["ON"]) { at + 3 } else { at })
    } else {
        return None;
    };
    if !is(at, &["AUTOINCREMENT"]) {
        return None;
    }
    match &definition[name] {
        Token::Word(name) => Some((*name).to_owned()),
        Token::Name(name) => Some(name.clone()),
        Token::Mark(_) => None,
    }
}
fn set_sequence(db: &Connection, table: &str, next: Option<i64>) -> DatabaseResult<()> {
    // SQLite stores exact table spelling in sqlite_sequence. The main table
    // may be addressed with a different case in the TRUNCATE statement.
    let present:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name='sqlite_sequence')",[],|r|r.get(0)).map_err(err)?;
    if !present {
        return if next.is_none() {
            Ok(())
        } else {
            Err("AUTO_INCREMENT needs an automatic primary key".into())
        };
    }
    db.execute(
        "DELETE FROM main.sqlite_sequence WHERE name=? COLLATE NOCASE",
        [table],
    )
    .map_err(err)?;
    if let Some(next) = next {
        if next < 1 {
            return Err("AUTO_INCREMENT must be positive".into());
        }
        let written=db.execute("INSERT INTO main.sqlite_sequence(name,seq) SELECT name,? FROM main.sqlite_master WHERE type='table' AND name=? COLLATE NOCASE",rusqlite::params![next-1,table]).map_err(err)?;
        if written != 1 {
            return Err("missing automatic table".into());
        }
    }
    Ok(())
}

// `sql` adds a key named after its first column: with MySQL's next name when
// the table has a key of that name.
fn name_index(db: &Connection, sql: &str, table: &str, column: &str) -> DatabaseResult<String> {
    let name = translate::key_name(column, |name| {
        let name = translate::index_name(table, name)?;
        db.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='index' AND name=? COLLATE NOCASE)",[name],|row|row.get(0)).map_err(err)
    })?;
    let (old, new) = (
        translate::index_name(table, column)?,
        translate::index_name(table, &name)?,
    );
    Ok(sql.replacen(&old, &new, 1))
}

// A renamed table's keys follow it, so a new table can take its old name. SQLite
// has no way to rename an index.
fn move_indexes(db: &Connection, old: &str, new: &str) -> DatabaseResult<()> {
    let indexes = db
        .prepare("SELECT name, sql FROM main.sqlite_master WHERE type='index' AND sql IS NOT NULL AND tbl_name=? COLLATE NOCASE")
        .and_then(|mut found| {
            found
                .query_map([new], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<Vec<(String, String)>, _>>()
        })
        .map_err(err)?;
    for (name, sql) in indexes {
        let key = information_schema::unscoped(old, &name);
        if key != name {
            let moved = translate::index_name(new, &key)?;
            db.execute(&format!("DROP INDEX main.{name}"), [])
                .map_err(err)?;
            db.execute(&sql.replacen(&name, &moved, 1), [])
                .map_err(err)?;
        }
    }
    Ok(())
}

fn run_query(
    db: &Connection,
    settings: &Settings,
    query: &Query,
    expired: bool,
    budget: &mut Expansion,
) -> DatabaseResult<Answer> {
    run_planned(db, settings, query, expired, budget, None)
}
fn run_planned(
    db: &Connection,
    settings: &Settings,
    query: &Query,
    expired: bool,
    budget: &mut Expansion,
    dump: Option<&dump_ddl::Plan>,
) -> DatabaseResult<Answer> {
    if !query.mysql {
        budget.charge(&query.sql)?;
        return execute(db, settings, query, expired);
    }
    // Every generated index is part of the same worker transaction as its table.
    // Never pass a translated string to execute_batch or reuse the original binds on indexes.
    let (mut generated, extras) = if dump.is_some() {
        translate::plan_import(db, &query.sql)?
    } else {
        translate::plan(&query.sql)?
    };
    if !extras.schema.is_empty() {
        if dump.is_some() || generated.len() != 1 {
            return Err("information_schema is only read, in a SELECT".into());
        }
        generated[0] = information_schema::with(db, &extras.schema, &generated[0])?;
    }
    for (place, (table, column)) in extras.whole.iter().enumerate() {
        // An integer column keeps a whole number, as in MySQL.
        let round = if is_integer(db, table, column) {
            "round"
        } else {
            ""
        };
        for sql in &mut generated {
            *sql = sql.replacen(&translate::whole_mark(place), round, 1);
        }
    }
    for sql in &generated {
        budget.charge(sql)?;
    }
    if let Some((table, like)) = &extras.columns {
        if dump.is_some() {
            return Err("unexpected translated statements".into());
        }
        return show_columns(
            db,
            settings,
            query,
            &generated[0],
            table,
            like,
            expired,
            budget,
        );
    }
    if let Some(name) = &extras.rowid {
        check_rowid(db, name)?;
    }
    // Keep indexes and the requested initial counter out of existing tables.
    let existing = if let Some(name) = translate::conditional_table(&query.sql)? {
        let found = db.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type IN ('table','view') AND name=? COLLATE NOCASE)",[name],|row|row.get::<_,bool>(0)).map_err(err)?;
        if found && dump.is_some_and(|plan| plan.folded(name)) {
            return Err("cannot fold ALTER into an existing table".into());
        }
        found
    } else {
        false
    };
    // Nothing of its own to run: only changed columns, or only a new counter.
    let alone = !extras.changes.is_empty() || extras.seed.is_some();
    if (generated.is_empty() && !alone)
        || (!extras.add.is_empty() && extras.add.len() != generated.len())
    {
        return Err("unexpected translated statements".into());
    }
    let mut changes = (!extras.changes.is_empty()).then_some(extras.change_at);
    let mut result = None;
    for (position, sql) in generated.into_iter().enumerate() {
        if position != 0 && existing {
            break;
        }
        if changes.take_if(|at| *at == position).is_some() {
            rebuild::apply(db, &extras.table, &extras.changes)?;
        }
        if let Some(Some((table, column))) = extras.add.get(position)
            && has_column(db, table, column)?
        {
            continue;
        }
        let sql = match extras.unnamed.iter().find(|(at, ..)| *at == position) {
            Some((_, table, column)) => name_index(db, &sql, table, column)?,
            None => sql,
        };
        let first = position == 0;
        let statement = Query {
            sql,
            params: if first {
                query.params.clone()
            } else {
                Default::default()
            },
            mysql: first && dump.is_none(), // no implicit NULL parameters in import files
            kind: if first {
                query.kind.clone()
            } else {
                "run".into()
            },
        };
        let answer = execute(db, settings, &statement, expired)?;
        if result.is_none() {
            result = Some(answer)
        }
    }
    if changes.is_some() {
        rebuild::apply(db, &extras.table, &extras.changes)?;
    }
    if let Some((old, new)) = &extras.renamed {
        move_indexes(db, old, new)?;
    }
    if !existing {
        if let Some((table, next)) = &extras.seed {
            set_sequence(db, table, Some(*next))?;
        }
        if let Some(table) = &extras.truncate {
            set_sequence(db, table, None)?;
        }
        if extras.notice && result.is_some() {
            eprintln!(
                "database: ON UPDATE CURRENT_TIMESTAMP does not update automatically; set the time in UPDATE explicitly"
            );
        }
    }
    Ok(result.unwrap_or_else(|| wrote(&query.kind, 0, 0)))
}
fn alters_table(sql: &str) -> bool {
    let mut words = sql.split_ascii_whitespace();
    words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("ALTER"))
        && words
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("TABLE"))
}
fn execute(
    db: &Connection,
    settings: &Settings,
    query: &Query,
    expired: bool,
) -> DatabaseResult<Answer> {
    // 0.43 prepare_with_flags itself rejects nonempty statement tails.
    {
        // An added column with a CHECK (UNSIGNED, ENUM) has SQLite test the
        // rows through pragma_quick_check, a virtual table. ALTER TABLE itself
        // can name none: DEFAULT and CHECK take no subquery.
        let flags = if alters_table(&query.sql) {
            rusqlite::PrepFlags::empty()
        } else {
            rusqlite::PrepFlags::SQLITE_PREPARE_NO_VTAB
        };
        let validated = db.prepare_with_flags(&query.sql, flags).map_err(err)?;
        // Check even when the query returns no rows. Use the freshly prepared
        // schema, not the metadata of an older cached SELECT.
        if validated.readonly() && validated.column_count() > 0 {
            if !query.mysql
                && validated
                    .column_names()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != validated.column_count()
            {
                return Err("use distinct column aliases".into());
            }
            if !query.mysql && query.kind == "scalar" && validated.column_count() != 1 {
                return Err("scalar expects one column".into());
            }
        }
    }
    // Validate before cache lookup: an earlier schema is not authority.
    let mut stmt = db.prepare_cached(&query.sql).map_err(err)?;
    // MySQL query, prepare and rawExecute can be either reads or writes.
    if expired && stmt.readonly() {
        return Err("read queue expired".into());
    }
    // SAFETY: this connection belongs to this worker, reset before every operation.
    unsafe { rusqlite::ffi::sqlite3_set_last_insert_rowid(db.handle(), 0) };
    let n = stmt.parameter_count();
    if !query.mysql && n != query.params.len() {
        return Err("database parameter count".into());
    }
    for i in 1..=n {
        let key = stmt.parameter_name(i).map_or_else(
            || i.to_string(),
            |s| s.trim_start_matches(['@', ':', '?']).to_owned(),
        );
        stmt.raw_bind_parameter(
            i,
            query
                .params
                .get(&key)
                .or_else(|| query.mysql.then_some(&SqlValue::Null))
                .ok_or("missing database parameter")?,
        )
        .map_err(err)?;
    }
    let flexible = matches!(query.kind.as_str(), "query" | "prepare" | "rawExecute");
    if matches!(query.kind.as_str(), "run" | "insert") || (flexible && stmt.column_count() == 0) {
        FIRST_NEW.set(None);
        let changed = stmt.raw_execute().map_err(err)?;
        // As MySQL answers: the first new row's id, 0 when there was none.
        let new_id = match FIRST_NEW.take() {
            Some(_) if changed == 1 => db.last_insert_rowid(),
            first => first.unwrap_or(0),
        };
        // As in oxmysql, a prepared write answers its number alone: the new
        // id or the changed rows.
        if query.kind == "prepare" {
            let verb = query.sql.split(' ').next().unwrap_or_default();
            match verb.to_ascii_uppercase().as_str() {
                "INSERT" => return Ok(Answer::Count(new_id)),
                "UPDATE" | "DELETE" => return Ok(Answer::Count(changed as i64)),
                _ => {}
            }
        }
        return Ok(wrote(&query.kind, changed as i64, new_id));
    }
    if !stmt.readonly() || stmt.column_count() == 0 {
        return Err("use db.run for writes".into());
    }
    let mut names = Vec::new();
    let mut declared = Vec::new();
    let mut repeated = false;
    let mut rows = stmt.raw_query();
    let mut out = vec![];
    let mut left = settings.bytes;
    while let Some(row) = rows.next().map_err(err)? {
        if out.len() >= settings.rows || (!out.is_empty() && query.kind != "all" && !flexible) {
            return Err("too many rows".into());
        }
        if names.is_empty() {
            // The first step may have transparently re-prepared a cached query
            // after a migration. Capture both names and types after that step.
            for column in row.as_ref().columns() {
                names.push(column.name().to_owned());
                declared.push(if query.mysql {
                    Declared::from_type(column.decl_type())
                } else {
                    Declared::Plain
                });
            }
            repeated = names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != names.len();
            if repeated && !query.mysql {
                return Err("use distinct column aliases".into());
            }
            if !query.mysql && query.kind == "scalar" && names.len() != 1 {
                return Err("scalar expects one column".into());
            }
        }
        let mut line = vec![];
        for (i, name) in names.iter().enumerate() {
            let v: SqlValue = row.get(i).map_err(err)?;
            let len = match &v {
                SqlValue::Blob(_) => return Err("no blobs".into()),
                SqlValue::Text(s) => s.len(),
                _ => 8,
            };
            left = left
                .checked_sub(len + name.len() + 8)
                .ok_or("answer too large")?;
            // MySQL answers a name once, with the last column that has it.
            if repeated {
                line.retain(|(earlier, _)| earlier != name);
            }
            line.push((name.clone(), declared[i].read(v)?));
            if query.mysql && query.kind == "scalar" {
                break;
            }
        }
        out.push(line);
        if query.mysql && matches!(query.kind.as_str(), "scalar" | "one") {
            break;
        }
    }
    Ok(shaped(&query.kind, names.len(), out))
}
// The answer a query kind gives for a write.
fn wrote(kind: &str, changed: i64, new_id: i64) -> Answer {
    let number = |n| Cell::Plain(SqlValue::Integer(n));
    match kind {
        "query" | "prepare" | "rawExecute" => Answer::One(Some(vec![
            ("affectedRows".into(), number(changed)),
            ("insertId".into(), number(new_id)),
        ])),
        "insert" => Answer::Count(new_id),
        _ => Answer::Count(changed),
    }
}
// The answer a query kind gives for the rows a read returned.
fn shaped(kind: &str, columns: usize, mut out: Vec<Vec<(String, Cell)>>) -> Answer {
    match kind {
        "scalar" => Answer::Scalar(
            out.pop()
                .and_then(|mut r| r.pop())
                .map_or(Cell::Plain(SqlValue::Null), |(_, v)| v),
        ),
        "prepare" if out.len() == 1 && columns == 1 => {
            Answer::Scalar(out.pop().unwrap().pop().unwrap().1)
        }
        "prepare" if out.len() <= 1 => Answer::One(out.pop()),
        "one" => Answer::One(out.pop()),
        _ => Answer::Rows(out),
    }
}
