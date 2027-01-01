#[test]
fn imported_tables_use_declared_types_only_on_the_compatibility_api() {
    let tmp = Scratch::new();
    let engine = Engine::new(tmp.0.clone(), Settings::default());
    let vm = vm("imports");
    vm.set("SERVER", true).unwrap();
    let session = engine.bind(&vm).unwrap();
    vm.enable_fivem(&Default::default()).unwrap();
    vm.load("mysql", include_str!("../mysql.luau")).unwrap();
    vm.load_fivem("server.lua",r#"
MySQL.ready(function()
    local function run(sql,args)
        local answer,why=MySQL.query.await(sql,args)
        assert(answer,why)
        return answer
    end
    run([[
        CREATE TABLE IF NOT EXISTS `users` (
          `id` INT(11) UNSIGNED NOT NULL AUTO_INCREMENT,
          `name` VARCHAR(80) COLLATE='utf8mb4_general_ci' NOT NULL,
          `enabled` BOOLEAN NOT NULL DEFAULT 0,
          `joined` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
          `settings` LONGTEXT NOT NULL CHECK (json_valid(`settings`)),
          PRIMARY KEY (`id`) USING BTREE,
          UNIQUE KEY `by_name` (`name`)
        ) ENGINE=InnoDB AUTO_INCREMENT=15 DEFAULT CHARSET='utf8mb4' ROW_FORMAT=DYNAMIC
    ]])
    run([[
        CREATE TABLE `vehicles` (
          `id` INTEGER NOT NULL AUTO_INCREMENT,
          `plate` VARCHAR(20) NOT NULL,
          `owner` VARCHAR(200) NOT NULL,
          `stored` TINYINT(1) NOT NULL DEFAULT 0,
          `seen` TIMESTAMP DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
          `state` TEXT CHECK (json_valid(`state`)),
          PRIMARY KEY (`id`) USING BTREE,
          KEY `by_owner` (`owner`(191)) USING BTREE,
          UNIQUE KEY `by_plate` (`plate`)
        ) ENGINE=InnoDB DEFAULT CHARSET='latin1' ROW_FORMAT=COMPACT
    ]])
    assert(MySQL.insert.await("INSERT INTO users SET name=?,enabled=?,joined=?,settings=?",{"abc",false,"1970-01-01 00:00:01.250","{}"})==15)
    local user=MySQL.single.await("SELECT enabled AS ok, joined, enabled+0 AS calculated FROM users")
    assert(user.ok==false and user.joined==1250 and user.calculated==0)
    assert(MySQL.scalar.await("SELECT enabled FROM users")==false)
    assert(MySQL.single.await("SELECT COUNT(*) FROM users WHERE id=?",{15})["COUNT(*)"]==1)
    local raw=db.one.await("SELECT enabled, joined FROM users")
    assert(raw.enabled==0 and raw.joined=="1970-01-01 00:00:01.250")
    assert(MySQL.update.await("UPDATE users SET enabled=? WHERE name=? LIMIT 1",{true,"abc"})==1)
    assert(MySQL.scalar.await("SELECT enabled FROM users")==true)
    run("INSERT INTO users(name,settings) VALUES(?,?) ON DUPLICATE KEY UPDATE enabled=0",{"abc","{}"})
    assert(MySQL.scalar.await("SELECT enabled FROM users")==false)
    run("CREATE TABLE IF NOT EXISTS users(id INT PRIMARY KEY AUTO_INCREMENT) AUTO_INCREMENT=999")
    assert(MySQL.insert.await("INSERT INTO users(name,settings) VALUES(?,?)",{"xyz","{}"})<999)
    local sql="INSERT INTO vehicles(plate,owner,stored,seen,state) VALUES(?,?,?,?,?)"
    run(sql,{"A","abc",false,"1970-01-01 00:00:03","{}"})
    run(sql,{"B","abc",false,"1970-01-01 00:00:04","{}"})
    local vehicle=MySQL.single.await("SELECT stored,seen FROM vehicles WHERE plate='A'")
    assert(vehicle.stored==false and vehicle.seen==3000)
    local stock=db.one.await("SELECT stored,seen FROM vehicles WHERE plate='A'")
    assert(stock.stored==0 and stock.seen=="1970-01-01 00:00:03")
    assert(MySQL.update.await("UPDATE vehicles SET stored=? WHERE owner=? ORDER BY id DESC LIMIT 1",{true,"abc"})==1)
    assert(MySQL.scalar.await("SELECT stored FROM vehicles WHERE plate='B'")==true)
    run(sql.." ON DUPLICATE KEY UPDATE stored=VALUES(stored)",{"A","abc",true,"1970-01-01 00:00:01","{}"})
    assert(MySQL.scalar.await("SELECT stored FROM vehicles WHERE plate='A'")==true)
    run("ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS stored TINYINT(1), ADD mileage INT DEFAULT 7")
    assert(MySQL.scalar.await("SELECT mileage FROM vehicles")==7)
    -- A failed query raises from await, as oxmysql rejects the promise it awaits.
    assert(not pcall(MySQL.query.await,"ALTER TABLE vehicles ADD temp_value INT, ADD mileage INT"))
    assert(not pcall(MySQL.query.await,"SELECT temp_value FROM vehicles"))
    assert(MySQL.update.await("DELETE FROM vehicles WHERE owner=? ORDER BY id LIMIT 1",{"abc"})==1)
    -- oxmysql takes the values of a transaction as parameters or as values.
    assert(MySQL.transaction.await({
        {query="UPDATE users SET name=? WHERE name=?",parameters={"first","abc"}},
        {query="UPDATE users SET name=? WHERE name=?",values={"second","xyz"}},
    }))
    assert(MySQL.scalar.await("SELECT COUNT(*) FROM users WHERE name IN ('first','second')")==2)
    run("TRUNCATE TABLE VEHICLES")
    assert(MySQL.insert.await(sql,{"Z","xyz",false,"1970-01-01 00:00:01","{}"})==1)
    db.run("CREATE TABLE finished(id INTEGER)")
end)
"#).unwrap();
    session.activate();
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        let errors = vm.tick();
        assert!(errors.is_empty(), "{errors:?}");
        session.pump_until(&vm, until).unwrap();
        if session.queue.borrow().is_empty()
            && matches!(
                read(
                    &engine,
                    "imports",
                    "SELECT count(*) FROM sqlite_master WHERE name='finished'"
                ),
                Ok(Answer::Scalar(Cell::Plain(SqlValue::Integer(1))))
            )
        {
            flush(&engine);
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the ported resource did not finish")
}

/// A server lists who was away, how long and since when, from a DATETIME column.
#[test]
fn mysql_date_functions_read_a_datetime_column() {
    let tmp = Scratch::new();
    let engine = Engine::new(tmp.0.clone(), Settings::default());
    let vm = vm("visits");
    vm.set("SERVER", true).unwrap();
    let session = engine.bind(&vm).unwrap();
    vm.enable_fivem(&Default::default()).unwrap();
    vm.load("mysql", include_str!("../mysql.luau")).unwrap();
    vm.load_fivem(
        "server.lua",
        r#"
MySQL.ready(function()
    MySQL.query.await("CREATE TABLE visits (name VARCHAR(50), seen DATETIME, joined DATE)")
    MySQL.insert.await("INSERT INTO visits VALUES (?, NOW() - INTERVAL ? DAY, ?)", {"Bob", 10, "2024-05-06"})
    MySQL.insert.await("INSERT INTO visits VALUES (?, FROM_UNIXTIME(?), ?)", {"Ann", os.time(), "2023-12-31"})
    local away = MySQL.query.await("SELECT name, DATEDIFF(NOW(), seen) AS days, TIMESTAMPDIFF(HOUR, seen, NOW()) AS hours FROM visits WHERE seen < DATE_SUB(NOW(), INTERVAL ? WEEK)", {1})
    assert(#away == 1 and away[1].name == "Bob" and away[1].days == 10 and away[1].hours == 240, json.encode(away))
    local joined = MySQL.single.await("SELECT DATE_FORMAT(joined, ?) AS shown, YEAR(joined) AS year FROM visits WHERE MONTH(joined) = ?", {"%d %M %Y", "5"})
    assert(joined.shown == "06 May 2024" and joined.year == 2024, json.encode(joined))
    assert(MySQL.scalar.await("SELECT name FROM visits WHERE DATE_FORMAT(joined, '%Y%m') = ?", {202312}) == "Ann")
    db.run("CREATE TABLE finished(id INTEGER)")
end)
"#,
    )
    .unwrap();
    session.activate();
    let until = Instant::now() + Duration::from_secs(30);
    let done = "SELECT count(*) FROM sqlite_master WHERE name='finished'";
    while !matches!(
        read(&engine, "visits", done),
        Ok(Answer::Scalar(Cell::Plain(SqlValue::Integer(1))))
    ) {
        assert!(Instant::now() < until, "the visits did not finish");
        let errors = vm.tick();
        assert!(errors.is_empty(), "{errors:?}");
        session.pump_until(&vm, until).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    flush(&engine);
}

/// A garage reads cars with their owners, and both tables have an id. As in
/// MySQL the last one stays, also when it is empty.
#[test]
fn the_last_of_two_columns_with_one_name_stays() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE players(id INT, name TEXT, note TEXT); INSERT INTO players VALUES(1,'Bob','a'),(2,'Ann','b');
         CREATE TABLE cars(id INT, owner INT, stored TINYINT(1), note TEXT); INSERT INTO cars VALUES(10,1,1,NULL);",
    )
    .unwrap();
    let settings = Settings::default();
    let lua = mlua::Lua::new();
    let ask = |mysql: bool, kind: &str, sql: &str| {
        let query = Query {
            mysql,
            kind: kind.into(),
            sql: sql.into(),
            params: Default::default(),
        };
        let answer = run_query(
            &db,
            &settings,
            &query,
            false,
            &mut Expansion::new(&settings),
        )?;
        lua.globals()
            .set("answer", render(&lua, answer, mysql).unwrap())
            .unwrap();
        Ok::<_, String>(())
    };
    let check = |what: &str| lua.load(what).exec().unwrap();
    let joined = "SELECT * FROM players p LEFT JOIN cars c ON c.owner = p.id ORDER BY p.id";
    ask(true, "query", joined).unwrap();
    check(
        "assert(#answer == 2 and answer[1].id == 10 and answer[1].name == 'Bob' and answer[1].stored == true)",
    );
    check("assert(answer[1].note == nil and answer[2].id == nil and answer[2].name == 'Ann')");
    ask(true, "one", joined).unwrap();
    check("assert(answer.id == 10 and answer.note == nil)");
    ask(true, "scalar", joined).unwrap();
    check("assert(answer == 1)");
    // Two columns with one name are still two: a prepared read answers the row.
    ask(
        true,
        "prepare",
        "SELECT p.id, c.id FROM players p JOIN cars c ON c.owner = p.id",
    )
    .unwrap();
    check("assert(answer.id == 10)");
    // The native names still say so.
    assert!(ask(false, "all", joined).unwrap_err().contains("distinct"));
}

/// The values of a change stay with their marks when a join comes before SET.
#[test]
fn a_joined_change_keeps_its_values_in_place() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE players (id INT, cash INT); CREATE TABLE vehicles (plate TEXT, owner INT, stored INT);
         INSERT INTO players VALUES (1, 10), (2, 20); INSERT INTO vehicles VALUES ('A', 1, 0), ('B', 2, 0);",
    )
    .unwrap();
    let settings = Settings::default();
    let lua = mlua::Lua::new();
    for (sql, values, left) in [
        (
            "UPDATE players p JOIN vehicles v ON v.owner = p.id AND v.plate = ? SET p.cash = p.cash + ? WHERE p.id = ?",
            "{ 'B', 5, 2 }",
            "10,25",
        ),
        (
            "UPDATE players p JOIN vehicles v ON v.owner = p.id AND v.plate = :plate SET p.cash = :cash",
            "{ plate = 'A', cash = 7 }",
            "7,25",
        ),
        (
            "UPDATE players p JOIN vehicles v ON v.owner = p.id AND v.plate IN (?) SET p.cash = ?",
            "{ { 'A', 'B' }, 1 }",
            "1,1",
        ),
        (
            "DELETE p FROM players p JOIN vehicles v ON v.owner = p.id AND v.plate = ? WHERE p.id = ?",
            "{ 'A', 1 }",
            "1",
        ),
    ] {
        let values = lua.load(values).eval::<Option<Table>>().unwrap();
        let query = Query {
            mysql: true,
            ..prepared("run", sql.into(), values, &settings, true).unwrap()
        };
        run_query(
            &db,
            &settings,
            &query,
            false,
            &mut Expansion::new(&settings),
        )
        .unwrap_or_else(|why| panic!("{sql}: {why}"));
        let now: String = db
            .query_row(
                "SELECT group_concat(cash ORDER BY id) FROM players",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(now, left, "{sql}");
    }
}

#[test]
fn limited_changes_reject_shadowed_or_absent_rowids() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE shadow(rowid INTEGER, v INT); CREATE TABLE absent(k INTEGER PRIMARY KEY, v INT) WITHOUT ROWID; CREATE TABLE plain(v INT); CREATE VIEW projection AS SELECT * FROM plain;").unwrap();
    for name in ["shadow", "absent", "projection"] {
        assert!(check_rowid(&db, name).is_err(), "{name}");
    }
    check_rowid(&db, "plain").unwrap();
}

