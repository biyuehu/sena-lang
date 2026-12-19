use crate::typechecker::{Expr, Literal, Pattern, Statement};
use std::collections::HashSet;

/// Transpiles the canonical `typechecker` AST to JavaScript.
pub struct CanonicalJavaScriptTranspiler;

impl CanonicalJavaScriptTranspiler {
  pub fn transpile(stmts: &[Statement]) -> String {
    let mut nullary_ctors = HashSet::new();
    stmts
      .iter()
      .filter_map(|stmt| Self::transpile_stmt(stmt, &mut nullary_ctors))
      .collect::<Vec<_>>()
      .join("\n")
  }

  fn transpile_stmt(stmt: &Statement, nullary_ctors: &mut HashSet<String>) -> Option<String> {
    match stmt {
      Statement::Let { name, value, .. } => Some(format!(
        "const {} = {};",
        name,
        Self::transpile_expr(value, nullary_ctors)
      )),
      Statement::LetIntrinsic { .. } => None,
      Statement::Type { constructors, .. } => Some(
        constructors
          .iter()
          .map(|(name, fields)| {
            if fields.is_empty() {
              nullary_ctors.insert(name.clone());
            }
            Self::transpile_ctor(name, fields.len())
          })
          .collect::<Vec<_>>()
          .join("\n"),
      ),
      Statement::Gadt { constructors, .. } => Some(
        constructors
          .iter()
          .map(|(name, fields, _)| {
            if fields.is_empty() {
              nullary_ctors.insert(name.clone());
            }
            Self::transpile_ctor(name, fields.len())
          })
          .collect::<Vec<_>>()
          .join("\n"),
      ),
      Statement::Expr(expr) => Some(format!("{};", Self::transpile_expr(expr, nullary_ctors))),
    }
  }

  fn transpile_ctor(name: &str, arity: usize) -> String {
    if arity == 0 {
      format!("const {} = {{ tag: {:?}, args: [] }};", name, name)
    } else {
      let params = (0..arity)
        .map(|i| format!("a{}", i))
        .collect::<Vec<_>>()
        .join(", ");
      format!(
        "const {} = ({}) => ({{ tag: {:?}, args: [{}] }});",
        name, params, name, params
      )
    }
  }

  fn transpile_expr(expr: &Expr, nullary_ctors: &HashSet<String>) -> String {
    match expr {
      Expr::Literal(lit) => Self::transpile_literal(lit),
      Expr::Ident(name) => name.clone(),
      Expr::Lambda { params, body, .. } => {
        let param_list = params
          .iter()
          .map(|(name, _)| name.as_str())
          .collect::<Vec<_>>()
          .join(", ");
        format!(
          "({}) => {}",
          param_list,
          Self::transpile_expr(body, nullary_ctors)
        )
      }
      Expr::Call { callee, params, .. } => {
        if let Expr::Ident(op) = callee.as_ref() {
          if let Some(js) = Self::transpile_operator_call(op, params, nullary_ctors) {
            return js;
          }
        }
        format!(
          "{}({})",
          Self::transpile_expr(callee, nullary_ctors),
          params
            .iter()
            .map(|p| Self::transpile_expr(p, nullary_ctors))
            .collect::<Vec<_>>()
            .join(", ")
        )
      }
      Expr::Case { scrutinee, arms } => {
        let branches = arms
          .iter()
          .map(|(pattern, body)| {
            let (cond, bindings) = Self::compile_pattern(pattern, "_s", nullary_ctors);
            let body_js = Self::transpile_expr(body, nullary_ctors);
            let bind_js = bindings.join(" ");
            if cond == "true" {
              format!("{{ {} return {}; }}", bind_js, body_js)
            } else {
              format!("if ({}) {{ {} return {}; }}", cond, bind_js, body_js)
            }
          })
          .collect::<Vec<_>>()
          .join(" ");
        format!(
          "(() => {{ const _s = {}; {} throw new Error(\"Non-exhaustive pattern match\"); }})()",
          Self::transpile_expr(scrutinee, nullary_ctors),
          branches
        )
      }
      Expr::Let {
        name, value, body, ..
      } => format!(
        "(() => {{ const {} = {}; return {}; }})()",
        name,
        Self::transpile_expr(value, nullary_ctors),
        Self::transpile_expr(body, nullary_ctors)
      ),
      Expr::Annotation { expr, .. } => Self::transpile_expr(expr, nullary_ctors),
    }
  }

