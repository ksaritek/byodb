# byodb

A database built from scratch in Rust, following the "Build Your Own Database" book.

## Features

- B+Tree with copy-on-write nodes
- Memory-mapped file I/O
- Free list for page management
- Range queries with iterators
- ACID transactions
- Concurrent access with RwLock
- Relational tables with schemas
- Secondary indexes
- SQL parser and executor

## Build

```bash
cargo build --release
cargo test
```

## Usage

### SQL REPL

```bash
cargo run --example sql_repl

# Or with a custom database file
cargo run --example sql_repl -- mydb.db
```

### Example Session

```
BYODB SQL Shell
Database: byodb.db
Type 'exit' to quit

sql> CREATE TABLE users (id INT PRIMARY KEY, name TEXT)
Created

sql> INSERT INTO users VALUES (1, 'Alice')
1 row(s) affected

sql> INSERT INTO users VALUES (2, 'Bob')
1 row(s) affected

sql> SELECT * FROM users
id | name
--------------------
1 | Alice
2 | Bob
(2 rows)

sql> SELECT name FROM users WHERE id = 1
name
----------
Alice
(1 rows)

sql> UPDATE users SET name = 'Alice Smith' WHERE id = 1
1 row(s) affected

sql> DELETE FROM users WHERE id = 2
1 row(s) affected

sql> DROP TABLE users
Dropped

sql> exit
Goodbye!
```

### Supported SQL

- `CREATE TABLE name (col TYPE [PRIMARY KEY], ...)`
- `DROP TABLE name`
- `INSERT INTO table VALUES (val, ...)`
- `SELECT col, ... FROM table [WHERE expr]`
- `UPDATE table SET col = val [WHERE expr]`
- `DELETE FROM table [WHERE expr]`

Types: `INT`, `TEXT`, `BLOB`

Operators: `=`, `!=`, `<`, `<=`, `>`, `>=`, `AND`, `OR`

### Library Usage

```rust
use byodb::kv::KV;
use byodb::sql::{Executor, QueryResult};

fn main() -> std::io::Result<()> {
    let mut kv = KV::open("test.db")?;
    let mut exec = Executor::new(&mut kv);

    exec.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)").unwrap();
    exec.execute("INSERT INTO users VALUES (1, 'Alice')").unwrap();

    if let Ok(QueryResult::Rows { columns, rows }) = exec.execute("SELECT * FROM users") {
        println!("{columns:?}");
        for row in rows {
            println!("{row:?}");
        }
    }
    Ok(())
}
```

## License

MIT