/// Every way MySQL writes a second key, with the names it gives them: each
/// answer is MariaDB's.
#[test]
fn keys_are_written_and_named_as_in_mysql() {
    let ask = |db: &Connection, sql: &str| {
        let settings = Settings::default();
        let query = Query {
            mysql: true,
            kind: "query".into(),
            sql: sql.into(),
            params: Default::default(),
        };
        run_query(db, &settings, &query, false, &mut Expansion::new(&settings))
    };
    // A table with these fields beside three plain ones, after these changes.
    let after = |fields: &str, changes: &str| {
        let mut db = Connection::open_in_memory().unwrap();
        harden(&db).unwrap();
        db.authorizer(Some(authorize)).unwrap();
        let table = format!("CREATE TABLE t (id INT, x VARCHAR(20), y INT{fields})");
        for sql in
            std::iter::once(table.as_str()).chain(changes.split("; ").filter(|s| !s.is_empty()))
        {
            ask(&db, sql).map_err(|why| format!("{sql}: {why}"))?;
        }
        let Answer::Rows(rows) = ask(&db, "SHOW INDEX FROM t")? else {
            panic!("rows")
        };
        let mut keys = std::collections::BTreeMap::<String, Vec<String>>::new();
        for row in rows {
            let field = |name: &str| match &row.iter().find(|(n, _)| n == name).unwrap().1 {
                Cell::Plain(SqlValue::Text(t)) => t.clone(),
                Cell::Plain(SqlValue::Integer(n)) => n.to_string(),
                _ => panic!("{name}"),
            };
            let unique = if field("Non_unique") == "0" {
                " unique"
            } else {
                ""
            };
            keys.entry(field("Key_name") + unique)
                .or_default()
                .push(field("Column_name"));
        }
        let keys = keys
            .iter()
            .map(|(name, columns)| format!("{name} ({})", columns.join(" ")));
        Ok::<_, String>(keys.collect::<Vec<_>>().join(", "))
    };
    for (fields, changes, wanted) in [
        (", KEY (x), INDEX (y)", "", "x (x), y (y)"),
        (
            ", KEY (x), INDEX (x, y), UNIQUE KEY (x), UNIQUE INDEX (y)",
            "",
            "x (x), x_2 (x y), x_3 unique (x), y unique (y)",
        ),
        (
            ", UNIQUE (x), UNIQUE (x, y), KEY (x)",
            "",
            "x unique (x), x_2 unique (x y), x_3 (x)",
        ),
        (
            ", UNIQUE by_x (x), UNIQUE KEY by_y (y)",
            "",
            "by_x unique (x), by_y unique (y)",
        ),
        (
            ", CONSTRAINT c1 UNIQUE (x), CONSTRAINT c2 UNIQUE KEY (y)",
            "",
            "c1 unique (x), c2 unique (y)",
        ),
        (
            ", CONSTRAINT c1 UNIQUE KEY k1 (x), CONSTRAINT UNIQUE (y)",
            "",
            "k1 unique (x), y unique (y)",
        ),
        (
            ", CONSTRAINT c1 UNIQUE INDEX (x) USING BTREE COMMENT 'one of each'",
            "",
            "c1 unique (x)",
        ),
        (
            ", z INT UNIQUE, w INT UNIQUE KEY COMMENT 'one', KEY (z), KEY (w)",
            "",
            "w unique (w), w_2 (w), z unique (z), z_2 (z)",
        ),
        (
            ", KEY by_x USING BTREE (x), KEY USING BTREE (y), KEY by_xy (x, y) USING HASH, KEY c (y) COMMENT 'why'",
            "",
            "by_x (x), by_xy (x y), c (y), y (y)",
        ),
        (
            ", x_2 INT, KEY (x_2), KEY (x), KEY (x), KEY (x)",
            "",
            "x (x), x_2 (x_2), x_3 (x), x_4 (x)",
        ),
        (
            ", `Primary` INT, KEY (`Primary`)",
            "",
            "Primary_2 (Primary)",
        ),
        (
            ", KEY (x DESC, y ASC), KEY (x(5)), KEY `x_3` (y)",
            "",
            "x (x y), x_2 (x), x_3 (y)",
        ),
        (
            "",
            "ALTER TABLE t ADD INDEX by_x (x); ALTER TABLE t ADD KEY by_y (y), ADD UNIQUE KEY u (x, y)",
            "by_x (x), by_y (y), u unique (x y)",
        ),
        (
            "",
            "ALTER TABLE t ADD INDEX (x); ALTER TABLE t ADD INDEX (x), ADD KEY (x), ADD UNIQUE (x)",
            "x (x), x_2 (x), x_3 (x), x_4 unique (x)",
        ),
        (
            "",
            "ALTER TABLE t ADD UNIQUE (x), ADD UNIQUE u2 (y), ADD CONSTRAINT c UNIQUE (id), ADD CONSTRAINT c2 UNIQUE KEY k2 (id, y)",
            "c unique (id), k2 unique (id y), u2 unique (y), x unique (x)",
        ),
        (
            "",
            "ALTER TABLE t ADD KEY i USING HASH (x) COMMENT 'a' USING BTREE; CREATE INDEX i2 ON t (y) COMMENT 'b'",
            "i (x), i2 (y)",
        ),
        (
            "",
            "ALTER TABLE t ADD COLUMN z INT, ADD INDEX (z); ALTER TABLE t ADD COLUMN w INT UNIQUE, ADD v INT UNIQUE KEY AFTER x",
            "v unique (v), w unique (w), z (z)",
        ),
        (
            "",
            "ALTER TABLE t ADD COLUMN IF NOT EXISTS y INT UNIQUE; ALTER TABLE t ADD COLUMN IF NOT EXISTS y INT UNIQUE",
            "y unique (y)",
        ),
        (
            ", KEY a (x)",
            "ALTER TABLE t ADD INDEX IF NOT EXISTS a (y); ALTER TABLE t ADD UNIQUE INDEX IF NOT EXISTS c (id)",
            "a (x), c unique (id)",
        ),
        (
            "",
            "ALTER TABLE t ADD INDEX IF NOT EXISTS (x); ALTER TABLE t ADD INDEX IF NOT EXISTS (x)",
            "x (x)",
        ),
        (
            ", KEY a (x), KEY b (y), UNIQUE c (id)",
            "ALTER TABLE t DROP INDEX a; ALTER TABLE t DROP KEY b, DROP INDEX c",
            "",
        ),
        (
            ", KEY a (x)",
            "ALTER TABLE t DROP INDEX a, ADD INDEX a (y)",
            "a (y)",
        ),
        (
            ", KEY a (x)",
            "ALTER TABLE t ADD INDEX a (y), ADD INDEX (x), DROP INDEX a, DROP INDEX IF EXISTS x",
            "a (y), x (x)",
        ),
        (
            ", KEY a (x), KEY b (y)",
            "ALTER TABLE t DROP INDEX IF EXISTS nope, DROP INDEX IF EXISTS a",
            "b (y)",
        ),
        (
            ", KEY a (x), KEY b (y)",
            "DROP INDEX IF EXISTS a ON t; DROP INDEX IF EXISTS nope ON t; DROP INDEX b ON t",
            "",
        ),
        (
            ", UNIQUE (x), z INT UNIQUE",
            "DROP INDEX x ON t; ALTER TABLE t DROP INDEX z",
            "",
        ),
        // A table's keys go with it to its new name.
        (
            ", UNIQUE (x), KEY k (y)",
            "ALTER TABLE t RENAME TO old; CREATE TABLE t (x INT UNIQUE, y INT, KEY k (y, x))",
            "k (y x), x unique (x)",
        ),
        (
            ", UNIQUE (x), KEY k (y)",
            "ALTER TABLE t RENAME TO old; ALTER TABLE old ADD INDEX (x), DROP INDEX k; ALTER TABLE old RENAME TO t",
            "x unique (x), x_2 (x)",
        ),
    ] {
        assert_eq!(
            after(fields, changes).as_deref(),
            Ok(wanted),
            "{fields} {changes}"
        );
    }
    for (fields, changes) in [
        (", KEY (x), KEY x (y)", ""),
        (", KEY a (x)", "ALTER TABLE t ADD INDEX a (y)"),
        ("", "ALTER TABLE t ADD INDEX (nope)"),
        ("", "ALTER TABLE t DROP INDEX nope"),
        ("", "ALTER TABLE t ADD COLUMN UNIQUE"),
        (
            "",
            "INSERT INTO t VALUES (1, 'a', 1), (2, 'A', 2); ALTER TABLE t ADD UNIQUE (x)",
        ),
        (
            ", UNIQUE (x)",
            "INSERT INTO t VALUES (1, 'a', 1); INSERT INTO t VALUES (2, 'A', 2)",
        ),
        (
            ", z INT UNIQUE",
            "INSERT INTO t VALUES (1, 'a', 1, 5); INSERT INTO t VALUES (2, 'b', 2, 5)",
        ),
    ] {
        assert!(after(fields, changes).is_err(), "{fields} {changes}");
    }
    // What SQLite can't add to a table says so.
    for (change, why) in [
        ("ADD PRIMARY KEY (id)", "in CREATE TABLE"),
        ("ADD CONSTRAINT k PRIMARY KEY (id)", "in CREATE TABLE"),
        ("ADD FOREIGN KEY (y) REFERENCES t (id)", "in CREATE TABLE"),
        (
            "ADD CONSTRAINT f FOREIGN KEY (y) REFERENCES t (id)",
            "in CREATE TABLE",
        ),
        ("ADD FULLTEXT KEY f (x)", "full text index"),
        ("ADD UNIQUE KEY u (x(5))", "prefix lengths"),
    ] {
        let said = after("", &format!("ALTER TABLE t {change}")).unwrap_err();
        assert!(said.contains(why), "{change}: {said}");
    }
    // Table names are the same in any case, so their keys are too.
    assert_eq!(
        after(
            "",
            "ALTER TABLE T ADD INDEX (x); ALTER TABLE t ADD INDEX (x)"
        )
        .as_deref(),
        Ok("x (x), x_2 (x)")
    );
}

