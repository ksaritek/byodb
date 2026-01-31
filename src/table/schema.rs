#![allow(clippy::module_name_repetitions)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::cast_sign_loss)]

use byteorder::{ByteOrder, LittleEndian};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnType {
    Int64,
    Bytes,
    String,
}

impl ColumnType {
    pub const fn type_id(&self) -> u8 {
        match self {
            Self::Int64 => 1,
            Self::Bytes => 2,
            Self::String => 3,
        }
    }

    pub const fn from_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(Self::Int64),
            2 => Some(Self::Bytes),
            3 => Some(Self::String),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub col_type: ColumnType,
}

#[derive(Debug, Clone)]
pub struct TableSchema {
    pub name: String,
    pub columns: Vec<Column>,
    pub primary_key: usize,
}

impl TableSchema {
    pub fn new(name: &str, columns: Vec<Column>, primary_key: usize) -> Self {
        Self {
            name: name.to_string(),
            columns,
            primary_key,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();

        let name_bytes = self.name.as_bytes();
        buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        buf.extend_from_slice(name_bytes);

        buf.extend_from_slice(&(self.columns.len() as u16).to_le_bytes());

        for col in &self.columns {
            let col_name = col.name.as_bytes();
            buf.extend_from_slice(&(col_name.len() as u16).to_le_bytes());
            buf.extend_from_slice(col_name);
            buf.push(col.col_type.type_id());
        }

        buf.extend_from_slice(&(self.primary_key as u16).to_le_bytes());

        buf
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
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
        let col_count = LittleEndian::read_u16(&data[offset..]) as usize;
        offset += 2;

        let mut columns = Vec::with_capacity(col_count);
        for _ in 0..col_count {
            if data.len() < offset + 2 {
                return None;
            }
            let col_name_len = LittleEndian::read_u16(&data[offset..]) as usize;
            offset += 2;

            if data.len() < offset + col_name_len + 1 {
                return None;
            }
            let col_name = String::from_utf8(data[offset..offset + col_name_len].to_vec()).ok()?;
            offset += col_name_len;

            let col_type = ColumnType::from_id(data[offset])?;
            offset += 1;

            columns.push(Column {
                name: col_name,
                col_type,
            });
        }

        if data.len() < offset + 2 {
            return None;
        }
        let primary_key = LittleEndian::read_u16(&data[offset..]) as usize;

        Some(Self {
            name,
            columns,
            primary_key,
        })
    }

    pub fn get_column(&self, name: &str) -> Option<(usize, &Column)> {
        self.columns
            .iter()
            .enumerate()
            .find(|(_, c)| c.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int64(i64),
    Bytes(Vec<u8>),
    String(String),
    Null,
}

impl Value {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Int64(v) => {
                let mut buf = vec![1u8];
                buf.extend_from_slice(&v.to_le_bytes());
                buf
            }
            Self::Bytes(v) => {
                let mut buf = vec![2u8];
                buf.extend_from_slice(&(v.len() as u32).to_le_bytes());
                buf.extend_from_slice(v);
                buf
            }
            Self::String(v) => {
                let bytes = v.as_bytes();
                let mut buf = vec![3u8];
                buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                buf.extend_from_slice(bytes);
                buf
            }
            Self::Null => vec![0u8],
        }
    }

    pub fn decode(data: &[u8]) -> Option<(Self, usize)> {
        if data.is_empty() {
            return None;
        }

        match data[0] {
            0 => Some((Self::Null, 1)),
            1 => {
                if data.len() < 9 {
                    return None;
                }
                let v = LittleEndian::read_i64(&data[1..9]);
                Some((Self::Int64(v), 9))
            }
            2 => {
                if data.len() < 5 {
                    return None;
                }
                let len = LittleEndian::read_u32(&data[1..5]) as usize;
                if data.len() < 5 + len {
                    return None;
                }
                Some((Self::Bytes(data[5..5 + len].to_vec()), 5 + len))
            }
            3 => {
                if data.len() < 5 {
                    return None;
                }
                let len = LittleEndian::read_u32(&data[1..5]) as usize;
                if data.len() < 5 + len {
                    return None;
                }
                let s = String::from_utf8(data[5..5 + len].to_vec()).ok()?;
                Some((Self::String(s), 5 + len))
            }
            _ => None,
        }
    }

    pub fn as_key(&self) -> Vec<u8> {
        match self {
            Self::Int64(v) => {
                let unsigned = (*v as u64) ^ (1u64 << 63);
                unsigned.to_be_bytes().to_vec()
            }
            Self::Bytes(v) => v.clone(),
            Self::String(v) => v.as_bytes().to_vec(),
            Self::Null => vec![],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    pub values: Vec<Value>,
}

impl Row {
    pub const fn new(values: Vec<Value>) -> Self {
        Self { values }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&(self.values.len() as u16).to_le_bytes());
        for v in &self.values {
            buf.extend_from_slice(&v.encode());
        }
        buf
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.len() < 2 {
            return None;
        }

        let count = LittleEndian::read_u16(data) as usize;
        let mut offset = 2;
        let mut values = Vec::with_capacity(count);

        for _ in 0..count {
            let (value, len) = Value::decode(&data[offset..])?;
            values.push(value);
            offset += len;
        }

        Some(Self { values })
    }

    pub fn get(&self, idx: usize) -> Option<&Value> {
        self.values.get(idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_schema_encode_decode() {
        let schema = TableSchema::new(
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
                    name: "data".to_string(),
                    col_type: ColumnType::Bytes,
                },
            ],
            0,
        );

        let encoded = schema.encode();
        let decoded = TableSchema::decode(&encoded).unwrap();

        assert_eq!(decoded.name, "users");
        assert_eq!(decoded.columns.len(), 3);
        assert_eq!(decoded.columns[0].name, "id");
        assert_eq!(decoded.columns[0].col_type, ColumnType::Int64);
        assert_eq!(decoded.primary_key, 0);
    }

    #[test]
    fn test_value_encode_decode() {
        let values = vec![
            Value::Null,
            Value::Int64(42),
            Value::Int64(-100),
            Value::Bytes(vec![1, 2, 3]),
            Value::String("hello".to_string()),
        ];

        for v in values {
            let encoded = v.encode();
            let (decoded, _) = Value::decode(&encoded).unwrap();
            assert_eq!(v, decoded);
        }
    }

    #[test]
    fn test_row_encode_decode() {
        let row = Row::new(vec![
            Value::Int64(1),
            Value::String("Alice".to_string()),
            Value::Bytes(vec![0xDE, 0xAD]),
        ]);

        let encoded = row.encode();
        let decoded = Row::decode(&encoded).unwrap();

        assert_eq!(decoded.values.len(), 3);
        assert_eq!(decoded.values[0], Value::Int64(1));
        assert_eq!(decoded.values[1], Value::String("Alice".to_string()));
    }

    #[test]
    fn test_int64_key_ordering() {
        let vals = [-100i64, -1, 0, 1, 100];
        let keys: Vec<_> = vals.iter().map(|v| Value::Int64(*v).as_key()).collect();

        for i in 0..keys.len() - 1 {
            assert!(keys[i] < keys[i + 1]);
        }
    }
}
