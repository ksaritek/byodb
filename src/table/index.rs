#![allow(clippy::cast_possible_truncation)]

use std::io;

use super::schema::{Row, TableSchema, Value};
use crate::kv::KV;

const INDEX_PREFIX: &[u8] = b"@idx:";
const INDEX_META_PREFIX: &[u8] = b"@idm:";

#[derive(Debug, Clone)]
pub struct IndexDef {
    pub name: String,
    pub table_name: String,
    pub column_idx: usize,
    pub unique: bool,
}

impl IndexDef {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();

        let name_bytes = self.name.as_bytes();
        buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        buf.extend_from_slice(name_bytes);

        let table_bytes = self.table_name.as_bytes();
        buf.extend_from_slice(&(table_bytes.len() as u16).to_le_bytes());
        buf.extend_from_slice(table_bytes);

        buf.extend_from_slice(&(self.column_idx as u16).to_le_bytes());
        buf.push(u8::from(self.unique));

        buf
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        use byteorder::{ByteOrder, LittleEndian};

        let mut offset = 0;

        if data.len() < 2 {
            return None;
        }
        let name_len = LittleEndian::read_u16(&data[offset..]) as usize;
        offset += 2;

        if data.len() < offset + name_len {
            return None;
        }
        let name = String::from_utf8(data[offset..offset + name_len].to_vec()).ok()?;
        offset += name_len;

        if data.len() < offset + 2 {
            return None;
        }
        let table_len = LittleEndian::read_u16(&data[offset..]) as usize;
        offset += 2;

        if data.len() < offset + table_len {
            return None;
        }
        let table_name = String::from_utf8(data[offset..offset + table_len].to_vec()).ok()?;
        offset += table_len;

        if data.len() < offset + 3 {
            return None;
        }
        let column_idx = LittleEndian::read_u16(&data[offset..]) as usize;
        offset += 2;

        let unique = data[offset] != 0;

        Some(Self {
            name,
            table_name,
            column_idx,
            unique,
        })
    }
}

pub struct SecondaryIndex<'a> {
    kv: &'a mut KV,
    def: IndexDef,
    schema: TableSchema,
}

impl<'a> SecondaryIndex<'a> {
    pub fn create(
        kv: &'a mut KV,
        name: &str,
        table_name: &str,
        column_idx: usize,
        unique: bool,
        schema: TableSchema,
    ) -> io::Result<Self> {
        let def = IndexDef {
            name: name.to_string(),
            table_name: table_name.to_string(),
            column_idx,
            unique,
        };

        let meta_key = make_index_meta_key(&def.name);
        if kv.get(&meta_key).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "index already exists",
            ));
        }

        kv.set(&meta_key, &def.encode())?;

        Ok(Self { kv, def, schema })
    }

    pub fn open(kv: &'a mut KV, name: &str, schema: TableSchema) -> io::Result<Self> {
        let meta_key = make_index_meta_key(name);
        let def_data = kv.get(&meta_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "index not found")
        })?;

        let def = IndexDef::decode(&def_data).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid index definition")
        })?;

        Ok(Self { kv, def, schema })
    }

    pub const fn def(&self) -> &IndexDef {
        &self.def
    }

    pub fn index_row(&mut self, row: &Row) -> io::Result<()> {
        let indexed_value = row.get(self.def.column_idx).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing indexed column")
        })?;

        let pk_value = row.get(self.schema.primary_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing primary key")
        })?;

        if self.def.unique {
            let existing = self.lookup(indexed_value);
            if !existing.is_empty() && existing[0] != pk_value.as_key() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "unique constraint violation",
                ));
            }
        }

        let index_key = make_index_key(&self.def.name, indexed_value, pk_value);
        self.kv.set(&index_key, &[])
    }

    pub fn unindex_row(&mut self, row: &Row) -> io::Result<bool> {
        let indexed_value = row.get(self.def.column_idx).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing indexed column")
        })?;

        let pk_value = row.get(self.schema.primary_key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "missing primary key")
        })?;

        let index_key = make_index_key(&self.def.name, indexed_value, pk_value);
        self.kv.delete(&index_key)
    }

    pub fn lookup(&self, value: &Value) -> Vec<Vec<u8>> {
        let prefix = make_index_prefix(&self.def.name, value);
        let mut end = prefix.clone();
        if let Some(last) = end.last_mut() {
            *last = last.wrapping_add(1);
        } else {
            end.push(0);
        }

        self.kv
            .scan(&prefix, &end)
            .into_iter()
            .filter_map(|(k, _)| extract_pk_from_index_key(&k, &prefix))
            .collect()
    }

    pub fn scan_range(&self, start: &Value, end: &Value) -> Vec<Vec<u8>> {
        let start_key = make_index_prefix(&self.def.name, start);
        let end_key = make_index_prefix(&self.def.name, end);

        self.kv
            .scan(&start_key, &end_key)
            .into_iter()
            .filter_map(|(k, _)| {
                let prefix_len = INDEX_PREFIX.len() + self.def.name.len() + 1;
                if k.len() > prefix_len {
                    Some(k[prefix_len..].to_vec())
                } else {
                    None
                }
            })
            .collect()
    }
}

