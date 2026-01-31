use std::io::{self, BufRead, Write};

use byodb::kv::KV;
use byodb::sql::{Executor, QueryResult};
use byodb::table::Value;

fn main() -> io::Result<()> {
    let db_path = std::env::args().nth(1).unwrap_or_else(|| "byodb.db".into());
    let mut kv = KV::open(&db_path)?;

    println!("BYODB SQL Shell");
    println!("Database: {db_path}");
    println!("Type 'exit' to quit\n");

    let stdin = io::stdin();
    loop {
        print!("sql> ");
        io::stdout().flush()?;

        let mut line = String::new();
        if stdin.lock().read_line(&mut line)? == 0 {
            break;
        }

        let sql = line.trim();
        if sql.is_empty() {
            continue;
        }
        if sql == "exit" || sql == "quit" {
            break;
        }

        let mut exec = Executor::new(&mut kv);
        match exec.execute(sql) {
            Ok(result) => print_result(&result),
            Err(e) => eprintln!("Error: {e}"),
        }
    }

    println!("Goodbye!");
    Ok(())
}

fn print_result(result: &QueryResult) {
    match result {
        QueryResult::Rows { columns, rows } => {
            println!("{}", columns.join(" | "));
            println!("{}", "-".repeat(columns.len() * 10));
            for row in rows {
                let vals: Vec<_> = row.iter().map(format_value).collect();
                println!("{}", vals.join(" | "));
            }
            println!("({} rows)\n", rows.len());
        }
        QueryResult::RowsAffected(n) => println!("{n} row(s) affected\n"),
        QueryResult::Created => println!("Created\n"),
        QueryResult::Dropped => println!("Dropped\n"),
    }
}

fn format_value(v: &Value) -> String {
    match v {
        Value::Int64(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Bytes(b) => format!("{b:?}"),
        Value::Null => "NULL".into(),
    }
}
