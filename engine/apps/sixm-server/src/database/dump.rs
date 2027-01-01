//! Both passes hash exactly the bytes scanned from the same file.
use super::*;
use maintenance::checkpoint;
use std::{
    fs::File,
    io::{Read, Seek},
};
const FILE: u64 = 256 << 20;
const STATEMENT: usize = 8 << 20;
struct Chunks<'a> {
    file: &'a mut File,
    stop: &'a AtomicBool,
    size: u64,
    hashes: Vec<String>,
    progress: Instant,
}
impl Read for Chunks<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::Acquire) {
            return Err(std::io::Error::other("stopping"));
        }
        let mut n = 0;
        while n < b.len() {
            let k = self.file.read(&mut b[n..])?;
            if k == 0 {
                break;
            }
            n += k;
        }
        self.size += n as u64;
        if self.size > FILE {
            return Err(std::io::Error::other("over 256 MiB"));
        }
        if n > 0 {
            self.hashes.push(larp_net::update::sha256_hex(&b[..n]))
        }
        if self.progress.elapsed() >= Duration::from_secs(3) {
            eprintln!("db import: {} bytes scanned", self.size);
            self.progress = Instant::now();
        }
        Ok(n)
    }
}
fn location(line: usize, b: &[u8], why: &str) -> String {
    let prefix = b
        .iter()
        .copied()
        .take(64)
        .take_while(|c| c.is_ascii_alphanumeric() || b" _\t".contains(c) || *c == 96)
        .map(|c| if c == 9 { ' ' } else { char::from(c) })
        .collect::<String>();
    if why.starts_with("database corrupt:") || why.starts_with("database commit ") {
        format!("{why}; line {line} [{}]", prefix.trim())
    } else {
        format!("line {line} [{}]: {why}", prefix.trim())
    }
}
fn dispatch(
    line: usize,
    b: &[u8],
    run: &mut impl FnMut(usize, &str) -> DatabaseResult<()>,
) -> DatabaseResult<bool> {
    let sql = std::str::from_utf8(b)
        .map_err(|_| location(line, b, "expected UTF-8"))?
        .trim();
    if sql.is_empty() {
        return Ok(false);
    }
    let words = sql
        .split_ascii_whitespace()
        .take(4)
        .map(|s| s.chars().take(32).collect::<String>().to_ascii_uppercase())
        .collect::<Vec<_>>();
    let w: Vec<_> = words.iter().map(String::as_str).collect();
    match w.as_slice() {
        ["SET" | "USE" | "COMMIT", ..]
        | ["LOCK" | "UNLOCK", "TABLES", ..]
        | ["START", "TRANSACTION", ..]
        | ["CREATE", "DATABASE", ..] => Ok(true),
        ["INSERT" | "REPLACE", ..]
        | ["CREATE", "TABLE" | "INDEX", ..]
        | ["CREATE", "UNIQUE", "INDEX", ..]
        | ["ALTER", "TABLE", ..]
        | ["DROP", "TABLE", "IF", "EXISTS", ..] => {
            run(line, sql).map_err(|why| location(line, b, &why))?;
            Ok(false)
        }
        _ => Err(location(
            line,
            b,
            "unsupported import; use tables, literal rows and ordinary keys",
        )),
    }
}
fn scan(
    file: &mut File,
    stop: &AtomicBool,
    mut run: impl FnMut(usize, &str) -> DatabaseResult<()>,
) -> DatabaseResult<(Vec<String>, usize)> {
    file.rewind().map_err(|_| "cannot rewind dump")?;
    let mut stream = Chunks {
        file,
        stop,
        size: 0,
        hashes: vec![],
        progress: Instant::now(),
    };
    let mut bytes = std::io::BufReader::with_capacity(64 << 10, &mut stream)
        .bytes()
        .peekable();
    let (mut line, mut start, mut quote, mut comment, mut skipped) =
        (1usize, 1usize, 0u8, 0u8, 0usize);
    let mut b = Vec::new();
    let mut escaped = false;
    while let Some(c) = bytes.next() {
        let c = c.map_err(|_| location(start, &b, "read failed, stop or size limit"))?;
        if c == 0 {
            return Err(location(line, &b, "NUL byte in dump"));
        }
        if c == b'\n' {
            line += 1
        }
        if comment == 1 {
            if c == b'\n' {
                comment = 0
            }
            continue;
        }
        if comment == 2 {
            if c == b'*' && matches!(bytes.peek(), Some(Ok(b'/'))) {
                bytes.next();
                comment = 0
            }
            continue;
        }
        if quote != 0 {
            if escaped {
                escaped = false
            } else if c == b'\\' && quote != 96 {
                escaped = true
            } else if c == quote {
                quote = 0
            }
        } else if c == b';' {
            skipped += usize::from(dispatch(start, &b, &mut run)?);
            b.clear();
            continue;
        } else if c == b'#'
            || (c == b'-' && matches!(bytes.peek(), Some(Ok(b'-'))))
            || (c == b'/' && matches!(bytes.peek(), Some(Ok(b'*'))))
        {
            if c != b'#' {
                bytes.next();
            }
            if c == b'-' && matches!(bytes.peek(),Some(Ok(v)) if !v.is_ascii_whitespace()) {
                return Err(location(line, &b, "separate subtraction signs"));
            }
            comment = if c == b'/' { 2 } else { 1 };
            skipped += 1;
            if !b.is_empty() && b.last() != Some(&b' ') {
                b.push(b' ')
            }
            continue;
        } else if matches!(c, 39 | 34 | 96) {
            quote = c
        }
        if b.is_empty() {
            if c.is_ascii_whitespace() {
                continue;
            }
            start = line;
        }
        if b.len() >= STATEMENT {
            return Err(location(start, &b, "over 8 MiB per statement"));
        }
        b.push(c);
        // The byte-order mark some Windows programs put in front of a file.
        if b == [0xEF, 0xBB, 0xBF] {
            b.clear();
        }
    }
    if quote != 0 || comment == 2 {
        return Err(location(start, &b, "unfinished quotation or comment"));
    }
    skipped += usize::from(dispatch(start, &b, &mut run)?);
    drop(bytes);
    Ok((stream.hashes, skipped))
}
/// How many rows each of these tables has; 0 for one that isn't there.
fn rows<'a>(db: &Connection, tables: impl Iterator<Item = &'a String>) -> DatabaseResult<Vec<(&'a String, i64)>> {
    tables
        .map(|table| {
            let there: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1 COLLATE NOCASE)",
                    [table],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let count = if there {
                let sql = format!("SELECT count(*) FROM \"{}\"", table.replace('"', "\"\""));
                db.query_row(&sql, [], |r| r.get(0)).map_err(err)?
            } else {
                0
            };
            Ok((table, count))
        })
        .collect()
}
/// A file cut short after a CREATE is valid SQL that empties a table. Only
/// the owner can know whether fewer rows are meant, so none at all is
/// refused and the rest is said.
fn still_filled(db: &Connection, before: &[(&String, i64)]) -> DatabaseResult<Vec<String>> {
    let after = rows(db, before.iter().map(|(table, _)| *table))?;
    let mut fewer = vec![];
    for ((table, old), (_, new)) in before.iter().zip(after) {
        if *old > 0 && new == 0 {
            return Err(format!(
                "{table:?} has {old} rows now and the file has none for it; is the file complete? \
                 If it is meant to be empty, delete its rows first"
            ));
        }
        if new < *old {
            fewer.push(format!("{table:?} goes from {old} rows to {new}"));
        }
    }
    Ok(fewer)
}
/// Every row that points at another table still finds its row there.
fn linked(db: &Connection) -> DatabaseResult<()> {
    let mut all = db.prepare("PRAGMA foreign_key_check").map_err(err)?;
    let mut broken = all.query([]).map_err(err)?;
    if let Some(row) = broken.next().map_err(err)? {
        let (from, to): (String, String) =
            (row.get(0).map_err(err)?, row.get(2).map_err(err)?);
        return Err(format!(
            "rows in {from:?} would point at nothing in {to:?}; export both tables together"
        ));
    }
    Ok(())
}
pub(super) struct Source {
    input: File,
    expected: Vec<String>,
    plan: dump_ddl::Plan,
}
impl Source {
    pub(super) fn parse(path: &Path, stop: &AtomicBool) -> DatabaseResult<Self> {
        let meta = path.metadata().map_err(|_| "dump missing")?;
        if !meta.is_file() || meta.len() > FILE {
            return Err("use a regular file up to 256 MiB".into());
        }
        let mut input = File::open(path).map_err(|_| "cannot open dump")?;
        let mut plan = dump_ddl::Plan::default();
        let (expected, skipped) = scan(&mut input, stop, |line, sql| plan.observe(sql, line))?;
        plan.finish()?;
        eprintln!("db import: skipped {skipped} comments and session directives");
        Ok(Self {
            input,
            expected,
            plan,
        })
    }
    pub(super) fn apply(
        &mut self,
        db: &mut Connection,
        cfg: &Settings,
        stop: &Arc<AtomicBool>,
    ) -> DatabaseResult<usize> {
        checkpoint(stop)?;
        db.set_prepared_statement_cache_capacity(0);
        db.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 16 << 20)
            .map_err(err)?;
        // As the export programs themselves do: tables come in any order, and
        // replacing one must not delete the rows that point at it. All links
        // are checked below, before anything is kept.
        db.execute_batch("PRAGMA foreign_keys=OFF; BEGIN IMMEDIATE").map_err(err)?;
        let signal = stop.clone();
        db.progress_handler(1000, Some(move || signal.load(Ordering::Acquire)))
            .map_err(err)?;
        let before = rows(db, self.plan.replaced.iter())?;
        db.authorizer(Some(authorize)).map_err(err)?;
        let mut count = 0usize;
        let mut latest = String::new();
        let (actual, _) = scan(&mut self.input, stop, |line, sql| {
            checkpoint(stop)?;
            let Some(text) = self.plan.rewrite(sql)? else {
                return Ok(());
            };
            if text.len() > STATEMENT {
                return Err("merged definition exceeds 8 MiB".into());
            }
            let q = Query {
                sql: text,
                params: Default::default(),
                kind: "run".into(),
                mysql: true,
            };
            let mut budget = Expansion {
                bytes: 32 << 20,
                count: usize::MAX,
            };
            run_planned(db, cfg, &q, false, &mut budget, Some(&self.plan)).map_err(|why| {
                if why.starts_with("database ") {
                    why
                } else {
                    "check SQL, constraints and supported MySQL syntax".into()
                }
            })?;
            latest = location(line, sql.as_bytes(), "commit refused; check constraints");
            count += 1;
            Ok(())
        })?;
        if count == 0 {
            return Err("empty import".into());
        }
        if actual != self.expected {
            return Err("dump changed during import; rolled back".into());
        }
        db.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .map_err(err)?;
        linked(db)?;
        for said in still_filled(db, &before)? {
            eprintln!("db import: {said}");
        }
        db.progress_handler(0, None::<fn() -> bool>).map_err(err)?;
        checkpoint(stop)?;
        if let Err(failure) = db.execute_batch("COMMIT") {
            if db.is_autocommit() {
                return Err("database commit outcome unknown; reconcile before retry".into());
            }
            let reason = err(failure);
            if reason.starts_with("database corrupt:") {
                return Err(format!("{reason}; {latest}"));
            }
            return Err(latest);
        }
        Ok(count)
        // The worker drops this dedicated connection on any error, rolling back.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    /// The SQL ESX, Qbox and qb-vehicleshop ship: a column added after the
    /// table (legacy.sql's `pincode`), one added `IF NOT EXISTS ... AFTER`
    /// with a MODIFY to the type the column has (qbx_core.sql), and a unique
    /// index and a foreign key after the table (vehshop.sql).
    #[test]
    fn framework_files_add_columns_and_foreign_keys_after_the_table() {
        let dir = std::env::temp_dir().join(format!("sixm-import-alter-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("fw.db");
        let path = dir.join("fw.sql");
        let stop = Arc::new(AtomicBool::new(false));
        let load = |sql: &str| {
            fs::write(&path, sql).unwrap();
            let mut db = Connection::open(&file).unwrap();
            Source::parse(&path, &stop)?.apply(&mut db, &Settings::default(), &stop)
        };
        load(
            "CREATE TABLE `users` (`identifier` varchar(60) NOT NULL, `money` int(11) DEFAULT NULL);
              INSERT INTO `users` VALUES ('char1:a', 5);
              ALTER TABLE `users` ADD PRIMARY KEY (`identifier`);
              ALTER TABLE `users` ADD COLUMN `pincode` INT NULL;
              CREATE TABLE IF NOT EXISTS `players` (`id` int(11) NOT NULL AUTO_INCREMENT, `citizenid` varchar(50) NOT NULL,
                `name` varchar(255) NOT NULL, `last_updated` timestamp NOT NULL DEFAULT current_timestamp(),
                PRIMARY KEY (`citizenid`), KEY `id` (`id`)) ENGINE=InnoDB AUTO_INCREMENT=1;
              ALTER TABLE `players`
                ADD COLUMN IF NOT EXISTS `last_logged_out` timestamp NULL DEFAULT NULL AFTER `last_updated`,
                MODIFY COLUMN `name` varchar(255) NOT NULL COLLATE utf8mb4_unicode_ci;
              ALTER TABLE `players` ADD COLUMN IF NOT EXISTS `userId` INT UNSIGNED DEFAULT NULL AFTER `id`;
              CREATE TABLE IF NOT EXISTS `player_vehicles` (`id` int(11) NOT NULL AUTO_INCREMENT, `citizenid` varchar(50) DEFAULT NULL,
                `plate` varchar(15) NOT NULL, PRIMARY KEY (`id`)) ENGINE=InnoDB AUTO_INCREMENT=1;
              ALTER TABLE `player_vehicles` ADD UNIQUE INDEX UK_playervehicles_plate (plate);
              ALTER TABLE `player_vehicles`
                ADD CONSTRAINT FK_playervehicles_players FOREIGN KEY (citizenid)
                REFERENCES `players` (citizenid) ON DELETE CASCADE ON UPDATE CASCADE;
              ALTER TABLE `player_vehicles` ADD COLUMN `balance` int(11) NOT NULL DEFAULT 0;
              INSERT INTO `players` (`citizenid`, `name`) VALUES ('A1', 'a');
              INSERT INTO `player_vehicles` (`citizenid`, `plate`) VALUES ('A1', '42');
              ALTER TABLE `players` MODIFY `name` varchar(50) DEFAULT NULL;
              ALTER TABLE `player_vehicles` CHANGE `plate` `number` int(11) NOT NULL FIRST;",
        )
        .unwrap();
        let db = Connection::open(&file).unwrap();
        let pin: Option<i64> = db
            .query_row(
                "SELECT pincode FROM users WHERE identifier='char1:a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pin, None);
        let columns: String = db
            .query_row(
                "SELECT group_concat(name) FROM pragma_table_info('players')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            columns.contains("last_logged_out") && columns.contains("userId"),
            "{columns}"
        );
        let foreign: i64 = db
            .query_row(
                "SELECT count(*) FROM pragma_foreign_key_list('player_vehicles')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(foreign, 1);
        let balance: i64 = db
            .query_row(
                "SELECT count(*) FROM pragma_table_info('player_vehicles') WHERE name='balance'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(balance, 1);
        // The rewritten tables keep their rows and the link between them.
        let car: (i64, String) = db
            .query_row(
                "SELECT number, name FROM player_vehicles JOIN players USING (citizenid)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(car, (42, "a".into()));
        drop(db);
        for refused in [
            // A row that does not fit the changed column.
            "CREATE TABLE a (x varchar(10) NOT NULL); INSERT INTO a VALUES ('b'); ALTER TABLE a MODIFY x int(11) NOT NULL;",
            // An added column and a folded key in one ALTER.
            "CREATE TABLE b (x int(11) NOT NULL); ALTER TABLE b ADD COLUMN y INT, ADD PRIMARY KEY (x);",
            // A table this file doesn't make.
            "ALTER TABLE users ADD COLUMN later INT;",
        ] {
            assert!(load(refused).is_err(), "{refused}");
        }
        let db = Connection::open(&file).unwrap();
        let tables: i64 = db
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name IN ('a','b') OR sql LIKE '%later%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0, "a refused file changes nothing");
        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn large_integer_ids_never_merge_or_round_during_import() {
        let dir = std::env::temp_dir().join(format!("sixm-import-ids-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("items.db");
        let path = dir.join("items.sql");
        let stop = Arc::new(AtomicBool::new(false));
        let load = |sql: &str| {
            fs::write(&path, sql).unwrap();
            let mut db = Connection::open(&file).unwrap();
            Source::parse(&path, &stop)?.apply(&mut db, &Settings::default(), &stop)
        };
        load(
            "CREATE TABLE items(id BIGINT UNSIGNED PRIMARY KEY, label TEXT);
              CREATE TABLE amounts(id NUMERIC UNIQUE, label TEXT);
              INSERT INTO items VALUES (7,'original');",
        )
        .unwrap();
        let refused = |statement: &str, reason: &str| {
            let sql = format!("REPLACE INTO items VALUES (7,'changed');\n{statement};");
            let why = load(&sql).unwrap_err();
            assert!(why.contains("line 2") && why.contains(reason), "{why}");
            let db = Connection::open(&file).unwrap();
            let kept: String = db
                .query_row("SELECT group_concat(label) FROM items", [], |r| r.get(0))
                .unwrap();
            assert_eq!(kept, "original", "{statement}");
        };
        for statement in [
            "REPLACE INTO items VALUES (9223372036854775808,'a'),(9223372036854775809,'b')",
            "INSERT IGNORE INTO items VALUES (9223372036854775808,'a'),(9223372036854775809,'b')",
            "INSERT INTO items VALUES (10,'ok'),(18446744073709551615,'b')",
            "INSERT INTO items(label,id) VALUES ('a','9223372036854775808')",
            "INSERT INTO items VALUES ('  +9223372036854775808  ','a')",
            "INSERT INTO items VALUES (+9223372036854775808,'a')",
            "INSERT INTO items VALUES (-9223372036854775809,'a')",
        ] {
            refused(statement, "signed 64-bit");
        }
        for statement in [
            "REPLACE INTO items VALUES (9007199254740992.0,'a'),(9007199254740993.0,'b')",
            "INSERT IGNORE INTO amounts VALUES (1.2e19,'a'),(12000000000000000001e0,'b')",
            "INSERT INTO items(label,id) VALUES ('a','  -9.007199254740992E+15  ')",
            "INSERT INTO amounts VALUES (1,'ok'),(-12345678901234567890.0,'b')",
            "INSERT INTO items VALUES ('1e16','a')",
            "INSERT INTO items VALUES (+9007199254740992e0,'a')",
        ] {
            refused(statement, "may round");
        }
        load(
            "CREATE TABLE limits (id BIGINT, tag VARCHAR(32), amount DOUBLE);
              INSERT INTO limits (tag,id,amount) VALUES
              ('9223372036854775808',-9223372036854775808,1.25),
              ('9223372036854775809',9223372036854775807,-1.2e3);
              CREATE TABLE safe (id BIGINT, tag TEXT, amount DOUBLE);
              INSERT INTO safe (tag,amount,id) VALUES
              ('9007199254740993.0',1.2e19,9007199254740991.0),
              ('1e16','1e16',-9007199254740991e0),
              ('foo1e16',-1e17,9007199254740993);
              REPLACE INTO items VALUES (7,'updated');
              INSERT IGNORE INTO items VALUES (7,'ignored');",
        )
        .unwrap();
        let db = Connection::open(&file).unwrap();
        let label: String = db
            .query_row("SELECT label FROM items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(label, "updated");
        let preserved: i64 = db
            .query_row(
                "SELECT count(*) FROM safe WHERE
                 (id=9007199254740991 AND tag='9007199254740993.0' AND amount=1.2e19)
                 OR (id=-9007199254740991 AND tag='1e16' AND amount=1e16)
                 OR (id=9007199254740993 AND tag='foo1e16' AND amount=-1e17)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(preserved, 3);
        let values = db
            .query_row(
                "SELECT min(id), max(id), count(DISTINCT tag), sum(amount) FROM limits",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, f64>(3)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(values, (i64::MIN, i64::MAX, 2, -1198.75));
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bounded_dump_rows_and_quarantine() {
        assert!(
            location(2, b"INSERT INTO x", "database corrupt: preserve file")
                .starts_with("database corrupt")
        );
        let db = Connection::open_in_memory().unwrap();
        assert!(
            translate::plan_import(&db, "INSERT INTO t(v) VALUES (-1.2e3),('a,b'),(NULL)").is_ok()
        );
        for sql in [
            "INSERT INTO t SELECT 1",
            "REPLACE INTO t VALUES (random())",
            "INSERT INTO t VALUES (?)",
        ] {
            assert!(translate::plan_import(&db, sql).is_err());
        }
    }
    #[test]
    fn import_stream_and_rollback() {
        let dir = std::env::temp_dir().join(format!("sixm-dump-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let path = dir.join("test.sql");
        let dbfile = dir.join("x.db");
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = Settings::default();
        let mut text = String::from(
            "-- test\nUSE sixm; SET names utf8; CREATE DATABASE sixm; START TRANSACTION; /*!40101 SET foo */ LOCK TABLES t WRITE;\nDROP TABLE IF EXISTS t; CREATE TABLE t(v TEXT);\n",
        );
        for _ in 0..70 {
            text.push_str(&format!(
                "INSERT INTO t VALUES ('{};ok');\n",
                "x".repeat(17000)
            ))
        }
        text.push_str(r#"INSERT INTO t VALUES ('it\'s;ok'); UNLOCK TABLES; COMMIT;"#);
        fs::write(&path, text).unwrap();
        let mut src = Source::parse(&path, &stop).unwrap();
        let mut db = Connection::open(&dbfile).unwrap();
        assert_eq!(src.apply(&mut db, &cfg, &stop).unwrap(), 73);
        drop(db);
        drop(src);
        fs::write(&path, "INSERT INTO t VALUES ('extra');").unwrap();
        let mut changed = Source::parse(&path, &stop).unwrap();
        fs::write(&path, "INSERT INTO t VALUES ('other');").unwrap();
        let mut db = Connection::open(&dbfile).unwrap();
        assert!(
            changed
                .apply(&mut db, &cfg, &stop)
                .unwrap_err()
                .contains("changed")
        );
        drop(db);
        drop(changed);
        fs::write(&path, "DROP TABLE IF EXISTS t; CREATE TABLE t (body TEXT);\nINSERT INTO nowhere VALUES (1);").unwrap();
        let mut fail = Source::parse(&path, &stop).unwrap();
        let mut db = Connection::open(&dbfile).unwrap();
        assert!(fail.apply(&mut db, &cfg, &stop).unwrap_err().contains("line 2"));
        drop(db);
        drop(fail);
        let db = Connection::open(&dbfile).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            71
        );
        drop(db);
        // A virus scanner can hold SQLite's deleted journal a moment longer
        // (seen on Windows as `X.DB-JOURNAL.tmp`), so the folder is not empty
        // yet. Tidying up is not what this test checks.
        let _ = fs::remove_dir_all(dir);
    }

    /// The three programs owners export with, the way their files really look.
    #[test]
    fn files_of_the_usual_export_programs_load() {
        let dir = std::env::temp_dir().join(format!("sixm-exports-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = Settings::default();
        let mut wrong = vec![];
        for (name, text, asks) in [
            (
                "phpmyadmin",
                include_str!("exports/phpmyadmin.sql"),
                [
                    ("SELECT vehicle FROM owned_vehicles WHERE id = 3", r#"{"model":-1216765807,"plate":"SIXM 001","note":"it's; -- fine"}"#),
                    ("INSERT INTO owned_vehicles (owner, plate) VALUES ('c', 'NEW') RETURNING id", "12"),
                    ("SELECT count(*) FROM owned_vehicles WHERE vehicle IS NULL", "2"),
                ],
            ),
            (
                "mysqldump",
                include_str!("exports/mysqldump.sql"),
                [
                    ("SELECT charinfo FROM players WHERE citizenid = 'ABC12345'", r#"{"firstname":"J\u00f6rg"}"#),
                    ("SELECT name FROM players WHERE id = 7", "O'Neil"),
                    ("SELECT count(*) FROM players", "2"),
                ],
            ),
            (
                "heidisql",
                include_str!("exports/heidisql.sql"),
                [
                    ("SELECT label FROM jobs WHERE name = 'police'", "LSPD"),
                    ("SELECT skin FROM job_grades WHERE id = 2", r#"{"tshirt_1":58}"#),
                    ("SELECT count(*) FROM job_grades g JOIN jobs j ON j.name = g.job_name", "2"),
                ],
            ),
        ] {
            let (path, file) = (dir.join(format!("{name}.sql")), dir.join(format!("{name}.db")));
            fs::write(&path, text).unwrap();
            let mut db = Connection::open(&file).unwrap();
            match Source::parse(&path, &stop).and_then(|mut s| s.apply(&mut db, &cfg, &stop)) {
                Err(why) => wrong.push(format!("{name}: {why}")),
                Ok(_) => {
                    for (sql, want) in asks {
                        let got = db.query_row(sql, [], |r| {
                            Ok(match r.get::<_, SqlValue>(0)? {
                                SqlValue::Text(t) => t,
                                SqlValue::Integer(n) => n.to_string(),
                                other => format!("{other:?}"),
                            })
                        });
                        if got.as_deref().ok() != Some(want) {
                            wrong.push(format!("{name}: {sql}: {got:?}"));
                        }
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Some Windows programs save UTF-8 with a byte-order mark in front, here
    /// of a comment and of a statement.
    #[test]
    fn a_file_with_a_byte_order_mark_loads() {
        let dir = std::env::temp_dir().join(format!("sixm-import-mark-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("saved.sql");
        let stop = Arc::new(AtomicBool::new(false));
        let export = include_str!("exports/phpmyadmin.sql");
        let table = &export[export.find("CREATE TABLE").unwrap()..];
        for text in [export, table] {
            fs::write(&path, format!("\u{feff}{text}")).unwrap();
            let mut db = Connection::open_in_memory().unwrap();
            Source::parse(&path, &stop)
                .and_then(|mut dump| dump.apply(&mut db, &Settings::default(), &stop))
                .unwrap();
            let rows: i64 = db
                .query_row("SELECT count(*) FROM owned_vehicles", [], |r| r.get(0))
                .unwrap();
            assert_eq!(rows, 2);
        }
        let _ = fs::remove_dir_all(dir);
    }

    /// Files that would take good data away without saying so.
    #[test]
    fn a_partial_file_keeps_what_is_there() {
        let dir = std::env::temp_dir().join(format!("sixm-partial-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let (path, file) = (dir.join("a.sql"), dir.join("a.db"));
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = Settings::default();
        let load = |text: &str| {
            fs::write(&path, text).unwrap();
            let mut db = Connection::open(&file).unwrap();
            Source::parse(&path, &stop).and_then(|mut s| s.apply(&mut db, &cfg, &stop))
        };
        let count = |sql: &str| {
            Connection::open(&file).unwrap().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap()
        };
        // The child comes first, as in a file sorted by name; loading it again works too.
        let both = "DROP TABLE IF EXISTS `cars`;
            CREATE TABLE `cars` (`id` INT NOT NULL, `owner` INT, PRIMARY KEY (`id`),
              CONSTRAINT `o` FOREIGN KEY (`owner`) REFERENCES `people` (`id`) ON DELETE CASCADE);
            INSERT INTO `cars` VALUES (1,1),(2,2);
            DROP TABLE IF EXISTS `people`;
            CREATE TABLE `people` (`id` INT NOT NULL, `name` TEXT, PRIMARY KEY (`id`));
            INSERT INTO `people` VALUES (1,'a'),(2,'b');";
        for _ in 0..2 {
            load(both).unwrap();
            assert_eq!(count("SELECT count(*) FROM cars"), 2);
        }
        // Cut short right after the DROP.
        assert!(load("DROP TABLE IF EXISTS `people`;").unwrap_err().contains("never made again"));
        assert_eq!(count("SELECT count(*) FROM people"), 2);
        // Cut short right after the CREATE, of a table nothing points at.
        let cars = both.split_once("INSERT INTO `cars`").unwrap().0;
        let why = load(cars).unwrap_err();
        assert!(why.contains("has 2 rows now"), "{why}");
        assert_eq!(count("SELECT count(*) FROM cars"), 2);
        // Fewer rows are the owner's to decide.
        load(&format!("{cars} INSERT INTO `cars` VALUES (1,1);")).unwrap();
        assert_eq!(count("SELECT count(*) FROM cars"), 1);
        load(both).unwrap();
        // Only the parent, complete: the cars stay.
        let parent = "DROP TABLE IF EXISTS `people`;
            CREATE TABLE `people` (`id` INT NOT NULL, `name` TEXT, PRIMARY KEY (`id`));";
        load(&format!("{parent} INSERT INTO `people` VALUES (1,'x'),(2,'y');")).unwrap();
        assert_eq!(count("SELECT count(*) FROM cars"), 2);
        // Only the parent, with an owner missing: refused as a whole.
        let why = load(&format!("{parent} INSERT INTO `people` VALUES (1,'z');")).unwrap_err();
        assert!(why.contains("point at nothing"), "{why}");
        assert_eq!(count("SELECT count(*) FROM people WHERE name IN ('x','y')"), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    /// One new row can take the place of two, each by another unique column.
    #[test]
    fn rows_replaced_without_a_drop_are_counted() {
        let mut plan = dump_ddl::Plan::default();
        for sql in ["REPLACE INTO `Tags` (`id`, `label`) VALUES (1,'b(')", "replace tags VALUES (1,'b')"] {
            plan.observe(sql, 1).unwrap();
        }
        plan.observe("INSERT INTO other VALUES (1)", 2).unwrap();
        assert_eq!(plan.replaced.iter().collect::<Vec<_>>(), ["tags"]);
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE tags(id INTEGER PRIMARY KEY, label TEXT UNIQUE); INSERT INTO tags VALUES(1,'a'),(2,'b');",
        )
        .unwrap();
        let before = rows(&db, plan.replaced.iter()).unwrap();
        db.execute("REPLACE INTO tags VALUES (1,'b')", []).unwrap();
        assert_eq!(still_filled(&db, &before).unwrap(), [r#""tags" goes from 2 rows to 1"#]);
    }
}