/// Scripts look whether a table or a column is there before they make it.
/// qbx_core asks information_schema.TABLES, others SHOW TABLES.
#[test]
fn scripts_can_ask_which_tables_and_columns_there_are() {
    let mut db = Connection::open_in_memory().unwrap();
    harden(&db).unwrap();
    db.authorizer(Some(authorize)).unwrap();
    let settings = Settings::default();
    let ask = |db: &Connection, sql: &str, kind: &str, params: &[&str]| {
        let params = params.iter().enumerate();
        let query = Query {
            mysql: true,
            kind: kind.into(),
            sql: sql.into(),
            params: params
                .map(|(i, p)| ((i + 1).to_string(), SqlValue::Text((*p).into())))
                .collect(),
        };
        run_query(db, &settings, &query, false, &mut Expansion::new(&settings))
    };
    let shown = |answer: DatabaseResult<Answer>| -> Vec<Vec<String>> {
        let Answer::Rows(rows) = answer.unwrap() else {
            panic!("expected rows")
        };
        let cell = |(name, cell)| match cell {
            Cell::Plain(SqlValue::Text(t)) => format!("{name}={t}"),
            Cell::Plain(SqlValue::Integer(n)) => format!("{name}={n}"),
            Cell::Plain(SqlValue::Null) => format!("{name}=NULL"),
            _ => panic!("{name}"),
        };
        rows.into_iter()
            .map(|row| row.into_iter().map(cell).collect())
            .collect()
    };
    let rows = |db: &Connection, sql: &str| shown(ask(db, sql, "query", &[]));
    let all = "SELECT TABLE_NAME AS name FROM information_schema.TABLES ORDER BY TABLE_NAME";
    let columns = "SELECT COLUMN_NAME AS name FROM INFORMATION_SCHEMA.COLUMNS";
    // Before the first table there is nothing, and no error.
    for nothing in [all, columns, "SHOW TABLES"] {
        assert!(rows(&db, nothing).is_empty(), "{nothing}");
    }
    ask(&db, "CREATE TABLE players (id INT(11) NOT NULL AUTO_INCREMENT, name VARCHAR(60) NOT NULL, job VARCHAR(12) DEFAULT 'it''s', PRIMARY KEY (id))", "run", &[]).unwrap();
    ask(
        &db,
        "CREATE TABLE bans (license VARCHAR(50) PRIMARY KEY)",
        "run",
        &[],
    )
    .unwrap();

    let number = |db: &Connection, sql: &str, params: &[&str]| match ask(db, sql, "scalar", params)
    {
        Ok(Answer::Scalar(Cell::Plain(SqlValue::Integer(n)))) => n,
        Err(why) => panic!("{sql}: {why}"),
        _ => panic!("{sql}: expected a number"),
    };
    for (sql, params, wanted) in [
        (
            "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_NAME = 'players' AND TABLE_SCHEMA in (SELECT DATABASE())",
            vec![],
            1,
        ),
        (
            "SELECT COUNT(*) FROM `information_schema`.`tables` WHERE table_schema = DATABASE() AND table_name = ?",
            vec!["PLAYERS"],
            1,
        ),
        (
            "SELECT COUNT(*) FROM information_schema.tables t WHERE t.table_name IN (?, ?)",
            vec!["bans", "missing"],
            1,
        ),
        (
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = SCHEMA() AND table_name = 'missing'",
            vec![],
            0,
        ),
        (
            "SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND COLUMN_NAME = ?",
            vec!["players", "Job"],
            1,
        ),
        (
            "SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_NAME = 'players' AND COLUMN_NAME = 'phone'",
            vec![],
            0,
        ),
    ] {
        assert_eq!(number(&db, sql, &params), wanted, "{sql}");
    }
    assert_eq!(rows(&db, all), [["name=bans"], ["name=players"]]);
    assert_eq!(
        rows(&db, "SHOW TABLES"),
        [["Tables_in_main=bans"], ["Tables_in_main=players"]]
    );
    assert_eq!(
        rows(&db, "SHOW TABLES LIKE 'PLAY%'"),
        [["Tables_in_main (PLAY%)=players"]]
    );
    assert!(rows(&db, "SHOW TABLES LIKE 'missing'").is_empty());
    assert_eq!(
        rows(
            &db,
            "SELECT COLUMN_NAME, ORDINAL_POSITION, DATA_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, EXTRA FROM information_schema.columns WHERE table_name = 'players' AND column_name <> 'name'"
        ),
        [
            [
                "COLUMN_NAME=id",
                "ORDINAL_POSITION=1",
                "DATA_TYPE=integer",
                "IS_NULLABLE=NO",
                "COLUMN_KEY=PRI",
                "COLUMN_DEFAULT=NULL",
                "EXTRA=auto_increment"
            ],
            [
                "COLUMN_NAME=job",
                "ORDINAL_POSITION=3",
                "DATA_TYPE=text",
                "IS_NULLABLE=YES",
                "COLUMN_KEY=",
                "COLUMN_DEFAULT=it's",
                "EXTRA="
            ],
        ]
    );
    // A big server, with a view left over from a table that is gone.
    for n in 0..60 {
        let fields: Vec<_> = (0..12).map(|i| format!("field_{i} INT")).collect();
        ask(
            &db,
            &format!("CREATE TABLE big_{n} ({})", fields.join(", ")),
            "run",
            &[],
        )
        .unwrap();
    }
    db.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    db.execute_batch(
        "CREATE TABLE gone(x INT); CREATE VIEW old AS SELECT x FROM gone; DROP TABLE gone;",
    )
    .unwrap();
    db.authorizer(Some(authorize)).unwrap();
    assert_eq!(
        number(&db, "SELECT COUNT(*) FROM information_schema.columns", &[]),
        60 * 12 + 4
    );
    assert_eq!(
        number(
            &db,
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_type = 'BASE TABLE'",
            &[]
        ),
        62
    );
    // Words in quotes stay words, and the schema can only be read.
    assert_eq!(
        rows(&db, "SELECT 'information_schema.columns' AS a"),
        [["a=information_schema.columns"]]
    );
    for refused in [
        "DELETE FROM information_schema.tables",
        "SELECT TABLE_NAME FROM information_schema.ROUTINES",
        "SHOW TABLES FROM other",
        "SHOW TABLES LIKE ?",
    ] {
        assert!(ask(&db, refused, "query", &[]).is_err(), "{refused}");
    }
}

