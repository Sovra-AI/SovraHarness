//! Filling an empty database with what an export wrote.
//!
//! An export is `SurrealQL` text with one statement to a line. Handed over in one
//! piece, all of it is made into one tree of statements before the first row goes
//! in, and most of it are the digits of vectors. That was half of the time that
//! opening an encrypted memory took, and most of the memory it needed. So the lines
//! that hold rows are read here, several at a time, and their rows are handed over
//! as values. Everything else goes in as the text it is, in its place.

use sovra_core::MemoryError;
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::types::Value;
use zeroize::Zeroizing;

use crate::{backend, ensure_ok};

/// More do not help: putting the rows in is one after the other.
const THREADS: usize = 4;
/// How many lines are held as values at a time. One has some dozens of rows.
const LINES: usize = 4 * THREADS;

/// Carries out every statement of `exported`, in order.
pub(crate) async fn load(db: &Surreal<Any>, exported: &str) -> Result<(), MemoryError> {
    let lines: Vec<&str> = exported.lines().collect();
    let mut rest = lines.as_slice();
    let mut text = Zeroizing::new(String::new());
    while let Some(first) = rest.first() {
        let lists: Vec<Rows<'_>> = rest
            .iter()
            .take(LINES)
            .map_while(|line| rows_of(line))
            .collect();
        if lists.is_empty() {
            add(&mut text, first);
            rest = &rest[1..];
            continue;
        }
        let (these, after) = rest.split_at(lists.len());
        for ((line, list), rows) in these.iter().zip(&lists).zip(read(&lists)) {
            let Some(rows) = rows else {
                add(&mut text, line);
                continue;
            };
            run(db, &mut text).await?;
            let put = db.query(list.statement).bind(("rows", rows));
            ensure_ok(put.await.map_err(|error| backend(&error))?)?;
        }
        rest = after;
    }
    run(db, &mut text).await
}

/// A line that puts rows into the database.
struct Rows<'a> {
    statement: &'static str,
    list: &'a str,
}

/// `None` for every other line. The option that keeps events and checks from
/// running for rows that had theirs lasts for one call, so it is in each.
fn rows_of(line: &str) -> Option<Rows<'_>> {
    let (statement, list) = match line.strip_prefix("INSERT RELATION ") {
        Some(list) => ("OPTION IMPORT; INSERT RELATION $rows;", list),
        None => (
            "OPTION IMPORT; INSERT $rows;",
            line.strip_prefix("INSERT ")?,
        ),
    };
    let list = list.strip_suffix(';')?;
    list.starts_with('[').then_some(Rows { statement, list })
}

