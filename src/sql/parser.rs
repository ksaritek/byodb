use super::lexer::{Lexer, Token};

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Column(String),
    IntLit(i64),
    StringLit(String),
    Null,
    BinaryOp {
        left: Box<Self>,
        op: BinaryOp,
        right: Box<Self>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnDef {
    Column {
        name: String,
        col_type: ColType,
        primary_key: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColType {
    Int,
    Text,
    Blob,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    Select {
        columns: Vec<String>,
        table: String,
        where_clause: Option<Expr>,
    },
    Insert {
        table: String,
        values: Vec<Expr>,
    },
    Update {
        table: String,
        assignments: Vec<(String, Expr)>,
        where_clause: Option<Expr>,
    },
    Delete {
        table: String,
        where_clause: Option<Expr>,
    },
    CreateTable {
        name: String,
        columns: Vec<ColumnDef>,
    },
    DropTable {
        name: String,
    },
    CreateIndex {
        name: String,
        table: String,
        column: String,
        unique: bool,
    },
    DropIndex {
        name: String,
    },
}

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub const fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    pub fn parse(sql: &str) -> Result<Statement, String> {
        let mut lexer = Lexer::new(sql);
        let tokens = lexer.tokenize()?;
        let mut parser = Self::new(tokens);
        parser.parse_statement()
    }

    fn current(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    const fn advance(&mut self) {
        self.pos += 1;
    }

    fn expect(&mut self, expected: &Token) -> Result<(), String> {
        if self.current() == expected {
            self.advance();
            Ok(())
        } else {
            Err(format!("expected {expected:?}, got {:?}", self.current()))
        }
    }

    fn expect_identifier(&mut self) -> Result<String, String> {
        if let Token::Identifier(name) = self.current().clone() {
            self.advance();
            Ok(name)
        } else {
            Err(format!("expected identifier, got {:?}", self.current()))
        }
    }

    fn parse_statement(&mut self) -> Result<Statement, String> {
        match self.current() {
            Token::Select => self.parse_select(),
            Token::Insert => self.parse_insert(),
            Token::Update => self.parse_update(),
            Token::Delete => self.parse_delete(),
            Token::Create => self.parse_create(),
            Token::Drop => self.parse_drop(),
            _ => Err(format!("unexpected token: {:?}", self.current())),
        }
    }

    fn parse_select(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Select)?;

        let columns = self.parse_column_list()?;

        self.expect(&Token::From)?;
        let table = self.expect_identifier()?;

        let where_clause = if self.current() == &Token::Where {
            self.advance();
            Some(self.parse_expr()?)
        } else {
            None
        };

        Ok(Statement::Select {
            columns,
            table,
            where_clause,
        })
    }

    fn parse_column_list(&mut self) -> Result<Vec<String>, String> {
        if self.current() == &Token::Star {
            self.advance();
            return Ok(vec!["*".to_string()]);
        }

        let mut columns = vec![self.expect_identifier()?];

        while self.current() == &Token::Comma {
            self.advance();
            columns.push(self.expect_identifier()?);
        }

        Ok(columns)
    }

    fn parse_insert(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Insert)?;
        self.expect(&Token::Into)?;

        let table = self.expect_identifier()?;

        self.expect(&Token::Values)?;
        self.expect(&Token::LParen)?;

        let values = self.parse_value_list()?;

        self.expect(&Token::RParen)?;

        Ok(Statement::Insert { table, values })
    }

    fn parse_value_list(&mut self) -> Result<Vec<Expr>, String> {
        let mut values = vec![self.parse_primary()?];

        while self.current() == &Token::Comma {
            self.advance();
            values.push(self.parse_primary()?);
        }

        Ok(values)
    }

    fn parse_update(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Update)?;

        let table = self.expect_identifier()?;

        self.expect(&Token::Set)?;

        let assignments = self.parse_assignments()?;

        let where_clause = if self.current() == &Token::Where {
            self.advance();
            Some(self.parse_expr()?)
        } else {
            None
        };

        Ok(Statement::Update {
            table,
            assignments,
            where_clause,
        })
    }

    fn parse_assignments(&mut self) -> Result<Vec<(String, Expr)>, String> {
        let mut assignments = vec![self.parse_assignment()?];

        while self.current() == &Token::Comma {
            self.advance();
            assignments.push(self.parse_assignment()?);
        }

        Ok(assignments)
    }

    fn parse_assignment(&mut self) -> Result<(String, Expr), String> {
        let column = self.expect_identifier()?;
        self.expect(&Token::Eq)?;
        let value = self.parse_primary()?;
        Ok((column, value))
    }

    fn parse_delete(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Delete)?;
        self.expect(&Token::From)?;

        let table = self.expect_identifier()?;

        let where_clause = if self.current() == &Token::Where {
            self.advance();
            Some(self.parse_expr()?)
        } else {
            None
        };

        Ok(Statement::Delete {
            table,
            where_clause,
        })
    }

    fn parse_create(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Create)?;

        match self.current() {
            Token::Table => self.parse_create_table(),
            Token::Index | Token::Unique => self.parse_create_index(),
            _ => Err(format!("expected TABLE or INDEX, got {:?}", self.current())),
        }
    }

    fn parse_create_table(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Table)?;

        let name = self.expect_identifier()?;

        self.expect(&Token::LParen)?;

        let columns = self.parse_column_defs()?;

        self.expect(&Token::RParen)?;

        Ok(Statement::CreateTable { name, columns })
    }

    fn parse_column_defs(&mut self) -> Result<Vec<ColumnDef>, String> {
        let mut columns = vec![self.parse_column_def()?];

        while self.current() == &Token::Comma {
            self.advance();
            columns.push(self.parse_column_def()?);
        }

        Ok(columns)
    }

    fn parse_column_def(&mut self) -> Result<ColumnDef, String> {
        let name = self.expect_identifier()?;

        let col_type = match self.current() {
            Token::Int => {
                self.advance();
                ColType::Int
            }
            Token::Text => {
                self.advance();
                ColType::Text
            }
            Token::Blob => {
                self.advance();
                ColType::Blob
            }
            _ => return Err(format!("expected type, got {:?}", self.current())),
        };

        let primary_key = if self.current() == &Token::Primary {
            self.advance();
            self.expect(&Token::Key)?;
            true
        } else {
            false
        };

        Ok(ColumnDef::Column {
            name,
            col_type,
            primary_key,
        })
    }

    fn parse_create_index(&mut self) -> Result<Statement, String> {
        let unique = if self.current() == &Token::Unique {
            self.advance();
            true
        } else {
            false
        };

        self.expect(&Token::Index)?;

        let name = self.expect_identifier()?;

        self.expect(&Token::On)?;

        let table = self.expect_identifier()?;

        self.expect(&Token::LParen)?;
        let column = self.expect_identifier()?;
        self.expect(&Token::RParen)?;

        Ok(Statement::CreateIndex {
            name,
            table,
            column,
            unique,
        })
    }

    fn parse_drop(&mut self) -> Result<Statement, String> {
        self.expect(&Token::Drop)?;

        match self.current() {
            Token::Table => {
                self.advance();
                let name = self.expect_identifier()?;
                Ok(Statement::DropTable { name })
            }
            Token::Index => {
                self.advance();
                let name = self.expect_identifier()?;
                Ok(Statement::DropIndex { name })
            }
            _ => Err(format!("expected TABLE or INDEX, got {:?}", self.current())),
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_and()?;

        while self.current() == &Token::Or {
            self.advance();
            let right = self.parse_and()?;
            left = Expr::BinaryOp {
                left: Box::new(left),
                op: BinaryOp::Or,
                right: Box::new(right),
            };
        }

        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_comparison()?;

        while self.current() == &Token::And {
            self.advance();
            let right = self.parse_comparison()?;
            left = Expr::BinaryOp {
                left: Box::new(left),
                op: BinaryOp::And,
                right: Box::new(right),
            };
        }

        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, String> {
        let left = self.parse_primary()?;

        let op = match self.current() {
            Token::Eq => BinaryOp::Eq,
            Token::Ne => BinaryOp::Ne,
            Token::Lt => BinaryOp::Lt,
            Token::Le => BinaryOp::Le,
            Token::Gt => BinaryOp::Gt,
            Token::Ge => BinaryOp::Ge,
            _ => return Ok(left),
        };

        self.advance();
        let right = self.parse_primary()?;

        Ok(Expr::BinaryOp {
            left: Box::new(left),
            op,
            right: Box::new(right),
        })
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.current().clone() {
            Token::IntLit(n) => {
                self.advance();
                Ok(Expr::IntLit(n))
            }
            Token::StringLit(s) => {
                self.advance();
                Ok(Expr::StringLit(s))
            }
            Token::Null => {
                self.advance();
                Ok(Expr::Null)
            }
            Token::Identifier(name) => {
                self.advance();
                Ok(Expr::Column(name))
            }
            _ => Err(format!("expected expression, got {:?}", self.current())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_select() {
        let stmt = Parser::parse("SELECT * FROM users").unwrap();
        match stmt {
            Statement::Select {
                columns,
                table,
                where_clause,
            } => {
                assert_eq!(columns, vec!["*"]);
                assert_eq!(table, "users");
                assert!(where_clause.is_none());
            }
            _ => panic!("expected SELECT"),
        }
    }

    #[test]
    fn test_parse_select_where() {
        let stmt = Parser::parse("SELECT id, name FROM users WHERE id = 1").unwrap();
        match stmt {
            Statement::Select {
                columns,
                table,
                where_clause,
            } => {
                assert_eq!(columns, vec!["id", "name"]);
                assert_eq!(table, "users");
                assert!(where_clause.is_some());
            }
            _ => panic!("expected SELECT"),
        }
    }

    #[test]
    fn test_parse_insert() {
        let stmt = Parser::parse("INSERT INTO users VALUES (1, 'Alice')").unwrap();
        match stmt {
            Statement::Insert { table, values } => {
                assert_eq!(table, "users");
                assert_eq!(values.len(), 2);
            }
            _ => panic!("expected INSERT"),
        }
    }

    #[test]
    fn test_parse_update() {
        let stmt = Parser::parse("UPDATE users SET name = 'Bob' WHERE id = 1").unwrap();
        match stmt {
            Statement::Update {
                table,
                assignments,
                where_clause,
            } => {
                assert_eq!(table, "users");
                assert_eq!(assignments.len(), 1);
                assert!(where_clause.is_some());
            }
            _ => panic!("expected UPDATE"),
        }
    }

    #[test]
    fn test_parse_delete() {
        let stmt = Parser::parse("DELETE FROM users WHERE id = 1").unwrap();
        match stmt {
            Statement::Delete {
                table,
                where_clause,
            } => {
                assert_eq!(table, "users");
                assert!(where_clause.is_some());
            }
            _ => panic!("expected DELETE"),
        }
    }

    #[test]
    fn test_parse_create_table() {
        let stmt =
            Parser::parse("CREATE TABLE users (id INT PRIMARY KEY, name TEXT, data BLOB)").unwrap();
        match stmt {
            Statement::CreateTable { name, columns } => {
                assert_eq!(name, "users");
                assert_eq!(columns.len(), 3);
            }
            _ => panic!("expected CREATE TABLE"),
        }
    }

    #[test]
    fn test_parse_create_index() {
        let stmt = Parser::parse("CREATE UNIQUE INDEX idx_email ON users (email)").unwrap();
        match stmt {
            Statement::CreateIndex {
                name,
                table,
                column,
                unique,
            } => {
                assert_eq!(name, "idx_email");
                assert_eq!(table, "users");
                assert_eq!(column, "email");
                assert!(unique);
            }
            _ => panic!("expected CREATE INDEX"),
        }
    }

    #[test]
    fn test_parse_drop_table() {
        let stmt = Parser::parse("DROP TABLE users").unwrap();
        match stmt {
            Statement::DropTable { name } => {
                assert_eq!(name, "users");
            }
            _ => panic!("expected DROP TABLE"),
        }
    }
}
