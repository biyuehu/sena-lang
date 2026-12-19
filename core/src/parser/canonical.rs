use crate::{
  lexer::token::{Token, TokenData},
  parser::{error::ParseError, precedence::Precedence},
  typechecker::{Expr, Kind, Literal, Pattern, Statement, Type},
};

/// Parser that emits the canonical `typechecker` AST directly, desugaring
/// operators to `Call`, `if` to `Case`, and blocks to nested `Let`.
#[derive(Clone)]
pub struct CanonicalParser {
  token_data: Vec<TokenData>,
  pos: usize,
  current_token: Token,
  next_token: Token,
  line: usize,
  column: usize,
  top_expression: bool,
}

impl CanonicalParser {
  pub fn new(token_data: Vec<TokenData>, top_expression: bool) -> Self {
    let mut parser = Self {
      token_data,
      pos: 0,
      current_token: Token::Eof,
      next_token: Token::Eof,
      line: 0,
      column: 0,
      top_expression,
    };
    parser.advance();
    parser
  }

  fn advance(&mut self) {
    self.current_token = self.next_token.clone();
    self.next_token = match self.token_data.get(self.pos) {
      Some(TokenData {
        token,
        line,
        column,
      }) => {
        self.line = *line;
        self.column = *column;
        token.clone()
      }
      None => Token::Eof,
    };
    self.pos += 1;
  }

  fn next_is(&self, token: &Token) -> bool {
    self.next_token == *token
  }

  fn consume_next<T: Into<String>>(&mut self, token: &Token, message: T) -> Result<(), ParseError> {
    if self.next_is(token) {
      self.advance();
      Ok(())
    } else {
      Err(self.error_unexpected(message))
    }
  }

  fn save_pos(&self) -> (usize, Token, Token, usize, usize) {
    (
      self.pos,
      self.current_token.clone(),
      self.next_token.clone(),
      self.line,
      self.column,
    )
  }

  fn restore_pos(&mut self, saved: (usize, Token, Token, usize, usize)) {
    (
      self.pos,
      self.current_token,
      self.next_token,
      self.line,
      self.column,
    ) = saved;
  }

  fn error_unexpected<T: Into<String>>(&self, message: T) -> ParseError {
    ParseError::UnexpectedToken {
      expected: message.into(),
      found: self.current_token.clone(),
      line: self.line,
      column: self.column,
    }
  }

  fn error_invalid<T: Into<String>>(&self, message: T) -> ParseError {
    ParseError::InvalidSyntax {
      message: message.into(),
      line: self.line,
      column: self.column,
    }
  }

  fn parse_next(&mut self) -> Option<Result<Statement, ParseError>> {
    self.advance();
    Some(match self.current_token {
      Token::Let => {
        let saved = self.save_pos();
        match self.parse_let_stmt() {
          Ok(stmt) => Ok(stmt),
          Err(ParseError::InvalidSyntax { .. }) => {
            self.restore_pos(saved);
            self.parse_top_expr()
          }
          Err(err) => Err(err),
        }
      }
      Token::Type => self.parse_type_stmt(),
      Token::LineComment(_) | Token::BlockComment(_) => return self.parse_next(),
      Token::Eof => return None,
      _ => self.parse_top_expr(),
    })
  }

  fn parse_top_expr(&mut self) -> Result<Statement, ParseError> {
    if self.top_expression {
      self.parse_expr(Precedence::Lowest).map(Statement::Expr)
    } else {
      Err(self.error_invalid("expect a declaration"))
    }
  }

  fn parse_binding_header(&mut self) -> Result<(String, Option<Type>), ParseError> {
    self.advance();
    let name = match &self.current_token {
      Token::Ident(name) => name.clone(),
      _ => return Err(self.error_unexpected("identifier")),
    };
    let annotation = if self.next_is(&Token::Colon) {
      self.advance();
      self.advance();
      Some(self.parse_type()?)
    } else {
      None
    };
    self.consume_next(&Token::Assign, "'=' after identifier name")?;
    Ok((name, annotation))
  }