/// The rows of each list, in order. `None` for one that has to go in as text.
fn read(lists: &[Rows<'_>]) -> Vec<Option<Value>> {
    std::thread::scope(|scope| {
        let readers: Vec<_> = lists
            .chunks(lists.len().div_ceil(THREADS).max(1))
            .map(|some| scope.spawn(|| some.iter().map(|rows| value_of(rows.list)).collect()))
            .collect();
        readers
            .into_iter()
            .flat_map(|reader| -> Vec<Option<Value>> {
                reader
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}

fn value_of(list: &str) -> Option<Value> {
    // Read as a value, an object that has these becomes a place on a map. In a
    // statement it stays an object.
    if list.contains("coordinates") || list.contains("geometries") {
        return None;
    }
    // What is behind a value is passed over without a word. Inside a list it is an
    // error, or one more item.
    let Ok(Value::Array(only)) = surrealdb::parse::value(&Zeroizing::new(format!("[{list}]")))
    else {
        return None;
    };
    let mut only = only.into_vec();
    let rows = only.pop()?;
    (only.is_empty() && matches!(rows, Value::Array(_))).then_some(rows)
}

fn add(text: &mut String, line: &str) {
    text.push_str(line);
    text.push('\n');
}

/// Carries out what `text` has gathered.
async fn run(db: &Surreal<Any>, text: &mut Zeroizing<String>) -> Result<(), MemoryError> {
    if text.trim().is_empty() {
        return Ok(());
    }
    let sql = Zeroizing::new(format!("OPTION IMPORT;\n{}", text.as_str()));
    text.clear();
    ensure_ok(db.query(sql.as_str()).await.map_err(|e| backend(&e))?).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encrypted::export_surrealql;

    async fn empty() -> Surreal<Any> {
        let db = surrealdb::engine::any::connect("mem://").await.unwrap();
        db.use_ns("sovra").use_db("memory").await.unwrap();
        db
    }

    async fn exported(db: &Surreal<Any>) -> String {
        String::from_utf8(export_surrealql(db).await.unwrap().to_vec()).unwrap()
    }

    /// Fills one database with `text` as a whole and one in parts, and gives back what
    /// each holds then.
    async fn both(text: &str) -> (String, String) {
        let (whole, parts) = (empty().await, empty().await);
        let done = whole.query(text).await.expect("it is right");
        ensure_ok(done).expect("it is carried out");
        load(&parts, text).await.expect("it is loaded");
        (exported(&whole).await, exported(&parts).await)
    }

    #[tokio::test]
    async fn every_kind_of_value_is_loaded_as_a_statement_would_put_it_in() {
        let db = empty().await;
        let sql = r#"
            DEFINE TABLE thing SCHEMALESS;
            DEFINE TABLE knows TYPE RELATION IN thing OUT thing;
            DEFINE INDEX by_name ON thing FIELDS name UNIQUE;
            DEFINE EVENT seen ON thing WHEN true THEN (CREATE seen SET row = $after.id);
            CREATE thing:numbers SET a = 1, b = -1.5, c = 1f, d = 12.30dec, e = NONE, f = NULL,
                g = 9223372036854775807, h = -9223372036854775808, i = -0f, j = 1e300,
                k = 0.1, l = math::inf, m = 1.0000000000000001e-7, n = [0.1f, 1f, 2, 3dec];
            CREATE thing:kinds SET a = d'2026-01-02T03:04:05.678901234Z', b = 1w2d3h4m5s6ms7us8ns,
                c = u'018f3e1e-0000-7000-8000-000000000001', d = b"00FF10", e = {1, 2, 2},
                f = thing:['x', { y: 1 }], g = thing:9, h = thing:`a b`, i = 1..=3,
                j = (1.5, -2.5), k = true, l = [], m = {}, n = thing:u'018f3e1e-0000-7000-8000-000000000001';
            CREATE thing:text SET name = "It's \"quoted\"\nINSERT [ { id: thing:no } ];\n\r\t\\ \0 \u{1F511}",
                a = 'thing:numbers', b = '2026-01-02T03:04:05Z', c = '/x/', d = '', e = '; DELETE thing; --',
                `a key` = 1, `it's` = 2, coordinates = 'not a place';
            CREATE thing:place SET like = { type: 'Point', coordinates: [1, 2] },
                more = { type: 'GeometryCollection', geometries: [] };
            RELATE thing:numbers->knows->thing:kinds SET since = 3, note = 'x';
            RELATE thing:text->knows->thing:text;
        "#;
        ensure_ok(db.query(sql).await.expect("it is right")).expect("it is carried out");
        // More lines than are read at a time. A line has fewer rows the more indexes a
        // table has.
        let many = "
            DEFINE TABLE many SCHEMALESS;
            DEFINE ANALYZER words TOKENIZERS blank FILTERS lowercase;
            DEFINE INDEX by_words ON many FIELDS words FULLTEXT ANALYZER words BM25;
            DEFINE INDEX by_vector ON many FIELDS v HNSW DIMENSION 3 DIST COSINE;
            DEFINE INDEX by_n ON many FIELDS n;
            FOR $n IN 0..1200 {
                CREATE many SET n = $n, v = [$n, 0.5, -1.25f], words = <string> $n + ' words';
            };";
        ensure_ok(db.query(many).await.expect("it is right")).expect("it is carried out");
        let text = exported(&db).await;
        assert!(
            text.lines()
                .filter(|line| line.starts_with("INSERT"))
                .count()
                > LINES
        );
        let (whole, parts) = both(&text).await;
        assert_eq!(parts, whole);
        assert_eq!(parts, text, "nothing else ran, such as the event");
    }

    #[tokio::test]
    async fn a_line_with_more_than_one_list_is_carried_out_whole() {
        for text in [
            "INSERT [ { id: thing:1 } ]; INSERT [ { id: thing:2 } ];",
            "INSERT [ { id: thing:1 } ]; CREATE thing:2;",
            "INSERT [ { id: thing:1, at: { type: 'Point', coordinates: [1, 2] } } ];\nINSERT [ { id: thing:2 } ];",
            "INSERT [ { id: thing:1, n: 1 + 1 } ];\r\nDELETE thing:1;\r\nINSERT [ { id: thing:1 } ];",
            "",
        ] {
            let (whole, parts) = both(text).await;
            assert_eq!(parts, whole, "{text}");
        }
    }

    #[tokio::test]
    async fn what_cannot_be_carried_out_is_an_error() {
        for text in [
            "INSERT [ { id: thing:1 } ];\nINSERT [ { id: thing:1 } ];",
            "INSERT [ { id: thing:1 ];",
            "INSERT [ { id: thing:1 } ];\nINSERT [ 5 ];",
            "DEFINE",
        ] {
            let db = empty().await;
            load(&db, text).await.expect_err(text);
        }
    }
}
