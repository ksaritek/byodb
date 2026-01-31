#![allow(clippy::missing_const_for_fn)]

use super::parser::{BinaryOp, ColType, ColumnDef, Expr, Parser, Statement};
use crate::kv::KV;
use crate::table::{Column, ColumnType, Row, Table, TableSchema, Value};

#[derive(Debug)]
pub enum QueryResult {
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
    },
    RowsAffected(usize),
    Created,
    Dropped,
}

pub struct Executor<'a> {
    kv: &'a mut KV,
}

impl<'a> Executor<'a> {
    pub fn new(kv: &'a mut KV) -> Self {
        Self { kv }
    }

    pub fn execute(&mut self, sql: &str) -> Result<QueryResult, String> {
        let stmt = Parser::parse(sql)?;
        self.execute_statement(stmt)
    }

    fn execute_statement(&mut self, stmt: Statement) -> Result<QueryResult, String> {
        match stmt {
            Statement::Select {
                columns,
                table,
                where_clause,
            } => self.execute_select(&columns, &table, where_clause.as_ref()),
            Statement::Insert { table, values } => self.execute_insert(&table, &values),
            Statement::Update {
                table,
                assignments,
                where_clause,
            } => self.execute_update(&table, &assignments, where_clause.as_ref()),
            Statement::Delete {
                table,
                where_clause,
            } => self.execute_delete(&table, where_clause.as_ref()),
            Statement::CreateTable { name, columns } => self.execute_create_table(&name, &columns),
            Statement::DropTable { name } => self.execute_drop_table(&name),
            Statement::CreateIndex { .. } => Err("CREATE INDEX not yet implemented".to_string()),
            Statement::DropIndex { .. } => Err("DROP INDEX not yet implemented".to_string()),
        }
    }

    fn execute_select(
        &mut self,
        columns: &[String],
        table_name: &str,
        where_clause: Option<&Expr>,
    ) -> Result<QueryResult, String> {
        let table = Table::open(self.kv, table_name).map_err(|e| e.to_string())?;
        let schema = table.schema();

        let all_rows = table.scan_all();

        let (col_names, col_indices) = if columns.len() == 1 && columns[0] == "*" {
            let names: Vec<_> = schema.columns.iter().map(|c| c.name.clone()).collect();
            let indices: Vec<_> = (0..schema.columns.len()).collect();
            (names, indices)
        } else {
            let mut names = Vec::new();
            let mut indices = Vec::new();
            for col in columns {
                if let Some((idx, c)) = schema.get_column(col) {
                    names.push(c.name.clone());
                    indices.push(idx);
                } else {
                    return Err(format!("column not found: {col}"));
                }
            }
            (names, indices)
        };

        let result_rows: Vec<Vec<Value>> = all_rows
            .into_iter()
            .filter(|row| where_clause.is_none_or(|expr| eval_where(expr, row, schema)))
            .map(|row| col_indices.iter().map(|&i| row.values[i].clone()).collect())
            .collect();

        Ok(QueryResult::Rows {
            columns: col_names,
            rows: result_rows,
        })
    }

    fn execute_insert(&mut self, table_name: &str, values: &[Expr]) -> Result<QueryResult, String> {
        let mut table = Table::open(self.kv, table_name).map_err(|e| e.to_string())?;
        let schema = table.schema().clone();

        if values.len() != schema.columns.len() {
            return Err(format!(
                "expected {} values, got {}",
                schema.columns.len(),
                values.len()
            ));
        }

        let row_values: Vec<Value> = values
            .iter()
            .zip(&schema.columns)
            .map(|(expr, col)| expr_to_value(expr, &col.col_type))
            .collect::<Result<_, _>>()?;

        let row = Row::new(row_values);
        table.insert(&row).map_err(|e| e.to_string())?;

        Ok(QueryResult::RowsAffected(1))
    }

    fn execute_update(
        &mut self,
        table_name: &str,
        assignments: &[(String, Expr)],
        where_clause: Option<&Expr>,
    ) -> Result<QueryResult, String> {
        let mut table = Table::open(self.kv, table_name).map_err(|e| e.to_string())?;
        let schema = table.schema().clone();

        let all_rows = table.scan_all();
        let mut updated = 0;

        for row in all_rows {
            if let Some(expr) = where_clause
                && !eval_where(expr, &row, &schema)
            {
                continue;
            }

            let mut new_values = row.values.clone();

            for (col_name, value_expr) in assignments {
                if let Some((idx, col)) = schema.get_column(col_name) {
                    new_values[idx] = expr_to_value(value_expr, &col.col_type)?;
                } else {
                    return Err(format!("column not found: {col_name}"));
                }
            }

            table
                .upsert(&Row::new(new_values))
                .map_err(|e| e.to_string())?;
            updated += 1;
        }

        Ok(QueryResult::RowsAffected(updated))
    }