  fn parse_let_stmt(&mut self) -> Result<Statement, ParseError> {
    let (name, annotation) = self.parse_binding_header()?;
    self.advance();
    if self.current_token == Token::Intrinsic {
      return annotation
        .map(|annotation| Statement::LetIntrinsic { name, annotation })
        .ok_or_else(|| self.error_invalid("intrinsic binding requires type annotation"));
    }
    let value = self.parse_expr(Precedence::Lowest)?;
    if self.next_is(&Token::In) {
      return Err(self.error_invalid("let declaration couldn't have 'in' clause"));
    }
    Ok(Statement::Let {
      name,
      annotation,
      value,
    })
  }

  fn parse_type_stmt(&mut self) -> Result<Statement, ParseError> {
    self.advance();
    let name = match &self.current_token {
      Token::Ident(name) => name.clone(),
      _ => return Err(self.error_unexpected("identifier")),
    };
    if self.next_is(&Token::Colon) {
      self.advance();
      self.advance();
      let _kind_annotation = self.parse_type()?;
    }
    self.consume_next(&Token::Assign, "'=' after type name")?;
    let params = if self.next_is(&Token::LeftBracket) {
      self.advance();
      let names = self.parse_ident_list(Token::RightBracket)?;
      if names.is_empty() {
        return Err(self.error_invalid("type parameters couldn't be empty"));
      }
      names.into_iter().map(|p| (p, Kind::Star)).collect()
    } else {
      vec![]
    };
    Ok(Statement::Type {
      name,
      params,
      annotation: None,
      constructors: self.parse_variants()?,
    })
  }

  fn parse_variants(&mut self) -> Result<Vec<(String, Vec<Type>)>, ParseError> {
    let mut variants = vec![];
    loop {
      let name = match &self.next_token {
        Token::Ident(name) => name.clone(),
        _ => return Err(self.error_unexpected("identifier")),
      };
      self.advance();
      let fields = if self.next_is(&Token::LeftParen) {
        self.advance();
        let types = self.parse_items(Token::RightParen, Self::parse_type)?;
        if types.is_empty() {
          return Err(self.error_invalid("tuple type requires at least one field"));
        }
        types
      } else {
        vec![]
      };
      variants.push((name, fields));
      if !self.next_is(&Token::Arm) {
        break;
      }
      self.advance();
    }
    Ok(variants)
  }

  fn parse_type(&mut self) -> Result<Type, ParseError> {
    self.parse_type_with(Precedence::Lowest)
  }

  fn parse_type_with(&mut self, precedence: Precedence) -> Result<Type, ParseError> {
    let mut left = match &self.current_token {
      Token::Ident(name) => Type::Con(name.clone()),
      Token::LeftParen => {
        self.advance();
        let inner = self.parse_type()?;
        self.consume_next(&Token::RightParen, "')' after type")?;
        inner
      }
      _ => return Err(self.error_unexpected("type expression")),
    };
    while !self.next_is(&Token::Eof) && precedence <= Precedence::from_token(&self.next_token) {
      match self.next_token {
        Token::ThinArrow => {
          self.advance();
          self.advance();
          let right = self.parse_type_with(Precedence::Mapping)?;
          left = Type::arrow(left, right);
        }
        Token::LeftParen => {
          self.advance();
          let args = self.parse_items(Token::RightParen, Self::parse_type)?;
          left = args.into_iter().fold(left, |acc, arg| acc.app(arg));
        }
        _ => break,
      }
    }
    Ok(left)
  }

