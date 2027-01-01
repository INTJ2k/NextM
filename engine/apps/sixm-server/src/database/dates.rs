//! MySQL's date functions, for the MySQL names: the translator writes the call
//! and `register` puts what it calls on the connection. Dates are the UTC text
//! DATETIME columns hold; a text that is no date gives NULL, as in MySQL.
use super::typed::utc_ms;
use super::{DatabaseResult, SqlValue, err};
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::ValueRef;

type Answer = Option<SqlValue>;

const DAY: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// The parts of a date that are one number.
const PARTS: &[(&str, fn(&Moment) -> i64)] = &[
    ("YEAR", |m| m.year),
    ("QUARTER", |m| (m.month + 2) / 3),
    ("MONTH", |m| m.month),
    ("DAY", |m| m.day),
    ("DAYOFMONTH", |m| m.day),
    ("DAYOFYEAR", |m| m.days - year_start(m.year) + 1),
    ("DAYOFWEEK", |m| (m.weekday() + 1) % 7 + 1),
    ("WEEKDAY", Moment::weekday),
    ("HOUR", |m| m.time / 3_600_000),
    ("MINUTE", |m| m.time / 60_000 % 60),
    ("SECOND", |m| m.time / 1000 % 60),
];

/// The other functions, with the number of values each takes.
const FUNCTIONS: &[(&str, i32, fn(&[ValueRef<'_>]) -> Answer)] = &[
    ("DATE_FORMAT", 2, |v| {
        Some(format(&moment(v[0])?, text(v[1])?).into())
    }),
    ("DATEDIFF", 2, |v| {
        Some((moment(v[0])?.days - moment(v[1])?.days).into())
    }),
    ("TIMESTAMPDIFF", 3, |v| {
        difference(text(v[0])?, &moment(v[1])?, &moment(v[2])?).map(SqlValue::Integer)
    }),
    ("FROM_UNIXTIME", 1, |v| from_unixtime(v[0])),
    ("LAST_DAY", 1, |v| {
        let m = moment(v[0])?;
        let day = month_lengths(m.year)[m.month as usize - 1];
        Some(format!("{:04}-{:02}-{day:02}", m.year, m.month).into())
    }),
    ("WEEK", 1, |v| Some(moment(v[0])?.week(0).1.into())),
    ("WEEK", 2, |v| Some(moment(v[0])?.week(mode(v[1])).1.into())),
    ("YEARWEEK", 1, |v| Some(yearweek(&moment(v[0])?, 0).into())),
    ("YEARWEEK", 2, |v| {
        Some(yearweek(&moment(v[0])?, mode(v[1])).into())
    }),
];

pub(super) fn register(db: &rusqlite::Connection) -> DatabaseResult<()> {
    // DIRECTONLY keeps them out of indexes, checks and views, so that a copy
    // of the file still opens in every other program.
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_DIRECTONLY;
    for &(name, part) in PARTS {
        let call = move |context: &mut Context<'_>| {
            Ok(moment(context.get_raw(0)).map(|moment| part(&moment)))
        };
        db.create_scalar_function(own_name(name).as_str(), 1, flags, call)
            .map_err(err)?;
    }
    for &(name, count, function) in FUNCTIONS {
        let call = move |context: &mut Context<'_>| {
            let values: Vec<_> = (0..context.len()).map(|i| context.get_raw(i)).collect();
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
    matches!(name, "DAYNAME" | "MONTHNAME")
        || PARTS.iter().any(|part| part.0 == name)
        || FUNCTIONS.iter().any(|function| function.0 == name)
}

/// The SQL for a call of a `known` function, with its values already in SQL.
/// The type is written out, so that SQLite compares the answer with a bound
/// text or number as it does a column.
pub(super) fn call(name: &str, values: &[String]) -> DatabaseResult<String> {
    let list = values.join(", ");
    let own = own_name(name);
    Ok(match (name, values) {
        ("DAYNAME", _) => format!("CAST(mysql_date_format({list}, '%W') AS TEXT)"),
        ("MONTHNAME", _) => format!("CAST(mysql_date_format({list}, '%M') AS TEXT)"),
        ("FROM_UNIXTIME", [seconds, pattern]) => {
            format!("CAST(mysql_date_format({own}({seconds}), {pattern}) AS TEXT)")
        }
        ("DATE_FORMAT" | "FROM_UNIXTIME" | "LAST_DAY", _) => format!("CAST({own}({list}) AS TEXT)"),
        ("TIMESTAMPDIFF", [unit, from, to]) if unit_name(unit).is_some() => {
            format!("CAST({own}('{unit}', {from}, {to}) AS INTEGER)")
        }
        ("TIMESTAMPDIFF", _) => {
            return Err("use TIMESTAMPDIFF(unit, from, to) with SECOND, MINUTE, HOUR, DAY, WEEK, MONTH, QUARTER or YEAR".into());
        }
        _ => format!("CAST({own}({list}) AS INTEGER)"),
    })
}

/// A unit that is so many milliseconds, or so many months.
enum Unit {
    Time(i64),
    Months(i64),
}

fn unit_name(unit: &str) -> Option<Unit> {
    Some(match unit.to_ascii_uppercase().as_str() {
        "SECOND" => Unit::Time(1000),
        "MINUTE" => Unit::Time(60_000),
        "HOUR" => Unit::Time(3_600_000),
        "DAY" => Unit::Time(DAY),
        "WEEK" => Unit::Time(7 * DAY),
        "MONTH" => Unit::Months(1),
        "QUARTER" => Unit::Months(3),
        "YEAR" => Unit::Months(12),
        _ => return None,
    })
}

struct Moment {
    /// Days since 1970-01-01, and milliseconds since midnight.
    days: i64,
    time: i64,
    year: i64,
    month: i64,
    day: i64,
}

impl Moment {
    fn at(ms: i64) -> Self {
        let days = ms.div_euclid(DAY);
        // 400 years are 146097 days, so this is at most one year off.
        let mut year = 1970 + (days * 400).div_euclid(146_097);
        while year_start(year) > days {
            year -= 1;
        }
        while year_start(year + 1) <= days {
            year += 1;
        }
        let mut day = days - year_start(year) + 1;
        let mut month = 1;
        for length in month_lengths(year) {
            if day <= length {
                break;
            }
            day -= length;
            month += 1;
        }
        Self {
            days,
            time: ms.rem_euclid(DAY),
            year,
            month,
            day,
        }
    }

    /// 0 for a Monday.
    fn weekday(&self) -> i64 {
        (self.days + 3).rem_euclid(7)
    }

    /// The week, and the year it is counted in, in a mode of MySQL's WEEK():
    /// weeks start on Sunday or Monday; the first of a year has four days in it
    /// or starts in it; and days before it are week 0 or the last year's last.
    fn week(&self, mode: i64) -> (i64, i64) {
        let monday = mode & 1 != 0;
        let four_days = matches!(mode & 7, 1 | 3 | 4 | 6);
        // The first week holds January 4th, or January 7th.
        let first = |year: i64| {
            let within = year_start(year) + if four_days { 3 } else { 6 };
            within - (within + if monday { 3 } else { 4 }).rem_euclid(7)
        };
        let mut year = self.year;
        if self.days < first(year) {
            if mode & 2 == 0 {
                return (year, 0);
            }
            year -= 1;
        } else if mode & 2 != 0 && self.days >= first(year + 1) {
            year += 1;
        }
        (year, (self.days - first(year)) / 7 + 1)
    }
}

/// Days from 1970-01-01 to the first day of `year`.
fn year_start(year: i64) -> i64 {
    let before = year - 1;
    before * 365 + before.div_euclid(4) - before.div_euclid(100) + before.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
    let february = year_start(year + 1) - year_start(year) - 337;
    [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn text<'a>(value: ValueRef<'a>) -> Option<&'a str> {
    match value {
        ValueRef::Text(text) => std::str::from_utf8(text).ok(),
        _ => None,
    }
}

fn moment(value: ValueRef<'_>) -> Option<Moment> {
    let text = text(value)?;
    // MySQL takes a time without seconds too.
    let ms = if text.len() == 16 {
        utc_ms(&format!("{text}:00"))
    } else {
        utc_ms(text)
    };
    ms.map(Moment::at)
}

fn mode(value: ValueRef<'_>) -> i64 {
    match value {
        ValueRef::Integer(mode) => mode & 7,
        _ => 0,
    }
}

fn yearweek(moment: &Moment, mode: i64) -> i64 {
    let (year, week) = moment.week(mode | 2);
    year * 100 + week
}

fn from_unixtime(value: ValueRef<'_>) -> Answer {
    // Reject invalid seconds before casting. Both NaN and a negative
    // fraction smaller than a millisecond would otherwise become the epoch.
    let millis = |seconds: f64| {
        (seconds.is_finite() && seconds >= 0.0).then(|| (seconds * 1000.0) as i64)
    };
    let ms = match value {
        ValueRef::Integer(seconds) => seconds.checked_mul(1000)?,
        ValueRef::Real(seconds) => millis(seconds)?,
        _ => millis(text(value)?.trim().parse().ok()?)?,
    };
    // MySQL knows no moment before 1970 here, and no year after 9999.
    if !(0..year_start(10_000) * DAY).contains(&ms) {
        return None;
    }
    let moment = Moment::at(ms);
    let mut result = format(&moment, "%Y-%m-%d %T");
    if ms % 1000 != 0 {
        result.push_str(&format!(".{:03}", ms % 1000));
    }
    Some(result.into())
}

/// The whole units from one moment to the other.
fn difference(unit: &str, from: &Moment, to: &Moment) -> Option<i64> {
    let ms = |m: &Moment| m.days * DAY + m.time;
    Some(match unit_name(unit)? {
        Unit::Time(size) => (ms(to) - ms(from)) / size,
        Unit::Months(size) => {
            let (early, late, sign) = if ms(from) <= ms(to) {
                (from, to, 1)
            } else {
                (to, from, -1)
            };
            let months = (late.year - early.year) * 12 + late.month - early.month;
            // The last month counts once its day and time are reached.
            let short = (late.day, late.time) < (early.day, early.time);
            sign * ((months - i64::from(short)) / size)
        }
    })
}

fn format(m: &Moment, pattern: &str) -> String {
    let month = MONTHS[m.month as usize - 1];
    let weekday = WEEKDAYS[m.weekday() as usize];
    let (hour, minute, second) = (m.time / 3_600_000, m.time / 60_000 % 60, m.time / 1000 % 60);
    let twelve = (hour + 11) % 12 + 1;
    let half = if hour < 12 { "AM" } else { "PM" };
    let mut result = String::new();
    let mut letters = pattern.chars();
    while let Some(letter) = letters.next() {
        if letter != '%' {
            result.push(letter);
            continue;
        }
        let Some(letter) = letters.next() else {
            result.push('%');
            break;
        };
        let piece = match letter {
            'Y' => format!("{:04}", m.year),
            'y' => format!("{:02}", m.year % 100),
            'M' => month.to_owned(),
            'b' => month[..3].to_owned(),
            'm' => format!("{:02}", m.month),
            'c' => m.month.to_string(),
            'd' => format!("{:02}", m.day),
            'e' => m.day.to_string(),
            'D' => {
                let ending = match (m.day % 10, m.day / 10) {
                    (1, 0 | 2 | 3) => "st",
                    (2, 0 | 2) => "nd",
                    (3, 0 | 2) => "rd",
                    _ => "th",
                };
                format!("{}{ending}", m.day)
            }
            'j' => format!("{:03}", m.days - year_start(m.year) + 1),
            'W' => weekday.to_owned(),
            'a' => weekday[..3].to_owned(),
            'w' => ((m.weekday() + 1) % 7).to_string(),
            'H' => format!("{hour:02}"),
            'k' => hour.to_string(),
            'h' | 'I' => format!("{twelve:02}"),
            'l' => twelve.to_string(),
            'i' => format!("{minute:02}"),
            'S' | 's' => format!("{second:02}"),
            'f' => format!("{:06}", m.time % 1000 * 1000),
            'p' => half.to_owned(),
            'r' => format!("{twelve:02}:{minute:02}:{second:02} {half}"),
            'T' => format!("{hour:02}:{minute:02}:{second:02}"),
            'U' => format!("{:02}", m.week(0).1),
            'u' => format!("{:02}", m.week(1).1),
            'V' => format!("{:02}", m.week(2).1),
            'v' => format!("{:02}", m.week(3).1),
            'X' => format!("{:04}", m.week(2).0),
            'x' => format!("{:04}", m.week(3).0),
            other => other.to_string(),
        };
        result.push_str(&piece);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::translate;
    use rusqlite::types::ValueRef;

    /// An expression, and what MariaDB answers to `SELECT` with it.
    const ANSWERS: &[(&str, &str)] = &[
        (
            "DATE_FORMAT('2024-05-06 07:08:09', '%d/%m/%Y %H:%i:%s')",
            "06/05/2024 07:08:09",
        ),
        (
            "DATE_FORMAT('2024-05-06 07:08:09', '%W %D %M %Y, %h:%i %p')",
            "Monday 6th May 2024, 07:08 AM",
        ),
        (
            "DATE_FORMAT('2024-05-06 19:08:09', '%a %e %b %y %l %k %r %T')",
            "Mon 6 May 24 7 19 07:08:09 PM 19:08:09",
        ),
        (
            "DATE_FORMAT('2024-01-02 00:00:00', '%c-%e-%I-%h-%l-%k')",
            "1-2-12-12-12-0",
        ),
        (
            "DATE_FORMAT('2024-05-06 07:08:09.25', '%f %S %w %j')",
            "250000 09 1 127",
        ),
        (
            "DATE_FORMAT('2024-05-06', '%Y-%m-%d %H:%i')",
            "2024-05-06 00:00",
        ),
        (
            "DATE_FORMAT('2024-12-30', '%U %u %V %v %X %x')",
            "52 53 52 01 2024 2025",
        ),
        ("DATE_FORMAT('2024-05-06', '100%% %q é%')", "100% q é%"),
        ("DATE_FORMAT('2024-05-01', '%D')", "1st"),
        ("DATE_FORMAT('2024-05-02', '%D')", "2nd"),
        ("DATE_FORMAT('2024-05-03', '%D')", "3rd"),
        ("DATE_FORMAT('2024-05-11', '%D')", "11th"),
        ("DATE_FORMAT('2024-05-12', '%D')", "12th"),
        ("DATE_FORMAT('2024-05-21', '%D')", "21st"),
        ("DATE_FORMAT(NULL, '%Y')", "NULL"),
        ("DATE_FORMAT('nothing', '%Y')", "NULL"),
        ("YEAR('2024-05-06 07:08:09')", "2024"),
        ("MONTH('2024-05-06')", "5"),
        ("DAY('2024-05-06')", "6"),
        ("DAYOFMONTH('2024-05-06')", "6"),
        ("HOUR('2024-05-06 07:08:09')", "7"),
        ("MINUTE('2024-05-06 07:08')", "8"),
        ("SECOND('2024-05-06 07:08:09')", "9"),
        ("DAYOFWEEK('2024-05-06')", "2"),
        ("WEEKDAY('2024-05-06')", "0"),
        ("WEEKDAY('1969-12-28')", "6"),
        ("DAYOFYEAR('2024-12-31')", "366"),
        ("DAYNAME('2024-05-06')", "Monday"),
        ("MONTHNAME('2024-05-06')", "May"),
        ("QUARTER('2024-05-06')", "2"),
        ("LAST_DAY('2024-02-05')", "2024-02-29"),
        ("LAST_DAY('2023-02-05 10:00:00')", "2023-02-28"),
        ("WEEK('2024-01-01')", "0"),
        ("WEEK('2024-01-07')", "1"),
        ("WEEK('2024-01-01', 1)", "1"),
        ("WEEK('2027-01-01', 3)", "53"),
        ("YEARWEEK('2024-01-01')", "202353"),
        ("YEARWEEK('2024-12-30', 1)", "202501"),
        ("YEAR('2023-02-29')", "NULL"),
        ("YEAR(NULL)", "NULL"),
        (
            "DATEDIFF('2024-05-08 01:00:00', '2024-05-06 23:00:00')",
            "2",
        ),
        ("DATEDIFF('2024-01-01', '2024-03-01')", "-60"),
        ("DATEDIFF('2024-01-01', NULL)", "NULL"),
        (
            "TIMESTAMPDIFF(SECOND, '2024-05-06 00:00:00', '2024-05-06 00:01:30')",
            "90",
        ),
        (
            "TIMESTAMPDIFF(MINUTE, '2024-05-06 00:00:00', '2024-05-06 00:01:59')",
            "1",
        ),
        (
            "TIMESTAMPDIFF(HOUR, '2024-05-06 00:00:00', '2024-05-07 05:59:00')",
            "29",
        ),
        ("TIMESTAMPDIFF(DAY, '2024-05-07', '2024-05-06')", "-1"),
        (
            "TIMESTAMPDIFF(DAY, '2024-05-07 01:00:00', '2024-05-06 02:00:00')",
            "0",
        ),
        ("TIMESTAMPDIFF(WEEK, '2024-05-01', '2024-05-20')", "2"),
        ("TIMESTAMPDIFF(MONTH, '2024-01-31', '2024-02-29')", "0"),
        (
            "TIMESTAMPDIFF(MONTH, '2024-01-15 10:00:00', '2024-03-15 09:59:59')",
            "1",
        ),
        ("TIMESTAMPDIFF(MONTH, '2024-03-15', '2024-01-16')", "-1"),
        ("TIMESTAMPDIFF(QUARTER, '2024-01-01', '2024-08-01')", "2"),
        ("TIMESTAMPDIFF(YEAR, '2000-05-07', '2024-05-06')", "23"),
        ("FROM_UNIXTIME(86400)", "1970-01-02 00:00:00"),
        ("FROM_UNIXTIME(0)", "1970-01-01 00:00:00"),
        ("FROM_UNIXTIME(1714979289, '%Y-%m-%d')", "2024-05-06"),
        ("FROM_UNIXTIME('1714979289')", "2024-05-06 07:08:09"),
        ("FROM_UNIXTIME(NULL)", "NULL"),
        ("FROM_UNIXTIME(-1)", "NULL"),
        ("FROM_UNIXTIME(-0.0001)", "NULL"),
        ("FROM_UNIXTIME('-0.0001')", "NULL"),
        ("FROM_UNIXTIME('NaN')", "NULL"),
        ("FROM_UNIXTIME(0.001)", "1970-01-01 00:00:00.001"),
        (
            "DATE_ADD('2024-05-06 00:00:00', INTERVAL 1 WEEK)",
            "2024-05-13 00:00:00",
        ),
        (
            "DATE_SUB('2024-05-06 00:00:00', INTERVAL 2 WEEK)",
            "2024-04-22 00:00:00",
        ),
        (
            "DATE_ADD('2024-05-06 00:00:00', INTERVAL 1 QUARTER)",
            "2024-08-06 00:00:00",
        ),
        (
            "DATE_ADD('2024-05-06 00:00:00', INTERVAL -1 DAY)",
            "2024-05-05 00:00:00",
        ),
        (
            "DATE_ADD('2024-05-06 00:00:00', INTERVAL (1 + 2) * 2 HOUR)",
            "2024-05-06 06:00:00",
        ),
        (
            "DATE_SUB('2024-05-06 00:00:00', INTERVAL 1 + 1 DAY)",
            "2024-05-04 00:00:00",
        ),
        (
            "'2024-05-06 00:00:00' - INTERVAL 1 WEEK",
            "2024-04-29 00:00:00",
        ),
        ("UTC_TIMESTAMP() = NOW()", "1"),
        ("SYSDATE() >= NOW()", "1"),
        ("LOCALTIME() = CURRENT_TIMESTAMP()", "1"),
        ("LENGTH(CURTIME())", "8"),
        ("UTC_DATE() = CURDATE()", "1"),
        ("TIMESTAMPDIFF(DAY, NOW() - INTERVAL 7 DAY, NOW())", "7"),
        ("YEAR(NOW()) >= 2024", "1"),
    ];

    fn database() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        super::register(&db).unwrap();
        db
    }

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
        .unwrap_or_else(|why| why.to_string())
    }

    #[test]
    fn dates_answer_as_in_mysql() {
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
    fn an_unknown_unit_is_named() {
        let db = database();
        for sql in [
            "SELECT TIMESTAMPDIFF(FORTNIGHT, '2024-01-01', '2024-02-01')",
            "SELECT TIMESTAMPDIFF('2024-01-01', '2024-02-01')",
        ] {
            assert!(asked(&db, sql).contains("TIMESTAMPDIFF(unit"), "{sql}");
        }
    }

    /// `day` or `week` can also be what a table is called.
    #[test]
    fn a_table_can_have_the_name_of_a_part_of_a_date() {
        let db = database();
        for sql in [
            "CREATE TABLE day (id INT PRIMARY KEY, month INT)",
            "INSERT INTO day (id, month) VALUES (1, MONTH('2024-05-06'))",
            "CREATE TABLE shift (id INT, day INT, FOREIGN KEY (day) REFERENCES day (id))",
        ] {
            for statement in translate::plan(sql).unwrap().0 {
                db.execute(&statement, [])
                    .unwrap_or_else(|why| panic!("{statement}: {why}"));
            }
        }
        assert_eq!(asked(&db, "SELECT month FROM day"), "5");
    }
}
