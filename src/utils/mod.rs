use crate::utils::temp::convert_program;
use sena_core::typechecker::{Interpreter, Type};
use std::fmt::Display;
mod temp;
pub enum RunningMode {
  Lexer,
  Parser,
  Checker,
  Evaluator,
  Type,
  UnsafeEvaluator,
}
impl From<String> for RunningMode {
  fn from(s: String) -> Self {
    match s.to_lowercase().as_str() {
      "lexer" => RunningMode::Lexer,
      "parser" => RunningMode::Parser,
      "checker" => RunningMode::Checker,
      "evaluator" => RunningMode::Evaluator,
      "type" => RunningMode::Type,
      _ => RunningMode::Evaluator,
    }
  }
}
impl From<RunningMode> for String {
  fn from(mode: RunningMode) -> Self {
    match mode {
      RunningMode::Lexer => "Lexer",
      RunningMode::Parser => "Parser",
      RunningMode::Checker => "Checker",
      RunningMode::Evaluator => "Evaluator",
      RunningMode::Type => "Type",
      RunningMode::UnsafeEvaluator => "UnsafeEvaluator",
    }
    .into()
  }
}
impl Display for RunningMode {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}", self.to_string())
  }
}
pub fn type_of_code(code: &str, inter: &mut Interpreter) -> Result<Type, String> {
  let program = convert_program(sena_core::pipeline::get_ast(code)?);
  inter
    .process_stmts(program.as_slice())
    .map(|vec| vec.last().unwrap_or(&Type::unit()).clone())
    .map_err(|err| format!("Checker error: {}", err))
}
