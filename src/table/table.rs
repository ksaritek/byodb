use std::io;

use super::schema::{Row, TableSchema, Value};
use crate::kv::KV;

const SCHEMA_PREFIX: &[u8] = b"@sch:";
const ROW_PREFIX: &[u8] = b"@row:";

pub struct Table<'a> {
    kv: &'a mut KV,
    schema: TableSchema,
}

impl<'a> Table<'a> {
    pub fn create(kv: &'a mut KV, schema: TableSchema) -> io::Result<Self> {
        let schema_key = make_schema_key(&schema.name);
        if kv.get(&schema_key).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "table already exists",
            ));
        }

        kv.set(&schema_key, &schema.encode())?;

        Ok(Self { kv, schema })
    }

    pub fn open(kv: &'a mut KV, name: &str) -> io::Result<Self> {
        let schema_key = make_schema_key(name);
        let schema_data = kv.get(&schema_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "table not found")
        })?;

        let schema = TableSchema::decode(&schema_data).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid schema")
        })?;

        Ok(Self { kv, schema })
    }

    pub const fn schema(&self) -> &TableSchema {
        &self.schema
    }

    pub fn insert(&mut self, row: &Row) -> io::Result<()> {
        if row.values.len() != self.schema.columns.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "column count mismatch",
            ));
        }

        let pk_value = row.get(self.schema.primary_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing primary key")
        })?;

        let row_key = make_row_key(&self.schema.name, pk_value);

        if self.kv.get(&row_key).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "duplicate primary key",
            ));
        }

        self.kv.set(&row_key, &row.encode())
    }

    pub fn update(&mut self, row: &Row) -> io::Result<bool> {
        if row.values.len() != self.schema.columns.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "column count mismatch",
            ));
        }

        let pk_value = row.get(self.schema.primary_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing primary key")
        })?;

        let row_key = make_row_key(&self.schema.name, pk_value);

        if self.kv.get(&row_key).is_none() {
            return Ok(false);
        }

        self.kv.set(&row_key, &row.encode())?;
        Ok(true)
    }

    pub fn upsert(&mut self, row: &Row) -> io::Result<()> {
        if row.values.len() != self.schema.columns.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "column count mismatch",
            ));
        }

        let pk_value = row.get(self.schema.primary_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing primary key")
        })?;

        let row_key = make_row_key(&self.schema.name, pk_value);
        self.kv.set(&row_key, &row.encode())
    }

    pub fn delete(&mut self, pk_value: &Value) -> io::Result<bool> {
        let row_key = make_row_key(&self.schema.name, pk_value);
        self.kv.delete(&row_key)
    }

    pub fn get(&self, pk_value: &Value) -> Option<Row> {
        let row_key = make_row_key(&self.schema.name, pk_value);
        self.kv.get(&row_key).and_then(|data| Row::decode(&data))
    }

    pub fn scan_all(&self) -> Vec<Row> {
        let prefix = make_table_prefix(&self.schema.name);
        let end = make_table_end(&self.schema.name);

        self.kv
            .scan(&prefix, &end)
            .into_iter()
            .filter_map(|(_, v)| Row::decode(&v))
            .collect()
    }
}

pub fn list_tables(kv: &KV) -> Vec<String> {
    let start = SCHEMA_PREFIX.to_vec();
    let mut end = SCHEMA_PREFIX.to_vec();
    end.push(0xFF);

    kv.scan(&start, &end)
        .into_iter()
        .filter_map(|(k, _)| {
            if k.starts_with(SCHEMA_PREFIX) {
                String::from_utf8(k[SCHEMA_PREFIX.len()..].to_vec()).ok()
            } else {
                None
            }
        })
        .collect()
}

pub fn drop_table(kv: &mut KV, name: &str) -> io::Result<bool> {
    let schema_key = make_schema_key(name);
    if kv.get(&schema_key).is_none() {
        return Ok(false);
    }

    let prefix = make_table_prefix(name);
    let end = make_table_end(name);

    let rows: Vec<_> = kv.scan(&prefix, &end).into_iter().map(|(k, _)| k).collect();

    for key in rows {
        kv.delete(&key)?;
    }

    kv.delete(&schema_key)?;
    Ok(true)
}