  fn transpile_operator_call(
    op: &str,
    params: &[Expr],
    nullary_ctors: &HashSet<String>,
  ) -> Option<String> {
    match (op, params) {
      ("-", [operand]) => Some(format!(
        "(-{})",
        Self::transpile_expr(operand, nullary_ctors)
      )),
      ("!", [operand]) => Some(format!(
        "(!{})",
        Self::transpile_expr(operand, nullary_ctors)
      )),
      ("+" | "-" | "*" | "/" | "%" | "<" | "<=" | ">" | ">=" | "&&" | "||", [lhs, rhs]) => {
        Some(format!(
          "({} {} {})",
          Self::transpile_expr(lhs, nullary_ctors),
          op,
          Self::transpile_expr(rhs, nullary_ctors)
        ))
      }
      ("==", [lhs, rhs]) => Some(format!(
        "({} === {})",
        Self::transpile_expr(lhs, nullary_ctors),
        Self::transpile_expr(rhs, nullary_ctors)
      )),
      ("!=", [lhs, rhs]) => Some(format!(
        "({} !== {})",
        Self::transpile_expr(lhs, nullary_ctors),
        Self::transpile_expr(rhs, nullary_ctors)
      )),
      _ => None,
    }
  }

  fn compile_pattern(
    pattern: &Pattern,
    target: &str,
    nullary_ctors: &HashSet<String>,
  ) -> (String, Vec<String>) {
    match pattern {
      Pattern::Wildcard => ("true".into(), vec![]),
      Pattern::Ident(name) if nullary_ctors.contains(name) => (
        format!(
          "{}.tag === {:?} && {}.args.length === 0",
          target, name, target
        ),
        vec![],
      ),
      Pattern::Ident(name) => ("true".into(), vec![format!("const {} = {};", name, target)]),
      Pattern::Literal(lit) => (
        format!("{} === {}", target, Self::transpile_literal(lit)),
        vec![],
      ),
      Pattern::Constructor(name, sub_patterns) => {
        let mut conds = vec![format!(
          "{}.tag === {:?} && {}.args.length === {}",
          target,
          name,
          target,
          sub_patterns.len()
        )];
        let mut bindings = vec![];
        for (i, sub) in sub_patterns.iter().enumerate() {
          let (sub_cond, mut sub_bindings) =
            Self::compile_pattern(sub, &format!("{}.args[{}]", target, i), nullary_ctors);
          if sub_cond != "true" {
            conds.push(sub_cond);
          }
          bindings.append(&mut sub_bindings);
        }
        (conds.join(" && "), bindings)
      }
    }
  }

  fn transpile_literal(lit: &Literal) -> String {
    match lit {
      Literal::Int(v) => v.to_string(),
      Literal::Float(v) => v.to_string(),
      Literal::Bool(v) => v.to_string(),
      Literal::Char(v) => format!("{:?}", v.to_string()),
      Literal::String(v) => format!("{:?}", v),
      Literal::Unit => "undefined".into(),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::CanonicalJavaScriptTranspiler;
  use crate::{lexer::Lexer, parser::canonical::CanonicalParser};

  fn emit(source: &str) -> String {
    let tokens = Lexer::new(source).collect::<Result<Vec<_>, _>>().unwrap();
    let stmts = CanonicalParser::new(tokens, true)
      .collect::<Result<Vec<_>, _>>()
      .unwrap();
    CanonicalJavaScriptTranspiler::transpile(&stmts)
  }

  #[test]
  fn emits_operators_and_equality() {
    assert_eq!(emit("1 + 2 == 3"), "((1 + 2) === 3);");
    assert_eq!(emit("-3"), "(-3);");
  }

  #[test]
  fn emits_if_as_case_iife() {
    assert_eq!(
      emit("if True then 1 else 2"),
      "(() => { const _s = true; if (_s === true) {  return 1; } if (_s === false) {  return 2; } throw new Error(\"Non-exhaustive pattern match\"); })();"
    );
  }

  #[test]
  fn emits_adt_constructors_and_match() {
    let js = emit(
      "type Maybe = [a] Nothing | Just(a)
       let unwrap = (m) => match m then | Just(x) => x | Nothing => 0",
    );
    assert!(js.contains("const Nothing = { tag: \"Nothing\", args: [] };"));
    assert!(js.contains("const Just = (a0) => ({ tag: \"Just\", args: [a0] });"));
    assert!(js.contains("_s.tag === \"Just\" && _s.args.length === 1"));
    assert!(js.contains("const x = _s.args[0];"));
    assert!(js.contains("_s.tag === \"Nothing\" && _s.args.length === 0"));
  }

  #[test]
  fn emits_lambda_and_let() {
    assert_eq!(
      emit("let compose = (g, f) => (x) => f(g(x))"),
      "const compose = (g, f) => (x) => f(g(x));"
    );
  }
}