  fn parse_expr(&mut self, precedence: Precedence) -> Result<Expr, ParseError> {
    let mut left = match self.current_token.clone() {
      Token::Ident(name) => {
        if self.next_is(&Token::Arrow) {
          self.advance();
          self.advance();
          Expr::Lambda {
            type_params: vec![],
            params: vec![(name, None)],
            body: Box::new(self.parse_expr(Precedence::Lowest)?),
            return_type: None,
          }
        } else {
          match name.as_str() {
            "True" => Expr::Literal(Literal::Bool(true)),
            "False" => Expr::Literal(Literal::Bool(false)),
            _ => Expr::Ident(name),
          }
        }
      }
      Token::Int(value) => Expr::Literal(Literal::Int(value)),
      Token::Float(value) => Expr::Literal(Literal::Float(value)),
      Token::String(value) => Expr::Literal(Literal::String(value)),
      Token::Char(value) => Expr::Literal(Literal::Char(value)),
      Token::Sub | Token::Not => self.parse_prefix()?,
      Token::If => self.parse_if()?,
      Token::Match => self.parse_match()?,
      Token::Let => self.parse_let_in()?,
      Token::LeftParen => {
        let saved = self.save_pos();
        match self.try_lambda() {
          Ok(lambda) => lambda,
          Err(_) => {
            self.restore_pos(saved);
            self.parse_grouped()?
          }
        }
      }
      Token::LeftBrace => self.parse_block()?,
      _ => return Err(self.error_unexpected("expression")),
    };

    while !self.next_is(&Token::Eof) && precedence <= Precedence::from_token(&self.next_token) {
      match self.next_token.clone() {
        Token::Plus
        | Token::Sub
        | Token::Mul
        | Token::Div
        | Token::Pow
        | Token::Mod
        | Token::Equal
        | Token::NotEqual
        | Token::Greater
        | Token::GreaterEqual
        | Token::Less
        | Token::LessEqual
        | Token::Dollar
        | Token::And
        | Token::Or
        | Token::ThinArrow
        | Token::Dot
        | Token::Colon
        | Token::InfixFixity(_)
        | Token::InfixIdent(_) => {
          self.advance();
          left = self.parse_infix(left)?;
        }
        Token::LeftParen => {
          self.advance();
          left = self.parse_call(left)?;
        }
        _ => return Ok(left),
      }
    }
    Ok(left)
  }

  fn parse_prefix(&mut self) -> Result<Expr, ParseError> {
    let op = self.current_token.to_string();
    self.advance();
    Ok(Expr::Call {
      callee: Box::new(Expr::Ident(op)),
      type_args: vec![],
      params: vec![self.parse_expr(Precedence::Prefix)?],
    })
  }

  fn parse_infix(&mut self, left: Expr) -> Result<Expr, ParseError> {
    let op = self.current_token.to_string();
    let precedence = Precedence::from_token(&self.current_token);
    self.advance();
    Ok(Expr::Call {
      callee: Box::new(Expr::Ident(op)),
      type_args: vec![],
      params: vec![left, self.parse_expr(precedence)?],
    })
  }

  fn parse_grouped(&mut self) -> Result<Expr, ParseError> {
    self.advance();
    if self.current_token == Token::RightParen {
      return Ok(Expr::Literal(Literal::Unit));
    }
    let expr = self.parse_expr(Precedence::Lowest)?;
    self.consume_next(&Token::RightParen, "')' after expression")?;
    Ok(expr)
  }

  fn parse_call(&mut self, callee: Expr) -> Result<Expr, ParseError> {
    Ok(Expr::Call {
      callee: Box::new(callee),
      type_args: vec![],
      params: self.parse_items(Token::RightParen, |p| p.parse_expr(Precedence::Lowest))?,
    })
  }

  fn parse_items<T, F: FnMut(&mut Self) -> Result<T, ParseError>>(
    &mut self,
    end: Token,
    mut handler: F,
  ) -> Result<Vec<T>, ParseError> {
    let mut items = vec![];
    if self.next_is(&end) {
      self.advance();
      return Ok(items);
    }
    self.advance();
    items.push(handler(self)?);
    while self.next_is(&Token::Comma) {
      self.advance();
      self.advance();
      items.push(handler(self)?);
    }
    self.consume_next(&end, &end.to_string())?;
    Ok(items)
  }

  fn parse_ident_list(&mut self, end: Token) -> Result<Vec<String>, ParseError> {
    self.parse_items(end, |p| match &p.current_token {
      Token::Ident(name) => Ok(name.clone()),
      _ => Err(p.error_unexpected("identifier")),
    })
  }