    fn execute_delete(
        &mut self,
        table_name: &str,
        where_clause: Option<&Expr>,
    ) -> Result<QueryResult, String> {
        let mut table = Table::open(self.kv, table_name).map_err(|e| e.to_string())?;
        let schema = table.schema().clone();

        let all_rows = table.scan_all();
        let mut deleted = 0;

        let to_delete: Vec<_> = all_rows
            .into_iter()
            .filter(|row| where_clause.is_none_or(|expr| eval_where(expr, row, &schema)))
            .filter_map(|row| row.values.get(schema.primary_key).cloned())
            .collect();

        for pk in to_delete {
            table.delete(&pk).map_err(|e| e.to_string())?;
            deleted += 1;
        }

        Ok(QueryResult::RowsAffected(deleted))
    }

    fn execute_create_table(
        &mut self,
        name: &str,
        columns: &[ColumnDef],
    ) -> Result<QueryResult, String> {
        let mut table_columns = Vec::new();
        let mut primary_key = None;

        for (i, col_def) in columns.iter().enumerate() {
            match col_def {
                ColumnDef::Column {
                    name: col_name,
                    col_type,
                    primary_key: is_pk,
                } => {
                    let column_type = match col_type {
                        ColType::Int => ColumnType::Int64,
                        ColType::Text => ColumnType::String,
                        ColType::Blob => ColumnType::Bytes,
                    };

                    table_columns.push(Column {
                        name: col_name.clone(),
                        col_type: column_type,
                    });

                    if *is_pk {
                        primary_key = Some(i);
                    }
                }
            }
        }

        let pk = primary_key.ok_or("no primary key defined")?;

        let schema = TableSchema::new(name, table_columns, pk);
        Table::create(self.kv, schema).map_err(|e| e.to_string())?;

        Ok(QueryResult::Created)
    }

    fn execute_drop_table(&mut self, name: &str) -> Result<QueryResult, String> {
        crate::table::drop_table(self.kv, name).map_err(|e| e.to_string())?;
        Ok(QueryResult::Dropped)
    }
}

fn expr_to_value(expr: &Expr, col_type: &ColumnType) -> Result<Value, String> {
    match (expr, col_type) {
        (Expr::IntLit(n), ColumnType::Int64) => Ok(Value::Int64(*n)),
        (Expr::StringLit(s), ColumnType::String) => Ok(Value::String(s.clone())),
        (Expr::StringLit(s), ColumnType::Bytes) => Ok(Value::Bytes(s.as_bytes().to_vec())),
        (Expr::Null, _) => Ok(Value::Null),
        _ => Err(format!("type mismatch: {expr:?} vs {col_type:?}")),
    }
}

fn eval_where(expr: &Expr, row: &Row, schema: &TableSchema) -> bool {
    match eval_expr(expr, row, schema) {
        EvalResult::Bool(b) => b,
        _ => false,
    }
}

#[derive(Debug, Clone)]
enum EvalResult {
    Int(i64),
    Str(String),
    Bool(bool),
    Null,
}

fn eval_expr(expr: &Expr, row: &Row, schema: &TableSchema) -> EvalResult {
    match expr {
        Expr::IntLit(n) => EvalResult::Int(*n),
        Expr::StringLit(s) => EvalResult::Str(s.clone()),
        Expr::Null => EvalResult::Null,
        Expr::Column(name) => {
            if let Some((idx, _)) = schema.get_column(name) {
                match &row.values[idx] {
                    Value::Int64(n) => EvalResult::Int(*n),
                    Value::String(s) => EvalResult::Str(s.clone()),
                    Value::Bytes(b) => EvalResult::Str(String::from_utf8_lossy(b).to_string()),
                    Value::Null => EvalResult::Null,
                }
            } else {
                EvalResult::Null
            }
        }
        Expr::BinaryOp { left, op, right } => {
            let l = eval_expr(left, row, schema);
            let r = eval_expr(right, row, schema);

            match op {
                BinaryOp::And => {
                    let lb = matches!(l, EvalResult::Bool(true));
                    let rb = matches!(r, EvalResult::Bool(true));
                    EvalResult::Bool(lb && rb)
                }
                BinaryOp::Or => {
                    let lb = matches!(l, EvalResult::Bool(true));
                    let rb = matches!(r, EvalResult::Bool(true));
                    EvalResult::Bool(lb || rb)
                }
                _ => compare(&l, &r, *op),
            }
        }
    }
}