fn make_schema_key(table_name: &str) -> Vec<u8> {
    let mut key = SCHEMA_PREFIX.to_vec();
    key.extend_from_slice(table_name.as_bytes());
    key
}

fn make_row_key(table_name: &str, pk: &Value) -> Vec<u8> {
    let mut key = ROW_PREFIX.to_vec();
    key.extend_from_slice(table_name.as_bytes());
    key.push(b':');
    key.extend_from_slice(&pk.as_key());
    key
}

fn make_table_prefix(table_name: &str) -> Vec<u8> {
    let mut key = ROW_PREFIX.to_vec();
    key.extend_from_slice(table_name.as_bytes());
    key.push(b':');
    key
}

fn make_table_end(table_name: &str) -> Vec<u8> {
    let mut key = ROW_PREFIX.to_vec();
    key.extend_from_slice(table_name.as_bytes());
    key.push(b':' + 1);
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::schema::{Column, ColumnType};
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("byodb_table_test_{name}_{}.db", std::process::id()))
    }

    fn create_user_schema() -> TableSchema {
        TableSchema::new(
            "users",
            vec![
                Column {
                    name: "id".to_string(),
                    col_type: ColumnType::Int64,
                },
                Column {
                    name: "name".to_string(),
                    col_type: ColumnType::String,
                },
                Column {
                    name: "email".to_string(),
                    col_type: ColumnType::String,
                },
            ],
            0,
        )
    }

    #[test]
    fn test_table_create() {
        let path = temp_path("create");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let schema = create_user_schema();
            let _table = Table::create(&mut kv, schema).unwrap();

            let tables = list_tables(&kv);
            assert_eq!(tables, vec!["users"]);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_table_insert_get() {
        let path = temp_path("insert_get");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut table = Table::create(&mut kv, create_user_schema()).unwrap();

            let row = Row::new(vec![
                Value::Int64(1),
                Value::String("Alice".to_string()),
                Value::String("alice@example.com".to_string()),
            ]);

            table.insert(&row).unwrap();

            let result = table.get(&Value::Int64(1)).unwrap();
            assert_eq!(result.values[1], Value::String("Alice".to_string()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_table_update() {
        let path = temp_path("update");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut table = Table::create(&mut kv, create_user_schema()).unwrap();

            table
                .insert(&Row::new(vec![
                    Value::Int64(1),
                    Value::String("Alice".to_string()),
                    Value::String("old@example.com".to_string()),
                ]))
                .unwrap();

            let updated = table
                .update(&Row::new(vec![
                    Value::Int64(1),
                    Value::String("Alice Updated".to_string()),
                    Value::String("new@example.com".to_string()),
                ]))
                .unwrap();

            assert!(updated);

            let result = table.get(&Value::Int64(1)).unwrap();
            assert_eq!(
                result.values[1],
                Value::String("Alice Updated".to_string())
            );
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_table_delete() {
        let path = temp_path("delete");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut table = Table::create(&mut kv, create_user_schema()).unwrap();

            table
                .insert(&Row::new(vec![
                    Value::Int64(1),
                    Value::String("Alice".to_string()),
                    Value::String("alice@example.com".to_string()),
                ]))
                .unwrap();

            assert!(table.delete(&Value::Int64(1)).unwrap());
            assert!(table.get(&Value::Int64(1)).is_none());
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_table_scan() {
        let path = temp_path("scan");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut table = Table::create(&mut kv, create_user_schema()).unwrap();

            for i in 1..=5 {
                table
                    .insert(&Row::new(vec![
                        Value::Int64(i),
                        Value::String(format!("User{i}")),
                        Value::String(format!("user{i}@example.com")),
                    ]))
                    .unwrap();
            }

            let rows = table.scan_all();
            assert_eq!(rows.len(), 5);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_drop_table() {
        let path = temp_path("drop");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();

            {
                let mut table = Table::create(&mut kv, create_user_schema()).unwrap();
                table
                    .insert(&Row::new(vec![
                        Value::Int64(1),
                        Value::String("Alice".to_string()),
                        Value::String("alice@example.com".to_string()),
                    ]))
                    .unwrap();
            }

            assert!(drop_table(&mut kv, "users").unwrap());
            assert!(list_tables(&kv).is_empty());
        }

        fs::remove_file(&path).unwrap();
    }
}
