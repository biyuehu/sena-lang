use sena_core::typechecker::{Interpreter, Type};
use std::fmt::Display;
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
  sena_core::pipeline::check_canonical(code, inter)
    .map(|vec| vec.last().unwrap_or(&Type::unit()).clone())
}