fn compare(left: &EvalResult, right: &EvalResult, op: BinaryOp) -> EvalResult {
    let result = match (left, right) {
        (EvalResult::Int(a), EvalResult::Int(b)) => match op {
            BinaryOp::Eq => a == b,
            BinaryOp::Ne => a != b,
            BinaryOp::Lt => a < b,
            BinaryOp::Le => a <= b,
            BinaryOp::Gt => a > b,
            BinaryOp::Ge => a >= b,
            _ => false,
        },
        (EvalResult::Str(a), EvalResult::Str(b)) => match op {
            BinaryOp::Eq => a == b,
            BinaryOp::Ne => a != b,
            BinaryOp::Lt => a < b,
            BinaryOp::Le => a <= b,
            BinaryOp::Gt => a > b,
            BinaryOp::Ge => a >= b,
            _ => false,
        },
        (EvalResult::Null, EvalResult::Null) => matches!(op, BinaryOp::Eq),
        _ => false,
    };

    EvalResult::Bool(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("byodb_exec_test_{name}_{}.db", std::process::id()))
    }

    #[test]
    fn test_create_table() {
        let path = temp_path("create");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut exec = Executor::new(&mut kv);

            let result = exec
                .execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)")
                .unwrap();

            assert!(matches!(result, QueryResult::Created));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_insert_select() {
        let path = temp_path("insert_select");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut exec = Executor::new(&mut kv);

            exec.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)")
                .unwrap();

            exec.execute("INSERT INTO users VALUES (1, 'Alice')")
                .unwrap();
            exec.execute("INSERT INTO users VALUES (2, 'Bob')").unwrap();

            let result = exec.execute("SELECT * FROM users").unwrap();

            if let QueryResult::Rows { columns, rows } = result {
                assert_eq!(columns, vec!["id", "name"]);
                assert_eq!(rows.len(), 2);
            } else {
                panic!("expected rows");
            }
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_select_where() {
        let path = temp_path("select_where");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut exec = Executor::new(&mut kv);

            exec.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)")
                .unwrap();
            exec.execute("INSERT INTO users VALUES (1, 'Alice')")
                .unwrap();
            exec.execute("INSERT INTO users VALUES (2, 'Bob')").unwrap();

            let result = exec
                .execute("SELECT name FROM users WHERE id = 1")
                .unwrap();

            if let QueryResult::Rows { columns, rows } = result {
                assert_eq!(columns, vec!["name"]);
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][0], Value::String("Alice".to_string()));
            } else {
                panic!("expected rows");
            }
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_update() {
        let path = temp_path("update");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut exec = Executor::new(&mut kv);

            exec.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)")
                .unwrap();
            exec.execute("INSERT INTO users VALUES (1, 'Alice')")
                .unwrap();

            let result = exec
                .execute("UPDATE users SET name = 'Updated' WHERE id = 1")
                .unwrap();

            assert!(matches!(result, QueryResult::RowsAffected(1)));

            let result = exec
                .execute("SELECT name FROM users WHERE id = 1")
                .unwrap();

            if let QueryResult::Rows { rows, .. } = result {
                assert_eq!(rows[0][0], Value::String("Updated".to_string()));
            }
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_delete() {
        let path = temp_path("delete");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut exec = Executor::new(&mut kv);

            exec.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)")
                .unwrap();
            exec.execute("INSERT INTO users VALUES (1, 'Alice')")
                .unwrap();
            exec.execute("INSERT INTO users VALUES (2, 'Bob')").unwrap();

            let result = exec.execute("DELETE FROM users WHERE id = 1").unwrap();
            assert!(matches!(result, QueryResult::RowsAffected(1)));

            let result = exec.execute("SELECT * FROM users").unwrap();
            if let QueryResult::Rows { rows, .. } = result {
                assert_eq!(rows.len(), 1);
            }
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_drop_table() {
        let path = temp_path("drop");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut exec = Executor::new(&mut kv);

            exec.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)")
                .unwrap();

            let result = exec.execute("DROP TABLE users").unwrap();
            assert!(matches!(result, QueryResult::Dropped));
        }

        fs::remove_file(&path).unwrap();
    }
}