/// `7 / 2` is 3.5 in MySQL and 3 in SQLite: a tax or a sale price came out
/// wrong without an error.
#[test]
fn a_mysql_division_keeps_its_fraction() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE cars (id INT, fuel INT, price NUMERIC, note TEXT COLLATE NOCASE, PRIMARY KEY (id));
         INSERT INTO cars VALUES (1, 7, 7, 'a/b'), (2, -7, 100, NULL)",
    )
    .unwrap();
    let settings = Settings::default();
    let ask = |mysql: bool, sql: &str, values: &[i64]| {
        let params = values.iter().enumerate();
        let query = Query {
            mysql,
            kind: "query".into(),
            sql: sql.into(),
            params: params
                .map(|(i, n)| ((i + 1).to_string(), SqlValue::Integer(*n)))
                .collect(),
        };
        let answer = run_query(
            &db,
            &settings,
            &query,
            false,
            &mut Expansion::new(&settings),
        );
        match answer.unwrap_or_else(|why| panic!("{sql}: {why}")) {
            Answer::Rows(rows) => {
                let cells = rows.into_iter().flatten().map(|(_, cell)| match cell {
                    Cell::Plain(SqlValue::Integer(n)) => n.to_string(),
                    Cell::Plain(SqlValue::Real(n)) => n.to_string(),
                    Cell::Plain(SqlValue::Text(text)) => text,
                    _ => "NULL".into(),
                });
                cells.collect::<Vec<_>>().join(" ")
            }
            _ => String::new(),
        }
    };
    // As MariaDB 10.11 answers, but for the zeros it writes at the end.
    for (sql, values, wanted) in [
        ("SELECT 7 / 2", &[][..], "3.5"),
        ("SELECT ? / ?", &[7, 2], "3.5"),
        (
            "SELECT 100 / 8 / 2, 2 * 7 / 4, 9 - 7 / 2, 7 / 2 * 2, -7 / 2",
            &[],
            "6.25 3.5 5.5 7 -3.5",
        ),
        ("SELECT 5 / 0, 6 / 3", &[], "NULL 2"),
        (
            "SELECT fuel / 2, price / 8 FROM cars WHERE id = 1",
            &[],
            "3.5 0.875",
        ),
        ("SELECT id FROM cars WHERE fuel / 2 > 3", &[], "1"),
        (
            "SELECT ROUND(fuel / 2), 'a / b', note FROM cars WHERE id = 1",
            &[],
            "4 a / b a/b",
        ),
        // The column decides: an integer one rounds.
        (
            "UPDATE cars SET fuel = fuel / 2, price = price / 2; SELECT fuel, price FROM cars",
            &[],
            "4 3.5 -4 50",
        ),
        (
            "UPDATE `cars` AS c SET `fuel` = IF(c.id = 1, c.fuel / ?, 1), note = 'x' WHERE c.id / 1 = 1; SELECT fuel, note FROM cars WHERE id = 1",
            &[8],
            "1 x",
        ),
        (
            "UPDATE cars SET fuel = 9 / 2 WHERE id = 2 LIMIT 1; SELECT fuel FROM cars",
            &[],
            "1 5",
        ),
        (
            "INSERT INTO cars (id, fuel) VALUES (2, 0) ON DUPLICATE KEY UPDATE fuel = fuel / 2, price = 1 / 4; SELECT fuel, price FROM cars WHERE id = 2",
            &[],
            "3 0.25",
        ),
        (
            "INSERT INTO cars (id, price, fuel) VALUES (3, 7 / 2, 7 / 2), (4, 1, (1 + 4) / 2); SELECT fuel, price FROM cars WHERE id > 2",
            &[],
            "4 3.5 3 1",
        ),
        (
            "REPLACE INTO cars VALUES (3, 9 / 2, 9 / 2, 'x'); SELECT fuel, price FROM cars WHERE id = 3",
            &[],
            "5 4.5",
        ),
        (
            "INSERT INTO cars SET id = 5, fuel = 1 / 2, price = 1 / 2; SELECT fuel, price FROM cars WHERE id = 5",
            &[],
            "1 0.5",
        ),
        (
            "UPDATE cars SET note = 'mysql_whole_0', fuel = 7 / 2 WHERE id = 1; SELECT note, fuel FROM cars WHERE id = 1",
            &[],
            "mysql_whole_0 4",
        ),
    ] {
        let mut answer = String::new();
        for (place, sql) in sql.split("; ").enumerate() {
            answer = ask(true, sql, if place == 0 { values } else { &[] });
        }
        assert_eq!(answer, wanted, "{sql}");
    }
    assert_eq!(
        ask(false, "SELECT 7 / 2 AS x", &[]),
        "3",
        "db.* keeps SQLite's"
    );
}

