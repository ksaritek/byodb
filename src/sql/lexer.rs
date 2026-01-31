#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Select,
    Insert,
    Update,
    Delete,
    Create,
    Drop,
    Table,
    Index,
    Into,
    Values,
    From,
    Where,
    Set,
    And,
    Or,
    On,
    Unique,
    Primary,
    Key,
    Int,
    Text,
    Blob,
    Null,

    Identifier(String),
    StringLit(String),
    IntLit(i64),

    Comma,
    Semicolon,
    LParen,
    RParen,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Star,

    Eof,
}

pub struct Lexer<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub const fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    pub fn tokenize(&mut self) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();

        loop {
            self.skip_whitespace();
            if self.pos >= self.input.len() {
                tokens.push(Token::Eof);
                break;
            }

            let token = self.next_token()?;
            tokens.push(token);
        }

        Ok(tokens)
    }

    fn skip_whitespace(&mut self) {
        while self.pos < self.input.len() {
            let c = self.input.as_bytes()[self.pos];
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn next_token(&mut self) -> Result<Token, String> {
        let c = self.input.as_bytes()[self.pos] as char;

        match c {
            ',' => {
                self.pos += 1;
                Ok(Token::Comma)
            }
            ';' => {
                self.pos += 1;
                Ok(Token::Semicolon)
            }
            '(' => {
                self.pos += 1;
                Ok(Token::LParen)
            }
            ')' => {
                self.pos += 1;
                Ok(Token::RParen)
            }
            '*' => {
                self.pos += 1;
                Ok(Token::Star)
            }
            '=' => {
                self.pos += 1;
                Ok(Token::Eq)
            }
            '<' => {
                self.pos += 1;
                if self.peek() == Some('=') {
                    self.pos += 1;
                    Ok(Token::Le)
                } else if self.peek() == Some('>') {
                    self.pos += 1;
                    Ok(Token::Ne)
                } else {
                    Ok(Token::Lt)
                }
            }
            '>' => {
                self.pos += 1;
                if self.peek() == Some('=') {
                    self.pos += 1;
                    Ok(Token::Ge)
                } else {
                    Ok(Token::Gt)
                }
            }
            '!' => {
                self.pos += 1;
                if self.peek() == Some('=') {
                    self.pos += 1;
                    Ok(Token::Ne)
                } else {
                    Err("expected '=' after '!'".to_string())
                }
            }
            '\'' | '"' => self.read_string(),
            _ if c.is_ascii_digit() || c == '-' => self.read_number(),
            _ if c.is_ascii_alphabetic() || c == '_' => Ok(self.read_identifier()),
            _ => Err(format!("unexpected character: {c}")),
        }
    }

    fn peek(&self) -> Option<char> {
        if self.pos < self.input.len() {
            Some(self.input.as_bytes()[self.pos] as char)
        } else {
            None
        }
    }

    fn read_string(&mut self) -> Result<Token, String> {
        let quote = self.input.as_bytes()[self.pos] as char;
        self.pos += 1;

        let start = self.pos;
        while self.pos < self.input.len() {
            let c = self.input.as_bytes()[self.pos] as char;
            if c == quote {
                let s = self.input[start..self.pos].to_string();
                self.pos += 1;
                return Ok(Token::StringLit(s));
            }
            self.pos += 1;
        }

        Err("unterminated string".to_string())
    }

    fn read_number(&mut self) -> Result<Token, String> {
        let start = self.pos;

        if self.input.as_bytes()[self.pos] == b'-' {
            self.pos += 1;
        }

        while self.pos < self.input.len() && self.input.as_bytes()[self.pos].is_ascii_digit() {
            self.pos += 1;
        }

        let s = &self.input[start..self.pos];
        let n: i64 = s.parse().map_err(|_| format!("invalid number: {s}"))?;
        Ok(Token::IntLit(n))
    }

    fn read_identifier(&mut self) -> Token {
        let start = self.pos;

        while self.pos < self.input.len() {
            let c = self.input.as_bytes()[self.pos];
            if c.is_ascii_alphanumeric() || c == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }

        let s = &self.input[start..self.pos];
        match s.to_uppercase().as_str() {
            "SELECT" => Token::Select,
            "INSERT" => Token::Insert,
            "UPDATE" => Token::Update,
            "DELETE" => Token::Delete,
            "CREATE" => Token::Create,
            "DROP" => Token::Drop,
            "TABLE" => Token::Table,
            "INDEX" => Token::Index,
            "INTO" => Token::Into,
            "VALUES" => Token::Values,
            "FROM" => Token::From,
            "WHERE" => Token::Where,
            "SET" => Token::Set,
            "AND" => Token::And,
            "OR" => Token::Or,
            "ON" => Token::On,
            "UNIQUE" => Token::Unique,
            "PRIMARY" => Token::Primary,
            "KEY" => Token::Key,
            "INT" => Token::Int,
            "TEXT" => Token::Text,
            "BLOB" => Token::Blob,
            "NULL" => Token::Null,
            _ => Token::Identifier(s.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_select() {
        let mut lexer = Lexer::new("SELECT * FROM users WHERE id = 1");
        let tokens = lexer.tokenize().unwrap();

        assert_eq!(tokens[0], Token::Select);
        assert_eq!(tokens[1], Token::Star);
        assert_eq!(tokens[2], Token::From);
        assert_eq!(tokens[3], Token::Identifier("users".to_string()));
        assert_eq!(tokens[4], Token::Where);
        assert_eq!(tokens[5], Token::Identifier("id".to_string()));
        assert_eq!(tokens[6], Token::Eq);
        assert_eq!(tokens[7], Token::IntLit(1));
    }

    #[test]
    fn test_insert() {
        let mut lexer = Lexer::new("INSERT INTO users VALUES (1, 'Alice')");
        let tokens = lexer.tokenize().unwrap();

        assert_eq!(tokens[0], Token::Insert);
        assert_eq!(tokens[1], Token::Into);
        assert_eq!(tokens[3], Token::Values);
        assert_eq!(tokens[5], Token::IntLit(1));
        assert_eq!(tokens[7], Token::StringLit("Alice".to_string()));
    }

    #[test]
    fn test_create_table() {
        let mut lexer = Lexer::new("CREATE TABLE users (id INT PRIMARY KEY, name TEXT)");
        let tokens = lexer.tokenize().unwrap();

        assert_eq!(tokens[0], Token::Create);
        assert_eq!(tokens[1], Token::Table);
        assert_eq!(tokens[2], Token::Identifier("users".to_string()));
        assert_eq!(tokens[4], Token::Identifier("id".to_string()));
        assert_eq!(tokens[5], Token::Int);
        assert_eq!(tokens[6], Token::Primary);
        assert_eq!(tokens[7], Token::Key);
    }
}
