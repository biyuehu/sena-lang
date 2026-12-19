use crate::{
  checker::{ast::Program, Checker},
  evaluator::{
    canonical::{CanonicalEvaluator, Value},
    object::Object,
    Evaluator,
  },
  lexer::Lexer,
  parser::{
    ast::{Stmt, UnsafeProgram},
    canonical::CanonicalParser,
    error::ParseError,
    Parser,
  },
  preprocessor::Preprocessor,
  transpiler::{
    javascript::{canonical::CanonicalJavaScriptTranspiler, JavaScriptTranspiler},
    Transpiler,
  },
  typechecker::{Interpreter, Statement, Type},
  utils::to_checked_stmt,
};

pub fn parse_code(code: &str) -> Result<Vec<Result<Stmt, ParseError>>, String> {
  let code = Preprocessor::process(code).map_err(|err| err.to_string())?;
  let mut error = None;
  let token_data = Lexer::new(code.as_str())
    .filter_map(|result| match result {
      Ok(token_data) => Some(token_data),
      Err(err) => {
        if error.is_none() {
          error = Some(format!("Lexer error: {}", err));
        }
        None
      }
    })
    .collect();
  if let Some(err) = error {
    Err(err)
  } else {
    Ok(Parser::new(token_data, true).collect::<Vec<_>>())
  }
}
pub fn get_ast(code: &str) -> Result<UnsafeProgram, String> {
  let mut error = None;
  let program = parse_code(code)?
    .into_iter()
    .filter_map(|result| match result {
      Ok(stmt) => Some(stmt),
      Err(err) => {
        if error.is_none() {
          error = Some(format!("Parser error: {}", err));
        }
        None
      }
    })
    .collect::<UnsafeProgram>();
  if let Some(err) = error {
    Err(err)
  } else {
    Ok(program)
  }
}
pub fn get_checked_ast(code: &str, checker: &mut Checker) -> Result<Program, String> {
  Ok(
    checker
      .check(&get_ast(code)?)
      .map_err(|err| format!("Checker error: {}", err))?,
  )
}
pub fn eval_code(
  code: &str,
  checker: &mut Checker,
  evaluator: &mut Evaluator,
) -> Result<Object, String> {
  evaluator
    .eval(&get_checked_ast(code, checker)?)
    .map_err(|err| format!("Evaluator error: {}", err))
}
pub fn unsafe_eval_code(code: &str, evaluator: &mut Evaluator) -> Result<Object, String> {
  Ok(
    evaluator
      .eval_unsafe(&get_ast(code)?)
      .map_err(|err| format!("Evaluator error: {}", err))?,
  )
}
pub fn transpile_code(code: &str) -> Result<String, String> {
  Ok(
    JavaScriptTranspiler::new().transpile(
      &get_ast(code)?
        .into_iter()
        .map(|stmt| to_checked_stmt(stmt.clone()))
        .collect::<Vec<_>>(),
    ),
  )
}

pub fn parse_canonical(code: &str) -> Result<Vec<Statement>, String> {
  let code = Preprocessor::process(code).map_err(|err| err.to_string())?;
  let tokens = Lexer::new(code.as_str())
    .collect::<Result<Vec<_>, _>>()
    .map_err(|err| format!("Lexer error: {}", err))?;
  CanonicalParser::new(tokens, true)
    .collect::<Result<Vec<_>, _>>()
    .map_err(|err| format!("Parser error: {}", err))
}

pub fn check_canonical(code: &str, interpreter: &mut Interpreter) -> Result<Vec<Type>, String> {
  interpreter
    .process_stmts(&parse_canonical(code)?)
    .map_err(|err| format!("Checker error: {}", err))
}

pub fn eval_canonical(
  code: &str,
  interpreter: &mut Interpreter,
  evaluator: &mut CanonicalEvaluator,
) -> Result<Value, String> {
  let stmts = parse_canonical(code)?;
  interpreter
    .process_stmts(&stmts)
    .map_err(|err| format!("Checker error: {}", err))?;
  evaluator
    .eval_stmts(&stmts)
    .map(|mut values| values.pop().unwrap_or(Value::Unit))
    .map_err(|err| format!("Evaluator error: {}", err))
}

pub fn transpile_canonical(code: &str) -> Result<String, String> {
  Ok(CanonicalJavaScriptTranspiler::transpile(&parse_canonical(
    code,
  )?))
}

#[cfg(test)]
mod tests {
  use super::{check_canonical, eval_canonical, transpile_canonical};
  use crate::{
    evaluator::canonical::{CanonicalEvaluator, Value},
    typechecker::{Interpreter, Type},
  };

  #[test]
  fn canonical_pipeline_end_to_end() {
    let source = "
      type Maybe = [a] Nothing | Just(a)
      let unwrap = (m: Maybe(Int)): Int => match m then | Just(x) => x | Nothing => 0
      unwrap(Just(7))
    ";
    let mut interp = Interpreter::new();
    let types = check_canonical(source, &mut interp).unwrap();
    assert_eq!(types.last(), Some(&Type::int()));

    let mut interp = Interpreter::new();
    let mut eval = CanonicalEvaluator::new();
    assert!(matches!(
      eval_canonical(source, &mut interp, &mut eval).unwrap(),
      Value::Int(7)
    ));

    let js = transpile_canonical(source).unwrap();
    assert!(js.contains("const Nothing = { tag: \"Nothing\", args: [] };"));
    assert!(js.contains("unwrap(Just(7));"));
  }
}
