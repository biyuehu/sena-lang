use crate::typechecker::{Expr, Literal, Pattern, Statement};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug)]
pub enum Value {
  Int(i64),
  Float(f64),
  Bool(bool),
  Char(char),
  String(String),
  Unit,
  Ctor {
    name: String,
    args: Vec<Value>,
  },
  Closure {
    params: Vec<String>,
    body: Expr,
    env: Env,
    /// Already-applied arguments for partial application.
    applied: Vec<Value>,
  },
  CtorFn {
    name: String,
    arity: usize,
    applied: Vec<Value>,
  },
  Builtin {
    name: String,
    arity: usize,
    applied: Vec<Value>,
  },
}

#[derive(Clone, Debug)]
struct Frame {
  bindings: HashMap<String, Value>,
  parent: Option<Env>,
}

#[derive(Clone, Debug)]
pub struct Env(Rc<RefCell<Frame>>);

impl PartialEq for Env {
  fn eq(&self, other: &Self) -> bool {
    Rc::ptr_eq(&self.0, &other.0)
  }
}

impl Env {
  fn root() -> Self {
    Self(Rc::new(RefCell::new(Frame {
      bindings: HashMap::new(),
      parent: None,
    })))
  }

  fn extend(&self) -> Self {
    Self(Rc::new(RefCell::new(Frame {
      bindings: HashMap::new(),
      parent: Some(self.clone()),
    })))
  }

  fn define(&self, name: impl Into<String>, value: Value) {
    self.0.borrow_mut().bindings.insert(name.into(), value);
  }

  fn get(&self, name: &str) -> Option<Value> {
    let frame = self.0.borrow();
    frame
      .bindings
      .get(name)
      .cloned()
      .or_else(|| frame.parent.as_ref().and_then(|parent| parent.get(name)))
  }
}

/// Minimal lexically-scoped evaluator for the canonical `typechecker` AST,
/// suitable for compile-time evaluation (with step fuel) and REPL / tests.
pub struct CanonicalEvaluator {
  env: Env,
  remaining_steps: Option<usize>,
}

impl Default for CanonicalEvaluator {
  fn default() -> Self {
    Self::new()
  }
}

impl CanonicalEvaluator {
  pub fn new() -> Self {
    let env = Env::root();
    for (name, arity) in [
      ("+", 2),
      ("-", 2),
      ("*", 2),
      ("/", 2),
      ("%", 2),
      ("==", 2),
      ("!=", 2),
      ("<", 2),
      ("<=", 2),
      (">", 2),
      (">=", 2),
      ("&&", 2),
      ("||", 2),
      ("!", 1),
    ] {
      env.define(
        name,
        Value::Builtin {
          name: name.into(),
          arity,
          applied: vec![],
        },
      );
    }
    Self {
      env,
      remaining_steps: None,
    }
  }

  pub fn with_fuel(mut self, steps: usize) -> Self {
    self.remaining_steps = Some(steps);
    self
  }

  pub fn eval_stmts(&mut self, stmts: &[Statement]) -> Result<Vec<Value>, String> {
    let mut results = Vec::with_capacity(stmts.len());
    let mut i = 0;
    while i < stmts.len() {
      if matches!(stmts[i], Statement::Let { .. }) {
        let start = i;
        while i < stmts.len() && matches!(stmts[i], Statement::Let { .. }) {
          i += 1;
        }
        // Pre-bind names as Unit so mutually recursive closures capture the
        // frame holding their peers before values are evaluated.
        for stmt in &stmts[start..i] {
          if let Statement::Let { name, .. } = stmt {
            self.env.define(name.clone(), Value::Unit);
          }
        }
        for stmt in &stmts[start..i] {
          if let Statement::Let { name, value, .. } = stmt {
            let evaluated = self.eval_expr(value, &self.env.clone())?;
            self.env.define(name.clone(), evaluated);
            results.push(Value::Unit);
          }
        }
      } else {
        results.push(self.eval_stmt(&stmts[i])?);
        i += 1;
      }
    }
    Ok(results)
  }

  pub fn eval_stmt(&mut self, stmt: &Statement) -> Result<Value, String> {
    match stmt {
      Statement::Let { name, value, .. } => {
        self.env.define(name.clone(), Value::Unit);
        let evaluated = self.eval_expr(value, &self.env.clone())?;
        self.env.define(name.clone(), evaluated);
        Ok(Value::Unit)
      }
      Statement::LetIntrinsic { .. } => Ok(Value::Unit),
      Statement::Type { constructors, .. } => {
        for (name, fields) in constructors {
          self.register_ctor(name, fields.len());
        }
        Ok(Value::Unit)
      }
      Statement::Gadt { constructors, .. } => {
        for (name, fields, _) in constructors {
          self.register_ctor(name, fields.len());
        }
        Ok(Value::Unit)
      }
      Statement::Expr(expr) => self.eval_expr(expr, &self.env.clone()),
    }
  }