pub fn list_indexes(kv: &KV, table_name: &str) -> Vec<IndexDef> {
    let start = INDEX_META_PREFIX.to_vec();
    let mut end = INDEX_META_PREFIX.to_vec();
    end.push(0xFF);

    kv.scan(&start, &end)
        .into_iter()
        .filter_map(|(_, v)| IndexDef::decode(&v))
        .filter(|def| def.table_name == table_name)
        .collect()
}

pub fn drop_index(kv: &mut KV, name: &str) -> io::Result<bool> {
    let meta_key = make_index_meta_key(name);
    if kv.get(&meta_key).is_none() {
        return Ok(false);
    }

    let prefix = make_index_data_prefix(name);
    let mut end = prefix.clone();
    end.push(0xFF);

    let keys: Vec<_> = kv.scan(&prefix, &end).into_iter().map(|(k, _)| k).collect();

    for key in keys {
        kv.delete(&key)?;
    }

    kv.delete(&meta_key)?;
    Ok(true)
}

fn make_index_meta_key(index_name: &str) -> Vec<u8> {
    let mut key = INDEX_META_PREFIX.to_vec();
    key.extend_from_slice(index_name.as_bytes());
    key
}

fn make_index_key(index_name: &str, indexed_value: &Value, pk_value: &Value) -> Vec<u8> {
    let mut key = INDEX_PREFIX.to_vec();
    key.extend_from_slice(index_name.as_bytes());
    key.push(b':');
    key.extend_from_slice(&indexed_value.as_key());
    key.push(0);
    key.extend_from_slice(&pk_value.as_key());
    key
}

fn make_index_prefix(index_name: &str, value: &Value) -> Vec<u8> {
    let mut key = INDEX_PREFIX.to_vec();
    key.extend_from_slice(index_name.as_bytes());
    key.push(b':');
    key.extend_from_slice(&value.as_key());
    key.push(0);
    key
}

fn make_index_data_prefix(index_name: &str) -> Vec<u8> {
    let mut key = INDEX_PREFIX.to_vec();
    key.extend_from_slice(index_name.as_bytes());
    key.push(b':');
    key
}

fn extract_pk_from_index_key(key: &[u8], prefix: &[u8]) -> Option<Vec<u8>> {
    if key.len() > prefix.len() {
        Some(key[prefix.len()..].to_vec())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::schema::{Column, ColumnType};
    use crate::table::Table;
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("byodb_index_test_{name}_{}.db", std::process::id()))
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
    fn test_index_create() {
        let path = temp_path("create");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let schema = create_user_schema();
            let _table = Table::create(&mut kv, schema.clone()).unwrap();

            let _idx =
                SecondaryIndex::create(&mut kv, "users_email", "users", 2, true, schema).unwrap();

            let indexes = list_indexes(&kv, "users");
            assert_eq!(indexes.len(), 1);
            assert_eq!(indexes[0].name, "users_email");
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_index_lookup() {
        let path = temp_path("lookup");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let schema = create_user_schema();
            let mut table = Table::create(&mut kv, schema.clone()).unwrap();

            let row = Row::new(vec![
                Value::Int64(1),
                Value::String("Alice".to_string()),
                Value::String("alice@example.com".to_string()),
            ]);
            table.insert(&row).unwrap();

            let mut idx =
                SecondaryIndex::create(&mut kv, "users_email", "users", 2, true, schema).unwrap();

            idx.index_row(&row).unwrap();

            let results = idx.lookup(&Value::String("alice@example.com".to_string()));
            assert_eq!(results.len(), 1);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_index_unique_violation() {
        let path = temp_path("unique");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let schema = create_user_schema();
            let mut table = Table::create(&mut kv, schema.clone()).unwrap();

            let row1 = Row::new(vec![
                Value::Int64(1),
                Value::String("Alice".to_string()),
                Value::String("same@example.com".to_string()),
            ]);
            table.insert(&row1).unwrap();

            let mut idx =
                SecondaryIndex::create(&mut kv, "users_email", "users", 2, true, schema).unwrap();

            idx.index_row(&row1).unwrap();

            let row2 = Row::new(vec![
                Value::Int64(2),
                Value::String("Bob".to_string()),
                Value::String("same@example.com".to_string()),
            ]);

            let result = idx.index_row(&row2);
            assert!(result.is_err());
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_drop_index() {
        let path = temp_path("drop");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let schema = create_user_schema();

            let _idx =
                SecondaryIndex::create(&mut kv, "test_idx", "users", 1, false, schema).unwrap();

            assert!(drop_index(&mut kv, "test_idx").unwrap());
            assert!(list_indexes(&kv, "users").is_empty());
        }

        fs::remove_file(&path).unwrap();
    }
}