/// A shop takes money without going below zero and lists its best customers,
/// with functions only MySQL has. `db.*` keeps SQLite's own.
#[test]
fn mysql_functions_work_with_bound_values() {
    let tmp = Scratch::new();
    let engine = Engine::new(tmp.0.clone(), Settings::default());
    let vm = vm("shop");
    vm.set("SERVER", true).unwrap();
    let session = engine.bind(&vm).unwrap();
    vm.enable_fivem(&Default::default()).unwrap();
    vm.load("mysql", include_str!("../mysql.luau")).unwrap();
    vm.load_fivem(
        "server.lua",
        r#"
MySQL.ready(function()
    MySQL.query.await("CREATE TABLE players (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(50), cash INT)")
    MySQL.insert.await("INSERT INTO players (name, cash) VALUES (?, ?), (?, ?)", {"Bob", 40, "Ann", 90})
    assert(MySQL.update.await("UPDATE players SET cash = GREATEST(cash - ?, 0) WHERE name = ?", {50, "Bob"}) == 1)
    assert(MySQL.update.await("UPDATE players SET cash = LEAST(cash + ?, 100) WHERE name = ?", {50, "Ann"}) == 1)
    local rows = MySQL.query.await("SELECT LEFT(name, 1) AS initial, cash FROM players ORDER BY FIELD(name, ?, ?)", {"Ann", "Bob"})
    assert(rows[1].initial == "A" and rows[1].cash == 100, json.encode(rows))
    assert(rows[2].initial == "B" and rows[2].cash == 0, json.encode(rows))
    assert(MySQL.scalar.await("SELECT name FROM players WHERE FLOOR(cash / 10) = ?", {"10"}) == "Ann")
    assert(MySQL.scalar.await("SELECT FORMAT(1234.5, ?)", {2}) == "1,234.50")
    assert(db.scalar.await("SELECT format('%d-%s', 5, 'x')") == "5-x")
    db.run("CREATE TABLE finished(id INTEGER)")
end)
"#,
    )
    .unwrap();
    session.activate();
    let until = Instant::now() + Duration::from_secs(30);
    let done = "SELECT count(*) FROM sqlite_master WHERE name='finished'";
    while !matches!(
        read(&engine, "shop", done),
        Ok(Answer::Scalar(Cell::Plain(SqlValue::Integer(1))))
    ) {
        assert!(Instant::now() < until, "the shop did not finish");
        let errors = vm.tick();
        assert!(errors.is_empty(), "{errors:?}");
        session.pump_until(&vm, until).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    flush(&engine);
}

/// Spellings MySQL takes that stopped with a syntax error.
#[test]
fn other_mysql_spellings_run() {
    let settings = Settings::default();
    let ask = |db: &Connection, sql: &str| -> DatabaseResult<String> {
        let query = Query {
            mysql: true,
            kind: "query".into(),
            sql: sql.into(),
            params: Default::default(),
        };
        match run_query(db, &settings, &query, false, &mut Expansion::new(&settings))? {
            Answer::Rows(rows) => {
                let row = |row: Vec<(String, Cell)>| {
                    let cells = row.into_iter().map(|(_, cell)| match cell {
                        Cell::Plain(SqlValue::Integer(n)) => n.to_string(),
                        Cell::Plain(SqlValue::Text(text)) => text,
                        _ => "NULL".into(),
                    });
                    cells.collect::<Vec<_>>().join(" ")
                };
                Ok(rows.into_iter().map(row).collect::<Vec<_>>().join(", "))
            }
            _ => Ok(String::new()),
        }
    };
    let items = "SELECT name, amount FROM items ORDER BY name";
    // As MariaDB 10.11 answers, but for the type in DESCRIBE.
    for (sql, wanted) in [
        ("SELECT 1 FROM DUAL", "1"),
        (
            "INSERT INTO items (name, amount) SELECT 'tea', 4 FROM DUAL WHERE NOT EXISTS (SELECT 1 FROM items WHERE name = 'tea')",
            "bread 5, tea 4, water 2",
        ),
        (
            "INSERT INTO items (name, amount) SELECT 'tea', 4 FROM dual WHERE NOT EXISTS (SELECT 1 FROM items WHERE name = 'bread')",
            "bread 5, water 2",
        ),
        (
            "SELECT amount FROM items WHERE name = 'bread' FOR UPDATE",
            "5",
        ),
        (
            "SELECT name FROM (SELECT name FROM items WHERE amount = 2 LOCK IN SHARE MODE) AS i",
            "water",
        ),
        (
            "SELECT name FROM items FORCE INDEX (amount) WHERE amount > 2",
            "bread",
        ),
        (
            "SELECT i.name FROM items i USE INDEX FOR ORDER BY (amount, `PRIMARY`) ORDER BY i.amount",
            "water, bread",
        ),
        ("INSERT items VALUES ('tea', 4)", "bread 5, tea 4, water 2"),
        (
            "INSERT IGNORE items VALUE ('tea', 7 / 2)",
            "bread 5, tea 4, water 2",
        ),
        (
            "REPLACE LOW_PRIORITY items (name, amount) VALUE ('bread', 9 / 2)",
            "bread 5, water 2",
        ),
        (
            "INSERT IGNORE items VALUE ('tea', 4), ('bread', 9)",
            "bread 5, tea 4, water 2",
        ),
        (
            "INSERT LOW_PRIORITY INTO items (name) VALUE ('tea')",
            "bread 5, tea 1, water 2",
        ),
        (
            "INSERT INTO items () VALUES ('tea', 4) ON DUPLICATE KEY UPDATE amount = 0",
            "bread 5, tea 4, water 2",
        ),
        ("REPLACE items VALUES ('bread', 9)", "bread 9, water 2"),
        (
            "REPLACE INTO items SET name = 'bread', amount = 3",
            "bread 3, water 2",
        ),
        (
            "DESCRIBE items",
            "name text NO PRI NULL , amount int NO  1 ",
        ),
        ("DESC `items`", "name text NO PRI NULL , amount int NO  1 "),
    ] {
        let db = Connection::open_in_memory().unwrap();
        ask(&db, "CREATE TABLE items (name VARCHAR(20) PRIMARY KEY, amount INT NOT NULL DEFAULT 1, KEY amount (amount))").unwrap();
        ask(&db, "INSERT INTO items VALUES ('bread', 5), ('water', 2)").unwrap();
        let mut answer = ask(&db, sql).unwrap_or_else(|why| panic!("{sql}: {why}"));
        if ["INSERT", "REPLACE"]
            .iter()
            .any(|verb| sql.starts_with(verb))
        {
            answer = ask(&db, items).unwrap();
        }
        assert_eq!(answer, wanted, "{sql}");
    }
    let db = Connection::open_in_memory().unwrap();
    for sql in [
        "CREATE TABLE a (id INT AUTO_INCREMENT PRIMARY KEY, value INT DEFAULT 7)",
        "INSERT INTO a () VALUES ()",
        "INSERT INTO a (value) VALUE (8)",
        "RENAME TABLE a TO b",
        "CREATE TABLE c (id INT)",
    ] {
        ask(&db, sql).unwrap_or_else(|why| panic!("{sql}: {why}"));
    }
    assert_eq!(ask(&db, "SELECT id, value FROM b").unwrap(), "1 7, 2 8");
    ask(&db, "DROP TABLE IF EXISTS b, missing, `c`").unwrap();
    assert_eq!(ask(&db, "SHOW TABLES").unwrap(), "");
    for refused in [
        "RENAME TABLE a TO b, c TO d",
        "DROP TABLE a, b c",
        "SELECT 1 FROM a USE INDEX",
    ] {
        assert!(ask(&db, refused).is_err(), "{refused}");
    }
}