  fn try_lambda(&mut self) -> Result<Expr, ParseError> {
    let mut params = vec![];
    self.advance();
    if self.current_token == Token::RightParen {
      self.advance();
    } else {
      loop {
        let name = match &self.current_token {
          Token::Ident(name) => name.clone(),
          _ => return Err(self.error_unexpected("identifier")),
        };
        self.advance();
        let annotation = if self.current_token == Token::Colon {
          self.advance();
          let typ = self.parse_type()?;
          self.advance();
          Some(typ)
        } else {
          None
        };
        params.push((name, annotation));
        if self.current_token == Token::Comma {
          self.advance();
        } else if self.current_token == Token::RightParen {
          self.advance();
          break;
        } else {
          return Err(self.error_unexpected("',' or ')'"));
        }
      }
    }
    if params.is_empty() {
      return Err(self.error_invalid("function requires at least one parameter"));
    }
    let return_type = if self.current_token == Token::Colon {
      self.advance();
      let typ = self.parse_type()?;
      self.advance();
      Some(typ)
    } else {
      None
    };
    if self.current_token != Token::Arrow {
      return Err(self.error_unexpected("'=>'"));
    }
    self.advance();
    Ok(Expr::Lambda {
      type_params: vec![],
      params,
      body: Box::new(self.parse_expr(Precedence::Lowest)?),
      return_type,
    })
  }

  fn parse_let_in(&mut self) -> Result<Expr, ParseError> {
    let (name, annotation) = self.parse_binding_header()?;
    self.advance();
    let value = self.parse_expr(Precedence::Lowest)?;
    self.consume_next(&Token::In, "'in' after let binding")?;
    self.advance();
    Ok(Expr::Let {
      name,
      annotation,
      value: Box::new(value),
      body: Box::new(self.parse_expr(Precedence::Lowest)?),
    })
  }

  fn parse_if(&mut self) -> Result<Expr, ParseError> {
    self.advance();
    let condition = self.parse_expr(Precedence::Lowest)?;
    self.consume_next(&Token::Then, "'then' after condition")?;
    self.advance();
    let then_branch = self.parse_expr(Precedence::Lowest)?;
    self.consume_next(&Token::Else, "'else' after then branch")?;
    self.advance();
    Ok(Expr::Case {
      scrutinee: Box::new(condition),
      arms: vec![
        (Pattern::Literal(Literal::Bool(true)), then_branch),
        (
          Pattern::Literal(Literal::Bool(false)),
          self.parse_expr(Precedence::Lowest)?,
        ),
      ],
    })
  }

  fn parse_match(&mut self) -> Result<Expr, ParseError> {
    self.advance();
    let scrutinee = self.parse_expr(Precedence::Lowest)?;
    self.consume_next(&Token::Then, "'then' after match expression")?;
    let mut arms = vec![];
    while self.next_is(&Token::Arm) {
      self.advance();
      let pattern = self.parse_pattern()?;
      self.consume_next(&Token::Arrow, "'=>' after pattern")?;
      self.advance();
      arms.push((pattern, self.parse_expr(Precedence::Lowest)?));
    }
    if arms.is_empty() {
      return Err(self.error_invalid("match expression requires at least one case"));
    }
    Ok(Expr::Case {
      scrutinee: Box::new(scrutinee),
      arms,
    })
  }

  fn parse_pattern(&mut self) -> Result<Pattern, ParseError> {
    match self.next_token.clone() {
      Token::Ident(name) => {
        self.advance();
        if self.next_is(&Token::LeftParen) {
          self.advance();
          let mut args = vec![];
          if !self.next_is(&Token::RightParen) {
            loop {
              args.push(self.parse_pattern()?);
              if self.next_is(&Token::Comma) {
                self.advance();
              } else {
                break;
              }
            }
          }
          self.consume_next(&Token::RightParen, "')' after patterns")?;
          Ok(Pattern::Constructor(name, args))
        } else {
          Ok(match name.as_str() {
            "_" => Pattern::Wildcard,
            "True" => Pattern::Literal(Literal::Bool(true)),
            "False" => Pattern::Literal(Literal::Bool(false)),
            _ => Pattern::Ident(name),
          })
        }
      }
      Token::Int(v) => {
        self.advance();
        Ok(Pattern::Literal(Literal::Int(v)))
      }
      Token::Float(v) => {
        self.advance();
        Ok(Pattern::Literal(Literal::Float(v)))
      }
      Token::String(v) => {
        self.advance();
        Ok(Pattern::Literal(Literal::String(v)))
      }
      Token::Char(v) => {
        self.advance();
        Ok(Pattern::Literal(Literal::Char(v)))
      }
      _ => Err(self.error_unexpected("pattern")),
    }
  }