  fn register_ctor(&self, name: &str, arity: usize) {
    self.env.define(
      name,
      if arity == 0 {
        Value::Ctor {
          name: name.into(),
          args: vec![],
        }
      } else {
        Value::CtorFn {
          name: name.into(),
          arity,
          applied: vec![],
        }
      },
    );
  }

  fn tick(&mut self) -> Result<(), String> {
    if let Some(steps) = self.remaining_steps.as_mut() {
      if *steps == 0 {
        return Err("Evaluation step limit exceeded".into());
      }
      *steps -= 1;
    }
    Ok(())
  }

  pub fn eval_expr(&mut self, expr: &Expr, env: &Env) -> Result<Value, String> {
    self.tick()?;
    match expr {
      Expr::Literal(lit) => Ok(match lit {
        Literal::Int(v) => Value::Int(*v),
        Literal::Float(v) => Value::Float(*v),
        Literal::Bool(v) => Value::Bool(*v),
        Literal::Char(v) => Value::Char(*v),
        Literal::String(v) => Value::String(v.clone()),
        Literal::Unit => Value::Unit,
      }),
      Expr::Ident(name) => env
        .get(name)
        .ok_or_else(|| format!("Undefined variable '{}'", name)),
      Expr::Lambda { params, body, .. } => Ok(Value::Closure {
        params: params.iter().map(|(name, _)| name.clone()).collect(),
        body: (**body).clone(),
        env: env.clone(),
        applied: vec![],
      }),
      Expr::Call { callee, params, .. } => {
        let mut current = self.eval_expr(callee, env)?;
        for arg_expr in params {
          let arg = self.eval_expr(arg_expr, env)?;
          current = self.apply(current, arg)?;
        }
        Ok(current)
      }
      Expr::Case { scrutinee, arms } => {
        let value = self.eval_expr(scrutinee, env)?;
        for (pattern, body) in arms {
          let arm_env = env.extend();
          if match_pattern(pattern, &value, &arm_env) {
            return self.eval_expr(body, &arm_env);
          }
        }
        Err("Non-exhaustive pattern match at runtime".into())
      }
      Expr::Let {
        name, value, body, ..
      } => {
        let let_env = env.extend();
        // Pre-bind for recursive local let.
        let_env.define(name.clone(), Value::Unit);
        let evaluated = self.eval_expr(value, &let_env)?;
        let_env.define(name.clone(), evaluated);
        self.eval_expr(body, &let_env)
      }
      Expr::Annotation { expr, .. } => self.eval_expr(expr, env),
    }
  }

  fn apply(&mut self, callee: Value, arg: Value) -> Result<Value, String> {
    match callee {
      Value::Closure {
        params,
        body,
        env,
        mut applied,
      } => {
        applied.push(arg);
        if applied.len() < params.len() {
          return Ok(Value::Closure {
            params,
            body,
            env,
            applied,
          });
        }
        let call_env = env.extend();
        for (param, value) in params.iter().zip(applied.iter()) {
          call_env.define(param.clone(), value.clone());
        }
        self.eval_expr(&body, &call_env)
      }
      Value::CtorFn {
        name,
        arity,
        mut applied,
      } => {
        applied.push(arg);
        Ok(if applied.len() < arity {
          Value::CtorFn {
            name,
            arity,
            applied,
          }
        } else {
          Value::Ctor {
            name,
            args: applied,
          }
        })
      }
      Value::Builtin {
        name,
        arity,
        mut applied,
      } => {
        applied.push(arg);
        if applied.len() < arity {
          return Ok(Value::Builtin {
            name,
            arity,
            applied,
          });
        }
        eval_builtin(&name, &applied)
      }
      other => Err(format!("Cannot call non-function value: {:?}", other)),
    }
  }
}

fn match_pattern(pattern: &Pattern, value: &Value, env: &Env) -> bool {
  match pattern {
    Pattern::Wildcard => true,
    Pattern::Ident(name) => match env.get(name) {
      // Nullary constructors resolve in env as zero-arg Ctor values.
      Some(Value::Ctor { name: cname, args }) if args.is_empty() && cname == *name => {
        matches!(value, Value::Ctor { name: vname, args: vargs } if vname == name && vargs.is_empty())
      }
      _ => {
        env.define(name.clone(), value.clone());
        true
      }
    },
    Pattern::Literal(lit) => match (lit, value) {
      (Literal::Int(a), Value::Int(b)) => a == b,
      (Literal::Float(a), Value::Float(b)) => a == b,
      (Literal::Bool(a), Value::Bool(b)) => a == b,
      (Literal::Char(a), Value::Char(b)) => a == b,
      (Literal::String(a), Value::String(b)) => a == b,
      (Literal::Unit, Value::Unit) => true,
      _ => false,
    },
    Pattern::Constructor(name, sub_patterns) => match value {
      Value::Ctor { name: vname, args } if vname == name && args.len() == sub_patterns.len() => {
        sub_patterns
          .iter()
          .zip(args.iter())
          .all(|(p, v)| match_pattern(p, v, env))
      }
      _ => false,
    },
  }
}