  fn parse_block(&mut self) -> Result<Expr, ParseError> {
    let mut lets = vec![];
    let mut tail = None;
    loop {
      if self.next_is(&Token::RightBrace) {
        self.advance();
        break;
      }
      self.advance();
      if self.current_token == Token::Let {
        let saved = self.save_pos();
        match self.parse_let_stmt() {
          Ok(Statement::Let {
            name,
            annotation,
            value,
          }) => lets.push((name, annotation, value)),
          Ok(_) => return Err(self.error_invalid("block let cannot be intrinsic")),
          Err(ParseError::InvalidSyntax { .. }) => {
            self.restore_pos(saved);
            if tail.is_some() {
              return Err(self.error_invalid("expression only allowed at end of block"));
            }
            tail = Some(self.parse_expr(Precedence::Lowest)?);
          }
          Err(err) => return Err(err),
        }
      } else {
        if tail.is_some() {
          return Err(self.error_invalid("expression only allowed at end of block"));
        }
        tail = Some(self.parse_expr(Precedence::Lowest)?);
      }
    }
    let body = tail.ok_or_else(|| self.error_invalid("block must end with an expression"))?;
    Ok(
      lets
        .into_iter()
        .rfold(body, |acc, (name, annotation, value)| Expr::Let {
          name,
          annotation,
          value: Box::new(value),
          body: Box::new(acc),
        }),
    )
  }
}

impl Iterator for CanonicalParser {
  type Item = Result<Statement, ParseError>;

  fn next(&mut self) -> Option<Self::Item> {
    self.parse_next()
  }
}

#[cfg(test)]
mod tests {
  use super::CanonicalParser;
  use crate::{
    lexer::Lexer,
    typechecker::{Interpreter, Statement, Type},
  };

  fn parse(source: &str) -> Vec<Statement> {
    let tokens = Lexer::new(source)
      .collect::<Result<Vec<_>, _>>()
      .expect("lex failed");
    CanonicalParser::new(tokens, true)
      .collect::<Result<Vec<_>, _>>()
      .expect("parse failed")
  }

  fn check(source: &str) -> Interpreter {
    let mut interp = Interpreter::new();
    interp
      .process_stmts(&parse(source))
      .expect("typecheck failed");
    interp
  }

  #[test]
  fn desugars_operators_to_calls() {
    let mut interp = Interpreter::new();
    for (op, typ) in [
      (
        "+",
        Type::arrow(Type::int(), Type::arrow(Type::int(), Type::int())),
      ),
      ("-", Type::arrow(Type::int(), Type::int())),
    ] {
      interp
        .process(Statement::LetIntrinsic {
          name: op.into(),
          annotation: typ,
        })
        .unwrap();
    }
    assert_eq!(
      interp.process_stmts(&parse("1 + 2")).unwrap(),
      vec![Type::int()]
    );
    assert_eq!(
      interp.process_stmts(&parse("-3")).unwrap(),
      vec![Type::int()]
    );
  }

  #[test]
  fn desugars_if_to_case() {
    let mut interp = Interpreter::new();
    assert_eq!(
      interp
        .process_stmts(&parse("if True then 1 else 2"))
        .unwrap(),
      vec![Type::int()]
    );
  }

  #[test]
  fn parses_and_checks_adt_match() {
    let interp = check(
      "type Maybe = [a] Nothing | Just(a)
       let unwrap = (m: Maybe(Int)): Int => match m then | Just(x) => x | Nothing => 0",
    );
    assert_eq!(
      interp.type_of_name("unwrap").unwrap(),
      Type::arrow(Type::Con("Maybe".into()).app(Type::int()), Type::int())
    );
  }

  #[test]
  fn parses_let_polymorphism_and_block() {
    let interp = check(
      "let id = (x) => x
       let result = { let a = id(1) id(a) }",
    );
    assert_eq!(interp.type_of_name("result").unwrap(), Type::int());
  }

  #[test]
  fn parses_type_annotation_and_arrow() {
    let interp = check("let apply: (Int -> Int) -> Int -> Int = (f, x) => f(x)");
    assert_eq!(
      interp.type_of_name("apply").unwrap(),
      Type::arrow(
        Type::arrow(Type::int(), Type::int()),
        Type::arrow(Type::int(), Type::int()),
      )
    );
  }
}