fn values_equal(lhs: &Value, rhs: &Value) -> bool {
  use Value::*;
  match (lhs, rhs) {
    (Int(a), Int(b)) => a == b,
    (Float(a), Float(b)) => a == b,
    (Bool(a), Bool(b)) => a == b,
    (Char(a), Char(b)) => a == b,
    (String(a), String(b)) => a == b,
    (Unit, Unit) => true,
    (Ctor { name: n1, args: a1 }, Ctor { name: n2, args: a2 }) => {
      n1 == n2 && a1.len() == a2.len() && a1.iter().zip(a2).all(|(x, y)| values_equal(x, y))
    }
    _ => false,
  }
}

fn eval_builtin(name: &str, args: &[Value]) -> Result<Value, String> {
  use Value::*;
  match (name, args) {
    ("+", [Int(a), Int(b)]) => Ok(Int(a + b)),
    ("-", [Int(a), Int(b)]) => Ok(Int(a - b)),
    ("*", [Int(a), Int(b)]) => Ok(Int(a * b)),
    ("/", [Int(a), Int(b)]) => {
      if *b == 0 {
        Err("Division by zero".into())
      } else {
        Ok(Int(a / b))
      }
    }
    ("%", [Int(a), Int(b)]) => Ok(Int(a % b)),
    ("+", [Float(a), Float(b)]) => Ok(Float(a + b)),
    ("-", [Float(a), Float(b)]) => Ok(Float(a - b)),
    ("*", [Float(a), Float(b)]) => Ok(Float(a * b)),
    ("/", [Float(a), Float(b)]) => Ok(Float(a / b)),
    ("==", [a, b]) => Ok(Bool(values_equal(a, b))),
    ("!=", [a, b]) => Ok(Bool(!values_equal(a, b))),
    ("<", [Int(a), Int(b)]) => Ok(Bool(a < b)),
    ("<=", [Int(a), Int(b)]) => Ok(Bool(a <= b)),
    (">", [Int(a), Int(b)]) => Ok(Bool(a > b)),
    (">=", [Int(a), Int(b)]) => Ok(Bool(a >= b)),
    ("&&", [Bool(a), Bool(b)]) => Ok(Bool(*a && *b)),
    ("||", [Bool(a), Bool(b)]) => Ok(Bool(*a || *b)),
    ("!", [Bool(a)]) => Ok(Bool(!a)),
    _ => Err(format!("Invalid builtin call '{}' with {:?}", name, args)),
  }
}

#[cfg(test)]
mod tests {
  use super::{CanonicalEvaluator, Value};
  use crate::{lexer::Lexer, parser::canonical::CanonicalParser};

  fn eval(source: &str) -> Value {
    let tokens = Lexer::new(source).collect::<Result<Vec<_>, _>>().unwrap();
    let stmts = CanonicalParser::new(tokens, true)
      .collect::<Result<Vec<_>, _>>()
      .unwrap();
    CanonicalEvaluator::new()
      .eval_stmts(&stmts)
      .unwrap()
      .pop()
      .unwrap()
  }

  #[test]
  fn closure_captures_all_outer_params() {
    // Regression test for TODO.md: (g, f) => (x) => f(g(x))
    assert!(matches!(
      eval(
        "let compose = (g, f) => (x) => f(g(x))
         let add1 = (n) => n + 1
         let mul2 = (n) => n * 2
         compose(add1, mul2)(3)"
      ),
      Value::Int(8)
    ));
  }

  #[test]
  fn evaluates_recursive_factorial() {
    assert!(matches!(
      eval(
        "let fact = (n) => if n <= 1 then 1 else n * fact(n - 1)
         fact(5)"
      ),
      Value::Int(120)
    ));
  }

  #[test]
  fn evaluates_mutual_recursion() {
    assert!(matches!(
      eval(
        "let is_even = (n) => if n == 0 then True else is_odd(n - 1)
         let is_odd = (n) => if n == 0 then False else is_even(n - 1)
         is_even(6)"
      ),
      Value::Bool(true)
    ));
  }

  #[test]
  fn evaluates_adt_match_and_nullary_ctor() {
    assert!(matches!(
      eval(
        "type Maybe = [a] Nothing | Just(a)
         let unwrap = (m) => match m then | Just(x) => x | Nothing => 0
         unwrap(Just(42)) + unwrap(Nothing)"
      ),
      Value::Int(42)
    ));
  }

  #[test]
  fn fuel_limit_stops_divergence() {
    let tokens = Lexer::new("let loop = (x) => loop(x)\nloop(1)")
      .collect::<Result<Vec<_>, _>>()
      .unwrap();
    let stmts = CanonicalParser::new(tokens, true)
      .collect::<Result<Vec<_>, _>>()
      .unwrap();
    assert!(CanonicalEvaluator::new()
      .with_fuel(50)
      .eval_stmts(&stmts)
      .is_err());
  }
}
