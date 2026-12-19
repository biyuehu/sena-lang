//! System Fω — extends the λ2 implementation with:
//!
//! * **Kind system** (`Kind::Star`, `Kind::Arrow`)
//! * **`Type::TypeAbs`** — type-level lambda `Λ(α: κ). τ`
//! * **`Type::normalize`** — beta-reduce type-level redexes before unification
//! * **`TypeRegistry`** — global registry of type declarations; pre-seeded with
//!   built-in primitive types
//! * **`KindEnv`** — kind environment threaded through kind/type checking
//! * **`resolve_type`** — post-parser pass: `Con("a")` → `TypeVar("a")` for bound names
//! * **`Statement`** — top-level `let` and `type` declarations
//! * **`Interpreter`** — processes statements, growing the shared environments
//!
//! All existing λ2 tests pass unchanged.

#![allow(dead_code)]

use std::{
  collections::{HashMap, HashSet},
  fmt,
  mem::take,
};

// ==============================================================================
// Literals
// ==============================================================================

#[derive(PartialEq, Clone, Debug)]
pub enum Literal {
  String(String),
  Char(char),
  Int(i64),
  Float(f64),
  Bool(bool),
  Unit,
}

// ==============================================================================
// Kind
// ==============================================================================

/// The kind of a type expression — "the type of types".
///
/// ```text
/// *           — proper type (can classify values)
/// * → *       — unary type constructor (e.g. Maybe)
/// * → * → *   — binary type constructor (e.g. Either)
/// ```
#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
  Star,
  Arrow(Box<Kind>, Box<Kind>),
}

impl Kind {
  pub fn star() -> Self {
    Kind::Star
  }

  pub fn arrow(k1: Kind, k2: Kind) -> Self {
    Kind::Arrow(Box::new(k1), Box::new(k2))
  }

  /// Build `* → * → … → *` (n arrows) for an n-parameter type constructor.
  ///
  /// `n_ary(0)` = `*`, `n_ary(1)` = `* → *`, `n_ary(2)` = `* → * → *`.
  pub fn n_ary(n: usize) -> Self {
    (0..n).fold(Kind::Star, |acc, _| {
      Kind::Arrow(Box::new(Kind::Star), Box::new(acc))
    })
  }
}

impl fmt::Display for Kind {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Kind::Star => write!(f, "*"),
      Kind::Arrow(k1, k2) => match k1.as_ref() {
        Kind::Arrow(_, _) => write!(f, "({}) → {}", k1, k2),
        _ => write!(f, "{} → {}", k1, k2),
      },
    }
  }
}

// ==============================================================================
// Types
// ==============================================================================

/// Type AST for System Fω.
///
/// Two distinct notions of "type variable":
/// * `Var(usize)` — unification variable, internal to inference, substituted away.
/// * `TypeVar(String)` — rigid named variable, bound by `∀` or `Λ` (never unified).
///
/// Free `TypeVar`s whose kind is not in the `KindEnv` are assumed to have kind `*`
/// (open-term friendly; strict mode can be added later).
#[derive(Clone, PartialEq, Debug)]
pub enum Type {
  Con(String),
  Var(usize),
  TypeVar(String),
  App(Box<Type>, Box<Type>),
  Arrow(Box<Type>, Box<Type>),
  /// ∀(α: κ). τ — universally quantified type, with explicit kind on the binder.
  /// In λ2 the kind is always `*`; in λω it may be any kind (e.g. `* → *`).
  Forall(String, Kind, Box<Type>),
  /// **λω** — type-level lambda: `Λ(param : kind). body`.
  /// Has kind `kind → kind(body)`.
  TypeAbs {
    // TODO: 考虑是否必要
    param: String,
    kind: Kind,
    body: Box<Type>,
  },
}

// ── Smart constructors ─────────────────────────────────────────────────────────

macro_rules! gen_type_constructors {
    ($($name:ident),* $(,)?) => {
        impl Type {
            $(
                pub fn $name() -> Self {
                    let mut chars = stringify!($name).chars();
                    Type::Con(format!(
                        "{}{}",
                        chars.next().unwrap().to_uppercase(),
                        chars.collect::<String>()
                    ))
                }
            )*
        }
    };
}
gen_type_constructors!(int, float, bool, string, char, unit);

impl Type {
  pub fn arrow(arg: Type, ret: Type) -> Type {
    Type::Arrow(Box::new(arg), Box::new(ret))
  }
  /// `∀(var: kind). body` — explicit kind on binder.
  pub fn forall_kinded(var: impl Into<String>, kind: Kind, body: Type) -> Type {
    Type::Forall(var.into(), kind, Box::new(body))
  }
  /// Convenience: `∀(var: *). body` — the common case.
  pub fn forall(var: impl Into<String>, body: Type) -> Type {
    Type::Forall(var.into(), Kind::Star, Box::new(body))
  }
  pub fn app(self, arg: Type) -> Type {
    Type::App(Box::new(self), Box::new(arg))
  }
  pub fn type_var(name: impl Into<String>) -> Type {
    Type::TypeVar(name.into())
  }
  pub fn type_abs(param: impl Into<String>, kind: Kind, body: Type) -> Type {
    Type::TypeAbs {
      param: param.into(),
      kind,
      body: Box::new(body),
    }
  }

  // ── Substitution ──────────────────────────────────────────────────────────

  /// Substitute all free occurrences of named type variable `var` with
  /// `replacement`, respecting shadowing in `∀` and `Λ` binders.
  pub fn subst_type(&self, var: &str, replacement: &Type) -> Type {
    match self {
      Type::TypeVar(n) if n == var => replacement.clone(),
      Type::TypeVar(_) | Type::Con(_) | Type::Var(_) => self.clone(),
      Type::Arrow(p, r) => Type::Arrow(
        Box::new(p.subst_type(var, replacement)),
        Box::new(r.subst_type(var, replacement)),
      ),
      Type::App(t1, t2) => Type::App(
        Box::new(t1.subst_type(var, replacement)),
        Box::new(t2.subst_type(var, replacement)),
      ),
      Type::Forall(bound, k, body) => {
        if bound == var {
          self.clone()
        } else {
          Type::Forall(
            bound.clone(),
            k.clone(),
            Box::new(body.subst_type(var, replacement)),
          )
        }
      }
      Type::TypeAbs { param, kind, body } => {
        if param == var {
          self.clone()
        } else {
          Type::TypeAbs {
            param: param.clone(),
            kind: kind.clone(),
            body: Box::new(body.subst_type(var, replacement)),
          }
        }
      }
    }
  }

  // ── Free variable sets ────────────────────────────────────────────────────

  pub fn free_type_vars(&self) -> HashSet<String> {
    match self {
      Type::TypeVar(n) => std::iter::once(n.clone()).collect(),
      Type::Con(_) | Type::Var(_) => HashSet::new(),
      Type::Arrow(p, r) => {
        let mut s = p.free_type_vars();
        s.extend(r.free_type_vars());
        s
      }
      Type::App(t1, t2) => {
        let mut s = t1.free_type_vars();
        s.extend(t2.free_type_vars());
        s
      }
      Type::Forall(b, _, body) => {
        let mut s = body.free_type_vars();
        s.remove(b);
        s
      }
      Type::TypeAbs { param, body, .. } => {
        let mut s = body.free_type_vars();
        s.remove(param);
        s
      }
    }
  }

  pub fn free_unification_vars(&self) -> HashSet<usize> {
    match self {
      Type::Var(id) => std::iter::once(*id).collect(),
      Type::Con(_) | Type::TypeVar(_) => HashSet::new(),
      Type::Arrow(p, r) => {
        let mut s = p.free_unification_vars();
        s.extend(r.free_unification_vars());
        s
      }
      Type::App(t1, t2) => {
        let mut s = t1.free_unification_vars();
        s.extend(t2.free_unification_vars());
        s
      }
      Type::Forall(_, _, body) | Type::TypeAbs { body, .. } => body.free_unification_vars(),
    }
  }

  // ── Beta normalization ────────────────────────────────────────────────────

  /// Reduce all type-level beta redexes: `(Λα. τ) σ → τ[σ/α]`.
  ///
  /// Called before unification so that type aliases (defined as `TypeAbs`) are
  /// transparent to the unifier and `App(Ref, arg)` reduces correctly.
  pub fn normalize(self) -> Type {
    match self {
      Type::App(f, a) => {
        let f = f.normalize();
        let a = a.normalize();
        match f {
          Type::TypeAbs { param, body, .. } => body.subst_type(&param, &a).normalize(),
          _ => Type::App(Box::new(f), Box::new(a)),
        }
      }
      Type::Arrow(p, r) => Type::Arrow(Box::new(p.normalize()), Box::new(r.normalize())),
      Type::Forall(v, k, b) => Type::Forall(v, k, Box::new(b.normalize())),
      Type::TypeAbs { param, kind, body } => Type::TypeAbs {
        param,
        kind,
        body: Box::new(body.normalize()),
      },
      other => other,
    }
  }
}

// ── resolve_type ──────────────────────────────────────────────────────────────

/// Post-parser pass: convert `Con(name)` → `TypeVar(name)` for names in `bound`.
///
/// The parser cannot distinguish a type variable from a type constant
/// syntactically, so it emits everything as `Con`. Call this function on all
/// `Type` values produced by the parser before handing them to the type checker.
/// `bound` grows as we descend into `∀` and `Λ` binders.
///
/// When using *explicit* forall parameter lists (e.g. `∀[a, b]. a → b → a`),
/// initialise `bound` with those names before calling.
pub fn resolve_type(typ: Type, bound: &HashSet<String>) -> Type {
  match typ {
    Type::Con(ref n) if bound.contains(n.as_str()) => Type::TypeVar(n.clone()),
    Type::Con(_) | Type::Var(_) | Type::TypeVar(_) => typ,
    Type::Arrow(p, r) => Type::Arrow(
      Box::new(resolve_type(*p, bound)),
      Box::new(resolve_type(*r, bound)),
    ),
    Type::App(f, a) => Type::App(
      Box::new(resolve_type(*f, bound)),
      Box::new(resolve_type(*a, bound)),
    ),
    Type::Forall(var, kind, body) => {
      let mut b = bound.clone();
      b.insert(var.clone());
      Type::Forall(var, kind, Box::new(resolve_type(*body, &b)))
    }
    Type::TypeAbs { param, kind, body } => {
      let mut b = bound.clone();
      b.insert(param.clone());
      Type::TypeAbs {
        param,
        kind,
        body: Box::new(resolve_type(*body, &b)),
      }
    }
  }
}

// ── Display ───────────────────────────────────────────────────────────────────

impl fmt::Display for Type {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Type::Con(n) => write!(f, "{}", n),
      Type::Var(id) => write!(f, "?{}", id),
      Type::TypeVar(n) => write!(f, "{}", n),
      Type::App(func, arg) => write!(f, "({} {})", func, arg),
      Type::Arrow(p, r) => match p.as_ref() {
        Type::Arrow(_, _) | Type::Forall(_, _, _) | Type::TypeAbs { .. } => {
          write!(f, "({}) → {}", p, r)
        }
        _ => write!(f, "{} → {}", p, r),
      },
      Type::Forall(v, k, body) => match k {
        Kind::Star => write!(f, "∀{}. {}", v, body),
        _ => write!(f, "∀({}: {}). {}", v, k, body),
      },
      Type::TypeAbs { param, kind, body } => {
        write!(f, "Λ({}: {}). {}", param, kind, body)
      }
    }
  }
}

// ==============================================================================
// Type Registry
// ==============================================================================

/// A declared type in the global registry.
#[derive(Clone, Debug)]
pub enum TypeDecl {
  /// Algebraic data type.
  ///
  /// `params` — `(name, kind)` pairs. The name is used in constructor type
  /// synthesis; the kind is used for kind-checking field types and computing
  /// the overall kind of the type constructor.
  /// Params must be listed in declaration order.
  Adt {
    params: Vec<(String, Kind)>,
    constructors: Vec<(String, Vec<Type>)>,
  },
  /// Type alias.
  ///
  /// Stored as a `TypeAbs` chain when there are parameters, or as a raw `Type`
  /// for zero-parameter aliases.  `kind_of(Con(name))` delegates to the
  /// stored body; `App(Con(name), arg)` expands the alias before kind-checking.
  ///
  /// Example:
  /// ```text
  /// type Pair a b = (a, b)   — stored as Λ(a:*). Λ(b:*). (a, b)
  /// type Int2     = Int      — stored as Con("Int")
  /// ```
  Alias(Type),
  /// Primitive / built-in type constant with an explicit kind.
  Primitive(Kind),
}

/// Global registry of type-level declarations.
///
/// Pre-seeded with all built-in primitive types (all `*`).
/// User-defined ADTs are added via `Statement::Type`.
#[derive(Clone, Debug)]
pub struct TypeRegistry {
  declarations: HashMap<String, TypeDecl>,
  /// GADT constructor return types (constructor name → refined return), used to
  /// decide which constructors are possible for a given scrutinee type.
  constructor_returns: HashMap<String, Type>,
}

impl TypeRegistry {
  pub fn new() -> Self {
    let mut registry = Self {
      declarations: HashMap::new(),
      constructor_returns: HashMap::new(),
    };
    for name in &["Int", "Float", "Bool", "String", "Char", "Unit"] {
      registry
        .declarations
        .insert(name.to_string(), TypeDecl::Primitive(Kind::Star));
    }
    registry
  }

  pub fn register(&mut self, name: String, declaration: TypeDecl) {
    self.declarations.insert(name, declaration);
  }

  pub fn get(&self, name: &str) -> Option<&TypeDecl> {
    self.declarations.get(name)
  }
  /// Unfold type-alias constructors at the head so unification sees through
  /// `type MyInt = Int`. Aliases are acyclic by declaration order.
  pub fn expand_alias(&self, typ: &Type) -> Type {
    let mut cur = typ.clone();
    loop {
      let next = match &cur {
        Type::Con(name) => match self.get(name) {
          Some(TypeDecl::Alias(body)) => body.clone(),
          _ => return cur,
        },
        Type::App(f, a) => match f.as_ref() {
          Type::Con(name) => match self.get(name) {
            Some(TypeDecl::Alias(body)) => Type::App(Box::new(body.clone()), a.clone()).normalize(),
            _ => return cur,
          },
          _ => return cur,
        },
        _ => return cur,
      };
      if next == cur {
        return cur;
      }
      cur = next;
    }
  }

  /// Compute the kind of the type constructor from its parameter kinds.
  /// e.g. `[(a,*), (f,*→*)]` → `* → (* → *) → *`
  fn adt_kind(params: &[(String, Kind)]) -> Kind {
    params.iter().rfold(Kind::Star, |acc, (_, k)| {
      Kind::Arrow(Box::new(k.clone()), Box::new(acc))
    })
  }

  // ── Kind inference ────────────────────────────────────────────────────────

  /// Infer the kind of a type expression in `kind_env`.
  ///
  /// Free `TypeVar`s not present in `kind_env` are assumed kind `*` (open-term
  /// friendly — a strict mode can reject them if needed).
  pub fn kind_of(&self, typ: &Type, kind_env: &KindEnv) -> Result<Kind, String> {
    match typ {
      // Type constant: look up registry.
      Type::Con(name) => match self.declarations.get(name) {
        Some(TypeDecl::Primitive(k)) => Ok(k.clone()),
        Some(TypeDecl::Adt { params, .. }) => Ok(Self::adt_kind(params)),
        // Alias body is either a raw Type (0 params) or a TypeAbs chain.
        // Its kind IS the kind of the alias — delegate directly.
        Some(TypeDecl::Alias(body)) => {
          // body carries its own kind via TypeAbs, so use empty kind_env.
          self.kind_of(&body.clone(), &KindEnv::new())
        }
        None => Err(format!("Unknown type constructor: '{}'", name)),
      },

      // Named type variable: look up kind env; assume * if free.
      Type::TypeVar(name) => Ok(kind_env.get(name).unwrap_or(Kind::Star)),

      // Unification variable: assumed *.
      Type::Var(_) => Ok(Kind::Star),

      // τ₁ → τ₂: both sides must be *, result is *.
      Type::Arrow(p, r) => {
        self.check_kind(p, &Kind::Star, kind_env)?;
        self.check_kind(r, &Kind::Star, kind_env)?;
        Ok(Kind::Star)
      }

      // ∀(α: κ). τ: α bound at kind κ (from binder), body must be *, result is *.
      Type::Forall(var, k, body) => {
        let ext = kind_env.extend(var.clone(), k.clone());
        self.check_kind(body, &Kind::Star, &ext)?;
        Ok(Kind::Star)
      }

      // f a: f must have kind k₁ → k₂, a must have kind k₁, result k₂.
      //
      // Expansion order:
      //   1. Beta-reduce TypeAbs on the left (normalize).
      //   2. Expand Con aliases on the left.
      // Both may reveal a fresh redex, so we loop via recursion.
      Type::App(f, a) => {
        // 1. Try beta-reduce (handles TypeAbs on left).
        let normalized = typ.clone().normalize();
        if normalized != *typ {
          return self.kind_of(&normalized, kind_env);
        }
        // 2. Expand Con alias on the left, then recurse.
        if let Type::Con(name) = f.as_ref() {
          if let Some(TypeDecl::Alias(body)) = self.declarations.get(name.as_str()) {
            let expanded = Type::App(Box::new(body.clone()), a.clone());
            return self.kind_of(&expanded.normalize(), kind_env);
          }
        }
        match self.kind_of(f, kind_env)? {
          Kind::Arrow(k1, k2) => {
            self.check_kind(a, &k1, kind_env)?;
            Ok(*k2)
          }
          other => Err(format!(
            "Kind mismatch in type application: \
                         left-hand side has kind '{}', expected an arrow kind\n  \
                         in: ({}) ({})",
            other, f, a
          )),
        }
      }

      // Λ(α: κ). τ: result kind is κ → kind(τ).
      Type::TypeAbs { param, kind, body } => {
        let ext = kind_env.extend(param.clone(), kind.clone());
        let body_kind = self.kind_of(body, &ext)?;
        Ok(Kind::Arrow(Box::new(kind.clone()), Box::new(body_kind)))
      }
    }
  }

  pub fn check_kind(&self, typ: &Type, expected: &Kind, kind_env: &KindEnv) -> Result<(), String> {
    let actual = self.kind_of(typ, kind_env)?;
    if actual == *expected {
      Ok(())
    } else {
      Err(format!(
        "Kind mismatch: expected '{}', got '{}'\n  in type: {}",
        expected, actual, typ
      ))
    }
  }

  // ── Constructor type synthesis ────────────────────────────────────────────

  /// Synthesise the polytype for a data constructor.
  ///
  /// ```text
  /// type Maybe a = Nothing | Just a
  /// → Nothing : ∀a. Maybe a
  /// → Just    : ∀a. a → Maybe a
  /// ```
  pub fn synthesize_constructor_type(
    adt_name: &str,
    params: &[(String, Kind)],
    fields: &[Type],
    return_type: Option<Type>,
  ) -> Type {
    // Result type: explicit GADT return if given, else `((Con(name) a₁) … aₙ)`.
    let result_type = return_type.unwrap_or_else(|| {
      params
        .iter()
        .fold(Type::Con(adt_name.to_string()), |acc, (p, _)| {
          Type::App(Box::new(acc), Box::new(Type::TypeVar(p.to_string())))
        })
    });
    // Arrow chain over fields.
    let inner = fields.iter().rfold(result_type, |ret, field| {
      Type::Arrow(Box::new(field.clone()), Box::new(ret))
    });
    // Wrap in ∀ for each type parameter, carrying its kind.
    params.iter().rfold(inner, |body, (param, kind)| {
      Type::Forall(param.clone(), kind.clone(), Box::new(body))
    })
  }
}

impl Default for TypeRegistry {
  fn default() -> Self {
    Self::new()
  }
}

// ==============================================================================
// Kind Environment
// ==============================================================================

/// Mapping from type-variable names to their kinds.
/// Immutable-extend style — no parent chain needed (always small).
#[derive(Clone, Debug, Default)]
pub struct KindEnv {
  bindings: HashMap<String, Kind>,
}

impl KindEnv {
  pub fn new() -> Self {
    Self::default()
  }

  pub fn extend(&self, name: String, kind: Kind) -> Self {
    let mut new = self.clone();
    new.bindings.insert(name, kind);
    new
  }

  pub fn get(&self, name: &str) -> Option<Kind> {
    self.bindings.get(name).cloned()
  }
}

// ==============================================================================
// Patterns
// ==============================================================================
/// Case patterns: wildcard, variable binding, literal, or ADT constructor
/// with nested sub-patterns.
#[derive(Clone, Debug)]
pub enum Pattern {
  Wildcard,
  Ident(String),
  Literal(Literal),
  Constructor(String, Vec<Pattern>),
}
// ==============================================================================
// Expressions
// ==============================================================================
#[derive(Clone, Debug)]
pub enum Expr {
  Ident(String),
  Literal(Literal),
  Lambda {
    type_params: Vec<String>,
    params: Vec<(String, Option<Type>)>,
    body: Box<Expr>,
    return_type: Option<Type>,
  },
  Call {
    callee: Box<Expr>,
    type_args: Vec<Type>,
    params: Vec<Expr>,
  },
  /// Pattern matching: `case scrutinee of { pattern → body, … }`.
  Case {
    scrutinee: Box<Expr>,
    arms: Vec<(Pattern, Expr)>,
  },
  /// Let with generalization (inside expressions).
  Let {
    name: String,
    annotation: Option<Type>,
    value: Box<Expr>,
    body: Box<Expr>,
  },
  /// Type ascription: `(e : τ)`.
  Annotation {
    expr: Box<Expr>,
    ascribed_type: Type,
  },
}

// ==============================================================================
// Type Environment
// ==============================================================================

#[derive(Clone, Debug)]
pub struct TypeEnv {
  bindings: HashMap<String, Type>,
  parent: Option<Box<TypeEnv>>,
}

impl TypeEnv {
  pub fn new() -> Self {
    Self {
      bindings: HashMap::new(),
      parent: None,
    }
  }

  pub fn extend(parent: TypeEnv) -> Self {
    Self {
      bindings: HashMap::new(),
      parent: Some(Box::new(parent)),
    }
  }

  pub fn insert(&mut self, name: String, typ: Type) {
    self.bindings.insert(name, typ);
  }

  pub fn get(&self, name: &str) -> Option<Type> {
    self
      .bindings
      .get(name)
      .cloned()
      .or_else(|| self.parent.as_ref().and_then(|p| p.get(name)))
  }

  fn all_types(&self) -> Vec<Type> {
    let mut ts: Vec<Type> = self.bindings.values().cloned().collect();
    if let Some(p) = &self.parent {
      ts.extend(p.all_types());
    }
    ts
  }
}

impl Default for TypeEnv {
  fn default() -> Self {
    Self::new()
  }
}

// ==============================================================================
// Inference State
// ==============================================================================

struct InferState {
  next_var: usize,
  next_skolem: usize,
  next_gen: usize,
  substitutions: HashMap<usize, Type>,
  constraints: Vec<(Type, Type)>,
}

impl InferState {
  fn new() -> Self {
    Self {
      next_var: 0,
      next_skolem: 0,
      next_gen: 0,
      substitutions: HashMap::new(),
      constraints: Vec::new(),
    }
  }

  fn fresh_var(&mut self) -> Type {
    let id = self.next_var;
    self.next_var += 1;
    Type::Var(id)
  }

  fn fresh_skolem(&mut self) -> Type {
    let name = format!("$s{}", self.next_skolem);
    self.next_skolem += 1;
    Type::TypeVar(name)
  }

  fn fresh_gen_name(&mut self) -> String {
    let idx = self.next_gen;
    self.next_gen += 1;
    let ch = (b'a' + (idx % 26) as u8) as char;
    if idx < 26 {
      ch.to_string()
    } else {
      format!("{}{}", ch, idx / 26)
    }
  }

  fn push_constraint(&mut self, t1: Type, t2: Type) {
    self.constraints.push((t1, t2));
  }

  fn apply_subs(&self, typ: &Type) -> Type {
    match typ {
      Type::Var(id) => self
        .substitutions
        .get(id)
        .map(|s| self.apply_subs(s))
        .unwrap_or_else(|| typ.clone()),
      Type::Arrow(p, r) => Type::Arrow(Box::new(self.apply_subs(p)), Box::new(self.apply_subs(r))),
      Type::App(t1, t2) => Type::App(Box::new(self.apply_subs(t1)), Box::new(self.apply_subs(t2))),
      Type::Forall(v, k, b) => Type::Forall(v.clone(), k.clone(), Box::new(self.apply_subs(b))),
      Type::TypeAbs { param, kind, body } => Type::TypeAbs {
        param: param.clone(),
        kind: kind.clone(),
        body: Box::new(self.apply_subs(body)),
      },
      _ => typ.clone(),
    }
  }

  fn instantiate(&mut self, typ: &Type) -> Type {
    match typ {
      Type::Forall(var, _kind, body) => {
        // Fresh unification variable (kind tracking for unif vars is
        // deferred — they are assumed * which is fine for value-level use).
        let fresh = self.fresh_var();
        self.instantiate(&body.subst_type(var, &fresh))
      }
      _ => typ.clone(),
    }
  }

  /// Close a type over unification variables not free in the environment.
  fn generalize(&mut self, typ: &Type, env_free: &HashSet<usize>) -> Type {
    let typ = self.apply_subs(typ);
    let mut to_gen: Vec<usize> = typ
      .free_unification_vars()
      .difference(env_free)
      .copied()
      .collect();
    to_gen.sort();
    if to_gen.is_empty() {
      return typ;
    }

    let assignments: Vec<(usize, String)> = to_gen
      .iter()
      .map(|&id| (id, self.fresh_gen_name()))
      .collect();
    let mut result = typ;
    for (var_id, name) in &assignments {
      result = Self::replace_unif_var(result, *var_id, &Type::TypeVar(name.clone()));
    }
    for (_, name) in assignments.iter().rev() {
      result = Type::Forall(name.clone(), Kind::Star, Box::new(result));
    }
    result
  }

  fn replace_unif_var(typ: Type, id: usize, rep: &Type) -> Type {
    match typ {
      Type::Var(vid) if vid == id => rep.clone(),
      Type::Var(_) | Type::Con(_) | Type::TypeVar(_) => typ,
      Type::Arrow(p, r) => Type::Arrow(
        Box::new(Self::replace_unif_var(*p, id, rep)),
        Box::new(Self::replace_unif_var(*r, id, rep)),
      ),
      Type::App(t1, t2) => Type::App(
        Box::new(Self::replace_unif_var(*t1, id, rep)),
        Box::new(Self::replace_unif_var(*t2, id, rep)),
      ),
      Type::Forall(v, k, b) => Type::Forall(v, k, Box::new(Self::replace_unif_var(*b, id, rep))),
      Type::TypeAbs { param, kind, body } => Type::TypeAbs {
        param,
        kind,
        body: Box::new(Self::replace_unif_var(*body, id, rep)),
      },
    }
  }

  fn env_free_unification_vars(&self, env: &TypeEnv) -> HashSet<usize> {
    env
      .all_types()
      .iter()
      .flat_map(|typ| self.apply_subs(typ).free_unification_vars())
      .collect()
  }

  // ── Unification ──────────────────────────────────────────────────────────

  fn unify(&mut self, t1: &Type, t2: &Type, registry: &TypeRegistry) -> Result<(), String> {
    // Apply substitutions, beta-normalize, and unfold aliases before comparing.
    let t1 = registry.expand_alias(&self.apply_subs(t1).normalize());
    let t2 = registry.expand_alias(&self.apply_subs(t2).normalize());
    match (&t1, &t2) {
      (Type::Con(a), Type::Con(b)) if a == b => Ok(()),
      (Type::TypeVar(a), Type::TypeVar(b)) if a == b => Ok(()),
      (Type::TypeVar(a), Type::TypeVar(b)) => Err(format!(
        "Cannot unify rigid type variables '{}' and '{}'",
        a, b
      )),
      (Type::Var(id), _) => self.bind_var(*id, &t2, registry),
      (_, Type::Var(id)) => self.bind_var(*id, &t1, registry),
      (Type::Arrow(p1, r1), Type::Arrow(p2, r2)) => {
        let (p1, r1, p2, r2) = (p1.clone(), r1.clone(), p2.clone(), r2.clone());
        self.unify(&p1, &p2, registry)?;
        self.unify(&r1, &r2, registry)
      }
      (Type::App(f1, a1), Type::App(f2, a2)) => {
        let (f1, a1, f2, a2) = (f1.clone(), a1.clone(), f2.clone(), a2.clone());
        self.unify(&f1, &f2, registry)?;
        self.unify(&a1, &a2, registry)
      }
      // ∀: kinds of binders must match, then unify bodies under a fresh Skolem.
      (Type::Forall(a, k1, b1), Type::Forall(b, k2, b2)) => {
        if k1 != k2 {
          return Err(format!(
            "Kind mismatch in ∀ unification: binder '{}' has kind '{}', \
                         binder '{}' has kind '{}'",
            a, k1, b, k2
          ));
        }
        let sk = self.fresh_skolem();
        self.unify(&b1.subst_type(a, &sk), &b2.subst_type(b, &sk), registry)
      }
      // Λ: kinds must match, then unify bodies under a fresh Skolem.
      (
        Type::TypeAbs {
          param: p1,
          kind: k1,
          body: b1,
        },
        Type::TypeAbs {
          param: p2,
          kind: k2,
          body: b2,
        },
      ) => {
        if k1 != k2 {
          return Err(format!(
            "Kind mismatch in TypeAbs unification: {} vs {}",
            k1, k2
          ));
        }
        let sk = self.fresh_skolem();
        self.unify(&b1.subst_type(p1, &sk), &b2.subst_type(p2, &sk), registry)
      }
      _ => Err(format!(
        "Type mismatch: cannot unify\n    {}\nwith\n    {}",
        t1, t2
      )),
    }
  }

  fn bind_var(&mut self, id: usize, typ: &Type, registry: &TypeRegistry) -> Result<(), String> {
    if let Type::Var(other) = typ {
      if *other == id {
        return Ok(());
      }
    }
    if let Some(existing) = self.substitutions.get(&id).cloned() {
      return self.unify(&existing, typ, registry);
    }
    if self.occurs_in(id, typ) {
      return Err(format!("Occurs check: ?{} occurs in {}", id, typ));
    }
    self.substitutions.insert(id, typ.clone());
    Ok(())
  }

  fn occurs_in(&self, id: usize, typ: &Type) -> bool {
    match typ {
      Type::Var(other) => {
        if *other == id {
          return true;
        }
        self
          .substitutions
          .get(other)
          .map(|s| self.occurs_in(id, &s.clone()))
          .unwrap_or(false)
      }
      Type::Arrow(p, r) => self.occurs_in(id, p) || self.occurs_in(id, r),
      Type::App(t1, t2) => self.occurs_in(id, t1) || self.occurs_in(id, t2),
      Type::Forall(_, _, b) | Type::TypeAbs { body: b, .. } => self.occurs_in(id, b),
      _ => false,
    }
  }

  fn solve_constraints(&mut self, registry: &TypeRegistry) -> Result<(), String> {
    for (t1, t2) in take(&mut self.constraints) {
      self.unify(&t1, &t2, registry)?;
    }
    Ok(())
  }
}

// ==============================================================================
// Type Checker
// ==============================================================================

pub struct TypeChecker {
  pub env: TypeEnv,
  pub registry: TypeRegistry,
}

impl TypeChecker {
  pub fn new() -> Self {
    Self {
      env: TypeEnv::new(),
      registry: TypeRegistry::new(),
    }
  }

  pub fn define(&mut self, name: impl Into<String>, typ: Type) {
    self.env.insert(name.into(), typ);
  }

  pub fn kind_of(&self, typ: &Type) -> Result<Kind, String> {
    self.registry.kind_of(typ, &KindEnv::new())
  }

  // ── Core inference ────────────────────────────────────────────────────────
  //
  // `kind_env` grows when entering a generic lambda's `type_params` — it carries
  // the kind of each type parameter in scope so annotations referencing them kind-check.

  fn infer(
    expr: &Expr,
    env: &TypeEnv,
    state: &mut InferState,
    registry: &TypeRegistry,
    kind_env: &KindEnv,
  ) -> Result<Type, String> {
    match expr {
      Expr::Literal(literal) => Self::infer_literal(literal),

      Expr::Ident(name) => {
        let typ = env
          .get(name)
          .ok_or_else(|| format!("Unbound variable: '{}'", name))?;
        Ok(state.instantiate(&typ))
      }

      Expr::Lambda {
        type_params,
        params,
        body,
        return_type,
      } => {
        // Generic lambda `[A](x: A) => …`: bind type params rigidly, infer the
        // value lambda, then wrap the result in a Forall per type param.
        let ext_kind_env = type_params
          .iter()
          .fold(kind_env.clone(), |ke, tp| ke.extend(tp.clone(), Kind::Star));
        let lambda_type = Self::infer_lambda(
          params,
          body,
          return_type,
          env,
          state,
          registry,
          &ext_kind_env,
        )?;
        let lambda_type = state.apply_subs(&lambda_type);
        Ok(type_params.iter().rev().fold(lambda_type, |acc, tp| {
          Type::Forall(tp.clone(), Kind::Star, Box::new(acc))
        }))
      }

      Expr::Call {
        callee,
        type_args,
        params,
      } => Self::infer_call(callee, type_args, params, env, state, registry, kind_env),

      Expr::Case { scrutinee, arms } => {
        Self::infer_case(scrutinee, arms, env, state, registry, kind_env, None)
      }
      Expr::Let {
        name,
        annotation,
        value,
        body,
      } => Self::infer_let(
        name,
        annotation.as_ref(),
        value,
        body,
        env,
        state,
        registry,
        kind_env,
      ),

      // (e : τ) — ascription.
      Expr::Annotation {
        expr,
        ascribed_type,
      } => {
        registry
          .check_kind(ascribed_type, &Kind::Star, kind_env)
          .map_err(|e| format!("In type annotation: {}", e))?;
        let inferred = Self::infer(expr, env, state, registry, kind_env)?;
        state.push_constraint(inferred, ascribed_type.clone());
        Ok(ascribed_type.clone())
      }
    }
  }

  fn infer_literal(literal: &Literal) -> Result<Type, String> {
    Ok(match literal {
      Literal::Int(_) => Type::int(),
      Literal::Float(_) => Type::float(),
      Literal::Bool(_) => Type::bool(),
      Literal::String(_) => Type::string(),
      Literal::Char(_) => Type::char(),
      Literal::Unit => Type::unit(),
    })
  }

  fn infer_lambda(
    params: &[(String, Option<Type>)],
    body: &Expr,
    return_type: &Option<Type>,
    env: &TypeEnv,
    state: &mut InferState,
    registry: &TypeRegistry,
    kind_env: &KindEnv,
  ) -> Result<Type, String> {
    let mut new_env = TypeEnv::extend(env.clone());

    let param_tys = params
      .iter()
      .map(|(name, annotation)| {
        let typ = if let Some(annotation_type) = annotation {
          registry
            .check_kind(annotation_type, &Kind::Star, kind_env)
            .map_err(|e| format!("Parameter '{}': {}", name, e))?;
          annotation_type.clone()
        } else {
          state.fresh_var()
        };
        new_env.insert(name.clone(), typ.clone());
        Ok(typ)
      })
      .collect::<Result<Vec<_>, String>>()?;

    let body_type = match return_type {
      Some(ret) => {
        registry
          .check_kind(ret, &Kind::Star, kind_env)
          .map_err(|e| format!("Return type annotation: {}", e))?;
        if let Expr::Case { scrutinee, arms } = body {
          Self::infer_case(
            scrutinee,
            arms,
            &new_env,
            state,
            registry,
            kind_env,
            Some(ret),
          )?
        } else {
          let inferred = Self::infer(body, &new_env, state, registry, kind_env)?;
          state.push_constraint(inferred.clone(), ret.clone());
          inferred
        }
      }
      None => Self::infer(body, &new_env, state, registry, kind_env)?,
    };

    Ok(
      param_tys
        .into_iter()
        .rfold(body_type, |ret, p| Type::Arrow(Box::new(p), Box::new(ret))),
    )
  }

  fn infer_call(
    callee: &Expr,
    type_args: &[Type],
    params: &[Expr],
    env: &TypeEnv,
    state: &mut InferState,
    registry: &TypeRegistry,
    kind_env: &KindEnv,
  ) -> Result<Type, String> {
    // With explicit type args, take the callee's polymorphic scheme without
    // eager instantiation; otherwise infer normally (Ident instantiates).
    let mut cur = if type_args.is_empty() {
      Self::infer(callee, env, state, registry, kind_env)?
    } else {
      match callee {
        Expr::Ident(name) => env
          .get(name)
          .ok_or_else(|| format!("Unbound variable: '{}'", name))?,
        _ => Self::infer(callee, env, state, registry, kind_env)?,
      }
    };
    // Explicit type application `f[Int]`: instantiate Forall binders with the args.
    for arg in type_args {
      cur = match state.apply_subs(&cur).normalize() {
        Type::Forall(var, k, body) => {
          registry
            .check_kind(arg, &k, kind_env)
            .map_err(|e| format!("In type-application argument: {}", e))?;
          body.subst_type(&var, arg).normalize()
        }
        other => return Err(format!("Type application requires ∀α. τ, got: {}", other)),
      };
    }
    for param in params {
      let param_type = Self::infer(param, env, state, registry, kind_env)?;
      let ret_type = state.fresh_var();
      state.push_constraint(
        cur,
        Type::Arrow(Box::new(param_type), Box::new(ret_type.clone())),
      );
      cur = ret_type;
    }
    Ok(cur)
  }

  fn infer_case(
    scrutinee: &Expr,
    arms: &[(Pattern, Expr)],
    env: &TypeEnv,
    state: &mut InferState,
    registry: &TypeRegistry,
    kind_env: &KindEnv,
    expected: Option<&Type>,
  ) -> Result<Type, String> {
    let scrut_type = Self::infer(scrutinee, env, state, registry, kind_env)?;
    // Resolve the scrutinee first so each arm refines against a concrete type.
    state.solve_constraints(registry)?;
    let scrut_type = state.apply_subs(&scrut_type);
    // In checking mode (expected given, e.g. a lambda return type) the result
    // type IS the expected type, so GADT refinement applies to it per arm.
    let result_type = match expected {
      Some(t) => t.clone(),
      None => state.fresh_var(),
    };
    for (pattern, body) in arms {
      let mut arm_env = TypeEnv::extend(env.clone());
      // GADT refinement is local to each arm: snapshot global substitution and
      // constraints, refine the scrutinee's rigid vars against the constructor
      // return, solve this arm locally, then restore so incompatible refinements
      // across arms (a ~ Int vs a ~ Bool) don't clash.
      let saved_subs = state.substitutions.clone();
      let saved_constraints = take(&mut state.constraints);
      let ctor_ret = Self::infer_pattern(pattern, &scrut_type, &mut arm_env, state, registry)?;
      let mut theta = HashMap::new();
      let possible = match &ctor_ret {
        Some(ret) => Self::refine_rigid(&scrut_type, ret, &mut theta),
        None => true,
      };
      if !possible {
        // Constructor impossible for this scrutinee type: arm is unreachable.
        state.substitutions = saved_subs;
        state.constraints = saved_constraints;
        continue;
      }
      if let Some(ret) = &ctor_ret {
        state.push_constraint(
          Self::apply_theta(&scrut_type, &theta),
          Self::apply_theta(ret, &theta),
        );
      }
      state.solve_constraints(registry)?;
      for (_, ty) in arm_env.bindings.iter_mut() {
        *ty = Self::apply_theta(&state.apply_subs(ty), &theta);
      }
      let refined_result = Self::apply_theta(&state.apply_subs(&result_type), &theta);
      let body_type = Self::infer(body, &arm_env, state, registry, kind_env)?;
      state.solve_constraints(registry)?;
      let body_type = Self::apply_theta(&state.apply_subs(&body_type), &theta);
      state.substitutions = saved_subs;
      state.constraints = saved_constraints;
      state.push_constraint(body_type, refined_result);
    }
    // Resolve so the scrutinee type is concrete for the exhaustiveness check.
    state.solve_constraints(registry)?;
    Self::check_exhaustive(&scrut_type, arms, registry, state)?;
    Ok(result_type)
  }

  /// Returns the constructor's result type for `Constructor` patterns (so the
  /// caller can refine the scrutinee against it for GADTs), else `None`.
  fn infer_pattern(
    pattern: &Pattern,
    scrut_type: &Type,
    env: &mut TypeEnv,
    state: &mut InferState,
    registry: &TypeRegistry,
  ) -> Result<Option<Type>, String> {
    match pattern {
      Pattern::Wildcard => Ok(None),
      Pattern::Ident(name) => {
        env.insert(name.clone(), scrut_type.clone());
        Ok(None)
      }
      Pattern::Literal(literal) => {
        let lit_type = Self::infer_literal(literal)?;
        state.push_constraint(scrut_type.clone(), lit_type);
        Ok(None)
      }
      Pattern::Constructor(name, args) => {
        let scheme = env
          .get(name)
          .ok_or_else(|| format!("Unknown constructor '{}'", name))?;
        let mut cur = state.instantiate(&scheme);
        for arg in args {
          match cur {
            Type::Arrow(field, rest) => {
              Self::infer_pattern(arg, &field, env, state, registry)?;
              cur = *rest;
            }
            _ => {
              return Err(format!(
                "Constructor '{}' applied to too many patterns",
                name
              ));
            }
          }
        }
        Ok(Some(cur))
      }
    }
  }

  /// Match scrutinee against a constructor return type, collecting refinements
  /// for rigid type variables (GADT local equality). Unification variables are
  /// left to `unify`. Returns false if shapes are incompatible (constructor
  /// impossible for this scrutinee).
  fn refine_rigid(scrut: &Type, target: &Type, theta: &mut HashMap<String, Type>) -> bool {
    match (scrut, target) {
      (Type::TypeVar(v), _) => {
        theta.insert(v.clone(), target.clone());
        true
      }
      (_, Type::TypeVar(v)) => {
        theta.insert(v.clone(), scrut.clone());
        true
      }
      (Type::Var(_), _) | (_, Type::Var(_)) => true,
      (Type::Con(a), Type::Con(b)) => a == b,
      (Type::App(f1, a1), Type::App(f2, a2)) => {
        Self::refine_rigid(f1, f2, theta) && Self::refine_rigid(a1, a2, theta)
      }
      (Type::Arrow(p1, r1), Type::Arrow(p2, r2)) => {
        Self::refine_rigid(p1, p2, theta) && Self::refine_rigid(r1, r2, theta)
      }
      _ => false,
    }
  }

  fn apply_theta(ty: &Type, theta: &HashMap<String, Type>) -> Type {
    match ty {
      Type::TypeVar(v) => theta.get(v).cloned().unwrap_or_else(|| ty.clone()),
      Type::App(f, a) => Type::App(
        Box::new(Self::apply_theta(f, theta)),
        Box::new(Self::apply_theta(a, theta)),
      ),
      Type::Arrow(p, r) => Type::Arrow(
        Box::new(Self::apply_theta(p, theta)),
        Box::new(Self::apply_theta(r, theta)),
      ),
      Type::Forall(v, k, b) => {
        Type::Forall(v.clone(), k.clone(), Box::new(Self::apply_theta(b, theta)))
      }
      Type::TypeAbs { param, kind, body } => Type::TypeAbs {
        param: param.clone(),
        kind: kind.clone(),
        body: Box::new(Self::apply_theta(body, theta)),
      },
      _ => ty.clone(),
    }
  }

  fn check_exhaustive(
    scrut_type: &Type,
    arms: &[(Pattern, Expr)],
    registry: &TypeRegistry,
    state: &mut InferState,
  ) -> Result<(), String> {
    let ty = registry.expand_alias(&state.apply_subs(scrut_type).normalize());
    let rows: Vec<Vec<Pattern>> = arms.iter().map(|(p, _)| vec![p.clone()]).collect();
    if Self::matrix_exhaustive(&[ty.clone()], &rows, registry, state)? {
      Ok(())
    } else {
      Err(format!("Non-exhaustive patterns for type {}", ty))
    }
  }

  /// Maranget-style exhaustiveness: specialize the pattern matrix by the
  /// constructors of the first column's type, recursing on fields and rest.
  fn matrix_exhaustive(
    types: &[Type],
    rows: &[Vec<Pattern>],
    registry: &TypeRegistry,
    state: &mut InferState,
  ) -> Result<bool, String> {
    if types.is_empty() {
      return Ok(!rows.is_empty());
    }
    let first_ty = registry.expand_alias(&state.apply_subs(&types[0]).normalize());
    let rest = &types[1..];
    let default_rows: Vec<Vec<Pattern>> = rows
      .iter()
      .filter(|r| matches!(r[0], Pattern::Wildcard | Pattern::Ident(_)))
      .map(|r| r[1..].to_vec())
      .collect();
    // Algebraic data type: every constructor must be covered; an empty ADT
    // is exhaustively matched by zero arms.
    if let Some(name) = Self::adt_head(&first_ty) {
      if let Some(TypeDecl::Adt {
        params,
        constructors,
      }) = registry.get(&name)
      {
        let instance_args = Self::adt_args(&first_ty);
        for (cname, fields) in constructors {
          // GADT: a constructor whose return type cannot match the scrutinee is
          // impossible here and need not be covered.
          if let Some(ret) = registry.constructor_returns.get(cname) {
            let mut theta = HashMap::new();
            if !Self::refine_rigid(&first_ty, ret, &mut theta) {
              continue;
            }
          }
          let explicit: Vec<Vec<Pattern>> = rows
            .iter()
            .filter_map(|r| match &r[0] {
              Pattern::Constructor(pname, args) if pname == cname => {
                let mut row = args.clone();
                row.extend_from_slice(&r[1..]);
                Some(row)
              }
              _ => None,
            })
            .collect();
          if explicit.is_empty() {
            // Covered only by catch-all rows: they cover this constructor's
            // fields entirely, so only the remaining columns need checking.
            // This is what makes exhaustiveness terminate on recursive types.
            if default_rows.is_empty() {
              return Ok(false);
            }
            if !Self::matrix_exhaustive(rest, &default_rows, registry, state)? {
              return Ok(false);
            }
          } else {
            let field_tys: Vec<Type> = fields
              .iter()
              .map(|f| {
                let mut ft = f.clone();
                for ((pname, _), arg) in params.iter().zip(instance_args.iter()) {
                  ft = ft.subst_type(pname, arg);
                }
                ft
              })
              .collect();
            let mut spec = explicit;
            for dr in &default_rows {
              let mut row = vec![Pattern::Wildcard; fields.len()];
              row.extend_from_slice(dr);
              spec.push(row);
            }
            let mut tys = field_tys;
            tys.extend_from_slice(rest);
            if !Self::matrix_exhaustive(&tys, &spec, registry, state)? {
              return Ok(false);
            }
          }
        }
        return Ok(true);
      }
    }
    if rows.is_empty() {
      return Ok(false);
    }
    // Bool: both literals must be covered.
    if matches!(&first_ty, Type::Con(n) if n == "Bool") {
      for b in [true, false] {
        let mut spec = default_rows.clone();
        for r in rows {
          if matches!(&r[0], Pattern::Literal(Literal::Bool(v)) if *v == b) {
            spec.push(r[1..].to_vec());
          }
        }
        if !Self::matrix_exhaustive(rest, &spec, registry, state)? {
          return Ok(false);
        }
      }
      return Ok(true);
    }
    // Unit: single value.
    if matches!(&first_ty, Type::Con(n) if n == "Unit") {
      let mut spec = default_rows.clone();
      for r in rows {
        if matches!(&r[0], Pattern::Literal(Literal::Unit)) {
          spec.push(r[1..].to_vec());
        }
      }
      return Self::matrix_exhaustive(rest, &spec, registry, state);
    }
    // Infinite or unresolved domain: only catch-all rows cover it.
    Self::matrix_exhaustive(rest, &default_rows, registry, state)
  }

  fn adt_head(ty: &Type) -> Option<String> {
    match ty {
      Type::Con(name) => Some(name.clone()),
      Type::App(f, _) => Self::adt_head(f),
      _ => None,
    }
  }

  fn adt_args(ty: &Type) -> Vec<Type> {
    match ty {
      Type::App(f, a) => {
        let mut args = Self::adt_args(f);
        args.push((**a).clone());
        args
      }
      _ => Vec::new(),
    }
  }

  fn infer_let(
    name: &str,
    annotation: Option<&Type>,
    value: &Expr,
    body: &Expr,
    env: &TypeEnv,
    state: &mut InferState,
    registry: &TypeRegistry,
    kind_env: &KindEnv,
  ) -> Result<Type, String> {
    let outer = take(&mut state.constraints);
    // Implicit recursive let: bind the name monomorphically before inferring the
    // value so the value may refer to itself; generalize afterwards for the body.
    let mut rec_env = TypeEnv::extend(env.clone());
    let mono = state.fresh_var();
    rec_env.insert(name.to_string(), mono.clone());

    let poly_type = if let Some(annotation_type) = annotation {
      registry
        .check_kind(annotation_type, &Kind::Star, kind_env)
        .map_err(|e| format!("In let annotation for '{}': {}", name, e))?;
      let instantiated = state.instantiate(annotation_type);
      let inferred = Self::infer(value, &rec_env, state, registry, kind_env)?;
      state.push_constraint(inferred, instantiated.clone());
      state.push_constraint(mono, instantiated);
      state.solve_constraints(registry)?;
      annotation_type.clone()
    } else {
      let inferred = Self::infer(value, &rec_env, state, registry, kind_env)?;
      state.push_constraint(mono.clone(), inferred);
      state.solve_constraints(registry)?;
      let env_free = state.env_free_unification_vars(env);
      state.generalize(&mono, &env_free)
    };

    state.constraints = outer;
    let mut new_env = TypeEnv::extend(env.clone());
    new_env.insert(name.to_string(), poly_type);
    Self::infer(body, &new_env, state, registry, kind_env)
  }

  // ── Public API ────────────────────────────────────────────────────────────

  pub fn type_of(&self, expr: &Expr) -> Result<Type, String> {
    let mut state = InferState::new();
    let typ = Self::infer(expr, &self.env, &mut state, &self.registry, &KindEnv::new())?;
    state.solve_constraints(&self.registry)?;
    Ok(state.apply_subs(&typ))
  }

  pub fn check(&self, expr: &Expr, expected: &Type) -> Result<(), String> {
    let mut state = InferState::new();
    let actual = Self::infer(expr, &self.env, &mut state, &self.registry, &KindEnv::new())?;
    state.push_constraint(actual, expected.clone());
    state.solve_constraints(&self.registry)
  }
}

impl Default for TypeChecker {
  fn default() -> Self {
    Self::new()
  }
}

// ==============================================================================
// Statement
// ==============================================================================

/// A top-level declaration.
#[derive(Clone, Debug)]
pub enum Statement {
  /// `let name [: annotation] = value`
  ///
  /// The value expression is type-checked in the current environment. The
  /// resulting (possibly generalised) type is added for subsequent statements.
  Let {
    name: String,
    annotation: Option<Type>,
    value: Expr,
  },
  LetIntrinsic {
    name: String,
    annotation: Type,
  },
  /// `type Name (a: *) (f: * → *) … = Ctor₁ T… | Ctor₂ T… | …`
  ///  OR
  /// `type Name (a: *) … : <annotation>`
  ///
  /// * If `annotation` is `Some(typ)`: type alias — `typ` is the RHS type expression.
  ///   No constructors are expected (they are ignored if supplied).
  ///   The alias is stored as a `TypeAbs` chain over `params` in `TypeRegistry`.
  /// * If `annotation` is `None`: normal ADT declaration.
  ///
  /// In both cases `params` carries `(name, kind)` pairs.
  /// Field types in constructors may use `Con("a")` for type parameters —
  /// `resolve_type` is applied automatically.
  Type {
    name: String,
    params: Vec<(String, Kind)>,
    /// RHS of a type alias.  `None` for normal ADT declarations.
    annotation: Option<Type>,
    constructors: Vec<(String, Vec<Type>)>,
  },
  /// Generalized ADT: each constructor carries an explicit return type, e.g.
  /// `NumOp : Expr Int -> Expr Int -> Expr Int`. Matching a constructor refines
  /// the scrutinee type locally in that arm.
  Gadt {
    name: String,
    params: Vec<(String, Kind)>,
    constructors: Vec<(String, Vec<Type>, Type)>,
  },
  Expr(Expr),
}

// ==============================================================================
// Interpreter
// ==============================================================================

/// Processes a sequence of top-level `Statement`s, growing the registry and
/// value environment incrementally.
pub struct Interpreter {
  pub checker: TypeChecker,
}

impl Interpreter {
  pub fn new() -> Self {
    Self {
      checker: TypeChecker::new(),
    }
  }

  pub fn process_stmts(&mut self, stmts: &[Statement]) -> Result<Vec<Type>, String> {
    let mut results = Vec::new();
    let mut let_group: Vec<Statement> = Vec::new();
    let mut type_group: Vec<Statement> = Vec::new();
    for stmt in stmts {
      match stmt {
        Statement::Let { .. } => {
          self.flush_type_group(&mut type_group, &mut results)?;
          let_group.push(stmt.clone());
        }
        Statement::Type { .. } => {
          self.flush_let_group(&mut let_group, &mut results)?;
          type_group.push(stmt.clone());
        }
        other => {
          self.flush_let_group(&mut let_group, &mut results)?;
          self.flush_type_group(&mut type_group, &mut results)?;
          results.push(self.process(other.clone())?);
        }
      }
    }
    self.flush_let_group(&mut let_group, &mut results)?;
    self.flush_type_group(&mut type_group, &mut results)?;
    Ok(results)
  }

  /// Consecutive type declarations form a mutually recursive group: register
  /// all ADT headers first so cross-references resolve during field checking.
  fn flush_type_group(
    &mut self,
    group: &mut Vec<Statement>,
    results: &mut Vec<Type>,
  ) -> Result<(), String> {
    if group.is_empty() {
      return Ok(());
    }
    for stmt in group.iter() {
      if let Statement::Type {
        name,
        params,
        annotation: None,
        ..
      } = stmt
      {
        self.checker.registry.register(
          name.clone(),
          TypeDecl::Adt {
            params: params.clone(),
            constructors: vec![],
          },
        );
      }
    }
    for stmt in group.drain(..) {
      results.push(self.process(stmt)?);
    }
    Ok(())
  }

  /// Consecutive top-level `let`s form a mutually recursive binding group
  /// (Haskell-style, no marker): all names are bound before any value is inferred.
  fn flush_let_group(
    &mut self,
    group: &mut Vec<Statement>,
    results: &mut Vec<Type>,
  ) -> Result<(), String> {
    if group.is_empty() {
      return Ok(());
    }
    let lets: Vec<(String, Option<Type>, Expr)> = group
      .drain(..)
      .map(|s| match s {
        Statement::Let {
          name,
          annotation,
          value,
        } => (name, annotation, value),
        _ => unreachable!(),
      })
      .collect();
    let n = lets.len();
    self.process_let_group(lets)?;
    results.extend(std::iter::repeat(Type::unit()).take(n));
    Ok(())
  }

  pub fn process(&mut self, stmt: Statement) -> Result<Type, String> {
    match stmt {
      Statement::Type {
        name,
        params,
        annotation,
        constructors,
      } => self
        .process_type(name, params, annotation, constructors)
        .map(|_| Type::unit()),
      Statement::Gadt {
        name,
        params,
        constructors,
      } => self
        .process_gadt(name, params, constructors)
        .map(|_| Type::unit()),
      Statement::Let {
        name,
        annotation,
        value,
      } => self
        .process_let(name, annotation, value)
        .map(|_| Type::unit()),
      Statement::LetIntrinsic { name, annotation } => {
        self.checker.env.insert(name, annotation);
        Ok(Type::unit())
      }
      Statement::Expr(expr) => self.type_of(&expr),
    }
  }

  fn process_type(
    &mut self,
    name: String,
    params: Vec<(String, Kind)>,
    annotation: Option<Type>,
    constructors: Vec<(String, Vec<Type>)>,
  ) -> Result<(), String> {
    // Param names must be distinct.
    let mut seen = HashSet::new();
    for (p, _) in &params {
      if !seen.insert(p.clone()) {
        return Err(format!(
          "Duplicate type parameter '{}' in type '{}'",
          p, name
        ));
      }
    }

    // Kind env and bound set shared by both branches.
    let kind_env = params
      .iter()
      .fold(KindEnv::new(), |e, (p, k)| e.extend(p.clone(), k.clone()));
    let bound: HashSet<String> = params.iter().map(|(p, _)| p.clone()).collect();

    if let Some(alias_type) = annotation {
      // ── Type alias branch ─────────────────────────────────────────────
      //
      // Resolve Con → TypeVar for bound names, then wrap body in a TypeAbs
      // chain for each param so the stored type carries full kind info.
      //
      //   type List2 (a: *) = List a
      //   → stored as  Λ(a: *). App(Con("List"), TypeVar("a"))
      //   → kind: * → *
      let resolved = resolve_type(alias_type, &bound);

      // The body (innermost) must have kind *.
      self
        .checker
        .registry
        .check_kind(&resolved, &Kind::Star, &kind_env)
        .map_err(|e| format!("Alias body for '{}': {}", name, e))?;

      // Wrap in TypeAbs for each param (outermost = first param).
      let alias_body = params
        .iter()
        .rfold(resolved, |body, (param, kind)| Type::TypeAbs {
          param: param.clone(),
          kind: kind.clone(),
          body: Box::new(body),
        });

      self
        .checker
        .registry
        .register(name, TypeDecl::Alias(alias_body));
      // No constructors injected for aliases.
    } else {
      // ── ADT branch ────────────────────────────────────────────────────
      // Register the ADT header first so recursive field references (e.g.
      // `List a = Nil | Cons a (List a)`) resolve during field kind-checking.
      self.checker.registry.register(
        name.clone(),
        TypeDecl::Adt {
          params: params.clone(),
          constructors: vec![],
        },
      );
      let resolved_ctors = constructors
        .into_iter()
        .map(|(constructor_name, fields)| {
          let resolved_fields = fields
            .into_iter()
            .map(|field| {
              let resolved = resolve_type(field, &bound);
              self
                .checker
                .registry
                .check_kind(&resolved, &Kind::Star, &kind_env)
                .map_err(|e| {
                  format!(
                    "Constructor '{}' of type '{}': {}",
                    constructor_name, name, e
                  )
                })?;
              Ok(resolved)
            })
            .collect::<Result<Vec<_>, String>>()?;
          Ok((constructor_name, resolved_fields))
        })
        .collect::<Result<Vec<_>, String>>()?;

      self.checker.registry.register(
        name.clone(),
        TypeDecl::Adt {
          params: params.clone(),
          constructors: resolved_ctors.clone(),
        },
      );

      for (constructor_name, fields) in &resolved_ctors {
        let constructor_type =
          TypeRegistry::synthesize_constructor_type(&name, &params, fields, None);
        self
          .checker
          .env
          .insert(constructor_name.clone(), constructor_type);
      }
    }

    Ok(())
  }

  fn process_gadt(
    &mut self,
    name: String,
    params: Vec<(String, Kind)>,
    constructors: Vec<(String, Vec<Type>, Type)>,
  ) -> Result<(), String> {
    let mut seen = HashSet::new();
    for (p, _) in &params {
      if !seen.insert(p.clone()) {
        return Err(format!(
          "Duplicate type parameter '{}' in type '{}'",
          p, name
        ));
      }
    }
    let kind_env = params
      .iter()
      .fold(KindEnv::new(), |e, (p, k)| e.extend(p.clone(), k.clone()));
    let bound: HashSet<String> = params.iter().map(|(p, _)| p.clone()).collect();
    // Register the header first so recursive references resolve.
    self.checker.registry.register(
      name.clone(),
      TypeDecl::Adt {
        params: params.clone(),
        constructors: vec![],
      },
    );
    let resolved_ctors = constructors
      .into_iter()
      .map(|(cname, fields, ret)| {
        let resolved_fields = fields
          .into_iter()
          .map(|f| {
            let r = resolve_type(f, &bound);
            self
              .checker
              .registry
              .check_kind(&r, &Kind::Star, &kind_env)
              .map_err(|e| format!("Constructor '{}' of type '{}': {}", cname, name, e))?;
            Ok(r)
          })
          .collect::<Result<Vec<_>, String>>()?;
        let resolved_ret = resolve_type(ret, &bound);
        self
          .checker
          .registry
          .check_kind(&resolved_ret, &Kind::Star, &kind_env)
          .map_err(|e| {
            format!(
              "Return type of constructor '{}' of type '{}': {}",
              cname, name, e
            )
          })?;
        Ok((cname, resolved_fields, resolved_ret))
      })
      .collect::<Result<Vec<_>, String>>()?;
    // Registry keeps fields for exhaustiveness; refined returns live in the env ctor types.
    self.checker.registry.register(
      name.clone(),
      TypeDecl::Adt {
        params: params.clone(),
        constructors: resolved_ctors
          .iter()
          .map(|(n, f, _)| (n.clone(), f.clone()))
          .collect(),
      },
    );
    for (cname, fields, ret) in &resolved_ctors {
      let ctor_type =
        TypeRegistry::synthesize_constructor_type(&name, &params, fields, Some(ret.clone()));
      self.checker.env.insert(cname.clone(), ctor_type);
      self
        .checker
        .registry
        .constructor_returns
        .insert(cname.clone(), ret.clone());
    }
    Ok(())
  }

  fn process_let(
    &mut self,
    name: String,
    annotation: Option<Type>,
    value: Expr,
  ) -> Result<(), String> {
    // Resolve and kind-check annotation if provided.
    let annotation: Option<Type> = annotation
      .map(|typ| -> Result<Type, String> {
        let resolved = resolve_type(typ, &HashSet::new());
        self
          .checker
          .registry
          .check_kind(&resolved, &Kind::Star, &KindEnv::new())
          .map_err(|e| format!("Annotation for '{}': {}", name, e))?;
        Ok(resolved)
      })
      .transpose()?;

    let mut state = InferState::new();
    let outer = take(&mut state.constraints);
    // Implicit recursive let (see TypeChecker::infer_let).
    let mut rec_env = TypeEnv::extend(self.checker.env.clone());
    let mono = state.fresh_var();
    rec_env.insert(name.clone(), mono.clone());

    let poly_type = if let Some(ref annotation_type) = annotation {
      let instantiated = state.instantiate(annotation_type);
      let inferred = TypeChecker::infer(
        &value,
        &rec_env,
        &mut state,
        &self.checker.registry,
        &KindEnv::new(),
      )?;
      state.push_constraint(inferred, instantiated.clone());
      state.push_constraint(mono, instantiated);
      state.solve_constraints(&self.checker.registry)?;
      annotation_type.clone()
    } else {
      let inferred = TypeChecker::infer(
        &value,
        &rec_env,
        &mut state,
        &self.checker.registry,
        &KindEnv::new(),
      )?;
      state.push_constraint(mono.clone(), inferred);
      state.solve_constraints(&self.checker.registry)?;
      let env_free = state.env_free_unification_vars(&self.checker.env);
      state.generalize(&mono, &env_free)
    };

    state.constraints = outer;
    self.checker.env.insert(name, poly_type);
    Ok(())
  }

  /// Check a mutually recursive binding group: bind every name monomorphically
  /// first, infer all values against that shared environment, then generalize.
  fn process_let_group(&mut self, lets: Vec<(String, Option<Type>, Expr)>) -> Result<(), String> {
    let mut resolved = Vec::with_capacity(lets.len());
    for (name, annotation, value) in lets {
      let annotation = match annotation {
        Some(t) => {
          let r = resolve_type(t, &HashSet::new());
          self
            .checker
            .registry
            .check_kind(&r, &Kind::Star, &KindEnv::new())
            .map_err(|e| format!("Annotation for '{}': {}", name, e))?;
          Some(r)
        }
        None => None,
      };
      resolved.push((name, annotation, value));
    }
    let mut state = InferState::new();
    let mut rec_env = TypeEnv::extend(self.checker.env.clone());
    let monos: Vec<Type> = resolved
      .iter()
      .map(|(name, _, _)| {
        let m = state.fresh_var();
        rec_env.insert(name.clone(), m.clone());
        m
      })
      .collect();
    for ((_, annotation, value), mono) in resolved.iter().zip(monos.iter()) {
      let inferred = TypeChecker::infer(
        value,
        &rec_env,
        &mut state,
        &self.checker.registry,
        &KindEnv::new(),
      )?;
      match annotation {
        Some(a) => {
          let inst = state.instantiate(a);
          state.push_constraint(inferred, inst.clone());
          state.push_constraint(mono.clone(), inst);
        }
        None => state.push_constraint(mono.clone(), inferred),
      }
    }
    state.solve_constraints(&self.checker.registry)?;
    let env_free = state.env_free_unification_vars(&self.checker.env);
    for ((name, annotation, _), mono) in resolved.iter().zip(monos.iter()) {
      let poly = match annotation {
        Some(a) => a.clone(),
        None => state.generalize(mono, &env_free),
      };
      self.checker.env.insert(name.clone(), poly);
    }
    Ok(())
  }

  // ── Query helpers ─────────────────────────────────────────────────────────

  pub fn type_of(&self, expr: &Expr) -> Result<Type, String> {
    self.checker.type_of(expr)
  }

  pub fn kind_of(&self, typ: &Type) -> Result<Kind, String> {
    self.checker.kind_of(typ)
  }

  pub fn type_of_name(&self, name: &str) -> Option<Type> {
    self.checker.env.get(name)
  }
}

impl Default for Interpreter {
  fn default() -> Self {
    Self::new()
  }
}

// ==============================================================================
// Tests — λ2 suite (all should pass unchanged)
// ==============================================================================

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_literal_types() {
    let c = TypeChecker::new();
    assert_eq!(
      c.type_of(&Expr::Literal(Literal::Int(42))).unwrap(),
      Type::int()
    );
    assert_eq!(
      c.type_of(&Expr::Literal(Literal::Bool(true))).unwrap(),
      Type::bool()
    );
    assert_eq!(
      c.type_of(&Expr::Literal(Literal::Unit)).unwrap(),
      Type::unit()
    );
  }

  #[test]
  fn test_identity_function() {
    let c = TypeChecker::new();
    let id = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".to_string(), None)],
      body: Box::new(Expr::Ident("x".to_string())),
      return_type: None,
    };
    if let Type::Arrow(l, r) = c.type_of(&id).unwrap() {
      assert_eq!(l, r);
    } else {
      panic!("Expected arrow type");
    }
  }

  #[test]
  fn test_annotated_identity() {
    let c = TypeChecker::new();
    let id = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".to_string(), Some(Type::int()))],
      body: Box::new(Expr::Ident("x".to_string())),
      return_type: Some(Type::int()),
    };
    assert_eq!(
      c.type_of(&id).unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
  }

  #[test]
  fn test_function_application() {
    let c = TypeChecker::new();
    let app = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".to_string(), Some(Type::int()))],
        body: Box::new(Expr::Ident("x".to_string())),
        return_type: Some(Type::int()),
      }),
      params: vec![Expr::Literal(Literal::Int(42))],
    };
    assert_eq!(c.type_of(&app).unwrap(), Type::int());
  }

  #[test]
  fn test_conditional() {
    let c = TypeChecker::new();
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Bool(true))),
      arms: vec![
        (
          Pattern::Literal(Literal::Bool(true)),
          Expr::Literal(Literal::Int(1)),
        ),
        (
          Pattern::Literal(Literal::Bool(false)),
          Expr::Literal(Literal::Int(2)),
        ),
      ],
    };
    assert_eq!(c.type_of(&e).unwrap(), Type::int());
  }

  #[test]
  fn test_type_checking() {
    let c = TypeChecker::new();
    let e = Expr::Literal(Literal::Int(42));
    assert!(c.check(&e, &Type::int()).is_ok());
    assert!(c.check(&e, &Type::bool()).is_err());
  }

  #[test]
  fn test_type_mismatch() {
    let c = TypeChecker::new();
    let e = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".to_string(), Some(Type::int()))],
        body: Box::new(Expr::Ident("x".to_string())),
        return_type: None,
      }),
      params: vec![Expr::Literal(Literal::Bool(true))],
    };
    assert!(c.type_of(&e).is_err());
  }

  #[test]
  fn test_unbound_variable() {
    let c = TypeChecker::new();
    assert!(c.type_of(&Expr::Ident("nope".to_string())).is_err());
  }

  #[test]
  fn test_branch_mismatch() {
    let c = TypeChecker::new();
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Bool(true))),
      arms: vec![
        (
          Pattern::Literal(Literal::Bool(true)),
          Expr::Literal(Literal::Int(1)),
        ),
        (
          Pattern::Literal(Literal::Bool(false)),
          Expr::Literal(Literal::Bool(false)),
        ),
      ],
    };
    assert!(c.type_of(&e).is_err());
  }

  #[test]
  fn test_occurs_check() {
    let c = TypeChecker::new();
    let omega = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".to_string(), None)],
      body: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("x".to_string())),
        params: vec![Expr::Ident("x".to_string())],
      }),
      return_type: None,
    };
    assert!(c.type_of(&omega).is_err());
  }

  #[test]
  fn test_nested_lambdas() {
    let c = TypeChecker::new();
    // K combinator: λa. λb. a
    let k = Expr::Lambda {
      type_params: vec![],
      params: vec![("a".to_string(), None)],
      body: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("b".to_string(), None)],
        body: Box::new(Expr::Ident("a".to_string())),
        return_type: None,
      }),
      return_type: None,
    };
    let typ = c.type_of(&k).unwrap();
    if let Type::Arrow(_, ret) = typ {
      assert!(matches!(*ret, Type::Arrow(_, _)));
    } else {
      panic!("Expected α → β → α");
    }
  }
}

// ==============================================================================
// Tests — System F (λ2) features
// ==============================================================================

#[cfg(test)]
mod system_f_tests {
  use super::*;

  fn poly_id() -> Expr {
    Expr::Lambda {
      type_params: vec!["α".to_string()],
      params: vec![("x".to_string(), Some(Type::type_var("α")))],
      body: Box::new(Expr::Ident("x".to_string())),
      return_type: None,
    }
  }
  #[test]
  fn test_ty_lam_produces_forall() {
    let c = TypeChecker::new();
    let typ = c.type_of(&poly_id()).unwrap();
    assert_eq!(
      typ,
      Type::Forall(
        "α".to_string(),
        Kind::Star,
        Box::new(Type::Arrow(
          Box::new(Type::TypeVar("α".to_string())),
          Box::new(Type::TypeVar("α".to_string())),
        ))
      )
    );
  }
  #[test]
  fn test_ty_app_int() {
    let c = TypeChecker::new();
    let e = Expr::Call {
      callee: Box::new(poly_id()),
      type_args: vec![Type::int()],
      params: vec![],
    };
    assert_eq!(
      c.type_of(&e).unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
  }
  #[test]
  fn test_ty_app_on_monotype_fails() {
    let c = TypeChecker::new();
    let e = Expr::Call {
      callee: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".to_string(), Some(Type::int()))],
        body: Box::new(Expr::Ident("x".to_string())),
        return_type: None,
      }),
      type_args: vec![Type::int()],
      params: vec![],
    };
    assert!(c.type_of(&e).is_err());
  }
  #[test]
  fn test_forall_alpha_equivalent() {
    let c = TypeChecker::new();
    let expected = Type::Forall(
      "β".to_string(),
      Kind::Star,
      Box::new(Type::Arrow(
        Box::new(Type::TypeVar("β".to_string())),
        Box::new(Type::TypeVar("β".to_string())),
      )),
    );
    assert!(c.check(&poly_id(), &expected).is_ok());
  }

  #[test]
  fn test_let_polymorphic_two_types() {
    let c = TypeChecker::new();
    // let id = λx. x in if id true then id 1 else id 2
    let e = Expr::Let {
      name: "id".to_string(),
      annotation: None,
      value: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".to_string(), None)],
        body: Box::new(Expr::Ident("x".to_string())),
        return_type: None,
      }),
      body: Box::new(Expr::Case {
        scrutinee: Box::new(Expr::Call {
          type_args: vec![],
          callee: Box::new(Expr::Ident("id".to_string())),
          params: vec![Expr::Literal(Literal::Bool(true))],
        }),
        arms: vec![
          (
            Pattern::Literal(Literal::Bool(true)),
            Expr::Call {
              type_args: vec![],
              callee: Box::new(Expr::Ident("id".to_string())),
              params: vec![Expr::Literal(Literal::Int(1))],
            },
          ),
          (
            Pattern::Literal(Literal::Bool(false)),
            Expr::Call {
              type_args: vec![],
              callee: Box::new(Expr::Ident("id".to_string())),
              params: vec![Expr::Literal(Literal::Int(2))],
            },
          ),
        ],
      }),
    };
    assert_eq!(c.type_of(&e).unwrap(), Type::int());
  }

  #[test]
  fn test_let_annotated() {
    let c = TypeChecker::new();
    // let id : ∀a. a → a = λx. x in id 99
    let e = Expr::Let {
      name: "id".to_string(),
      annotation: Some(Type::forall(
        "a",
        Type::arrow(Type::type_var("a"), Type::type_var("a")),
      )),
      value: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".to_string(), None)],
        body: Box::new(Expr::Ident("x".to_string())),
        return_type: None,
      }),
      body: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("id".to_string())),
        params: vec![Expr::Literal(Literal::Int(99))],
      }),
    };
    assert_eq!(c.type_of(&e).unwrap(), Type::int());
  }

  #[test]
  fn test_let_self_application_with_polymorphism() {
    let c = TypeChecker::new();
    // let id = λx. x in id id — requires let-polymorphism
    let e = Expr::Let {
      name: "id".to_string(),
      annotation: None,
      value: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".to_string(), None)],
        body: Box::new(Expr::Ident("x".to_string())),
        return_type: None,
      }),
      body: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("id".to_string())),
        params: vec![Expr::Ident("id".to_string())],
      }),
    };
    assert!(c.type_of(&e).is_ok());
  }
}

// ==============================================================================
// Tests — Kind system
// ==============================================================================

#[cfg(test)]
mod kind_tests {
  use super::*;

  fn registry() -> TypeRegistry {
    TypeRegistry::new()
  }
  fn kind_env() -> KindEnv {
    KindEnv::new()
  }

  #[test]
  fn test_primitive_kinds() {
    let r = registry();
    assert_eq!(r.kind_of(&Type::int(), &kind_env()).unwrap(), Kind::Star);
    assert_eq!(r.kind_of(&Type::bool(), &kind_env()).unwrap(), Kind::Star);
    assert_eq!(r.kind_of(&Type::string(), &kind_env()).unwrap(), Kind::Star);
  }

  #[test]
  fn test_arrow_kind() {
    let r = registry();
    let typ = Type::arrow(Type::int(), Type::bool());
    assert_eq!(r.kind_of(&typ, &kind_env()).unwrap(), Kind::Star);
  }

  #[test]
  fn test_forall_kind_is_star() {
    let r = registry();
    let typ = Type::forall("a", Type::arrow(Type::type_var("a"), Type::type_var("a")));
    assert_eq!(r.kind_of(&typ, &kind_env()).unwrap(), Kind::Star);
  }

  #[test]
  fn test_adt_kind_unary() {
    let mut r = registry();
    r.register(
      "Maybe".to_string(),
      TypeDecl::Adt {
        params: vec![("a".to_string(), Kind::Star)],
        constructors: vec![
          ("Nothing".to_string(), vec![]),
          ("Just".to_string(), vec![Type::type_var("a")]),
        ],
      },
    );
    // Maybe alone: * → *
    assert_eq!(
      r.kind_of(&Type::Con("Maybe".to_string()), &kind_env())
        .unwrap(),
      Kind::arrow(Kind::Star, Kind::Star)
    );
    // Maybe Int: *
    let applied = Type::App(
      Box::new(Type::Con("Maybe".to_string())),
      Box::new(Type::int()),
    );
    assert_eq!(r.kind_of(&applied, &kind_env()).unwrap(), Kind::Star);
  }

  #[test]
  fn test_adt_kind_binary() {
    let mut r = registry();
    r.register(
      "Either".to_string(),
      TypeDecl::Adt {
        params: vec![("a".to_string(), Kind::Star), ("b".to_string(), Kind::Star)],
        constructors: vec![
          ("Left".to_string(), vec![Type::type_var("a")]),
          ("Right".to_string(), vec![Type::type_var("b")]),
        ],
      },
    );
    // Either: * → * → *
    assert_eq!(
      r.kind_of(&Type::Con("Either".to_string()), &kind_env())
        .unwrap(),
      Kind::arrow(Kind::Star, Kind::arrow(Kind::Star, Kind::Star))
    );
  }

  #[test]
  fn test_ty_abs_kind() {
    let r = registry();
    // Λ(a: *). Maybe a  — but we need Maybe registered, so use a raw TypeAbs:
    // Λ(a: *). a → a   has kind  * → *
    let typ = Type::type_abs(
      "a",
      Kind::Star,
      Type::arrow(Type::type_var("a"), Type::type_var("a")),
    );
    assert_eq!(
      r.kind_of(&typ, &kind_env()).unwrap(),
      Kind::arrow(Kind::Star, Kind::Star)
    );
  }

  #[test]
  fn test_ty_abs_applied_reduces_kind() {
    let r = registry();
    // (Λ(a: *). a → a) Int  normalises to  Int → Int  which has kind *
    let typ = Type::App(
      Box::new(Type::type_abs(
        "a",
        Kind::Star,
        Type::arrow(Type::type_var("a"), Type::type_var("a")),
      )),
      Box::new(Type::int()),
    );
    assert_eq!(r.kind_of(&typ, &kind_env()).unwrap(), Kind::Star);
  }

  #[test]
  fn test_wrong_kind_app_fails() {
    let r = registry();
    // Int Int — Int has kind *, not * → *, so application is ill-kinded
    let typ = Type::App(Box::new(Type::int()), Box::new(Type::int()));
    assert!(r.kind_of(&typ, &kind_env()).is_err());
  }

  #[test]
  fn test_unknown_type_con_fails() {
    let r = registry();
    assert!(
      r.kind_of(&Type::Con("Banana".to_string()), &kind_env())
        .is_err()
    );
  }

  #[test]
  fn test_kind_mismatch_in_annotation_fails() {
    let mut r = registry();
    r.register(
      "Maybe".to_string(),
      TypeDecl::Adt {
        params: vec![("a".to_string(), Kind::Star)],
        constructors: vec![],
      },
    );
    // Maybe alone (kind * → *) cannot annotate a lambda parameter (needs kind *)
    let typ = Type::Con("Maybe".to_string());
    assert!(r.check_kind(&typ, &Kind::Star, &kind_env()).is_err());
  }
}

// ==============================================================================
// Tests — Type normalization
// ==============================================================================

#[cfg(test)]
mod normalize_tests {
  use super::*;

  #[test]
  fn test_ty_abs_beta_reduces() {
    // (Λa. a → a) Int  →  Int → Int
    let typ = Type::App(
      Box::new(Type::type_abs(
        "a",
        Kind::Star,
        Type::arrow(Type::type_var("a"), Type::type_var("a")),
      )),
      Box::new(Type::int()),
    );
    assert_eq!(typ.normalize(), Type::arrow(Type::int(), Type::int()));
  }

  #[test]
  fn test_nested_reduction() {
    // (Λa. Λb. a) Int Bool  →  Int
    let typ = Type::App(
      Box::new(Type::App(
        Box::new(Type::type_abs(
          "a",
          Kind::Star,
          Type::type_abs("b", Kind::Star, Type::type_var("a")),
        )),
        Box::new(Type::int()),
      )),
      Box::new(Type::bool()),
    );
    assert_eq!(typ.normalize(), Type::int());
  }

  #[test]
  fn test_normalize_under_arrow() {
    // ((Λa. a) Int) → Bool  →  Int → Bool
    let typ = Type::Arrow(
      Box::new(Type::App(
        Box::new(Type::type_abs("a", Kind::Star, Type::type_var("a"))),
        Box::new(Type::int()),
      )),
      Box::new(Type::bool()),
    );
    assert_eq!(typ.normalize(), Type::arrow(Type::int(), Type::bool()));
  }

  #[test]
  fn test_normalize_idempotent() {
    // Already-normal type stays the same.
    let typ = Type::arrow(Type::int(), Type::bool());
    assert_eq!(typ.clone().normalize(), typ);
  }

  #[test]
  fn test_unify_normalizes_before_comparing() {
    // Two types that are beta-equivalent should unify.
    // (Λa. a) Int  ~  Int
    let mut state = InferState::new();
    let lhs = Type::App(
      Box::new(Type::type_abs("a", Kind::Star, Type::type_var("a"))),
      Box::new(Type::int()),
    );
    assert!(
      state
        .unify(&lhs, &Type::int(), &TypeRegistry::new())
        .is_ok()
    );
  }
}

// ==============================================================================
// Tests — Statement / Interpreter
// ==============================================================================

#[cfg(test)]
mod statement_tests {
  use super::*;

  // ── Statement::Type ───────────────────────────────────────────────────────

  #[test]
  fn test_register_maybe() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Maybe".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![
          ("Nothing".to_string(), vec![]),
          ("Just".to_string(), vec![Type::Con("a".to_string())]),
        ],
      })
      .unwrap();

    assert!(interpreter.checker.registry.get("Maybe").is_some());

    // Kind of Maybe: * → *
    assert_eq!(
      interpreter
        .kind_of(&Type::Con("Maybe".to_string()))
        .unwrap(),
      Kind::arrow(Kind::Star, Kind::Star)
    );

    // Nothing : ∀(a:*). Maybe a
    let nothing_type = interpreter.type_of_name("Nothing").unwrap();
    let expected_nothing = Type::Forall(
      "a".to_string(),
      Kind::Star,
      Box::new(Type::App(
        Box::new(Type::Con("Maybe".to_string())),
        Box::new(Type::TypeVar("a".to_string())),
      )),
    );
    assert_eq!(nothing_type, expected_nothing);

    // Just : ∀(a:*). a → Maybe a
    let just_type = interpreter.type_of_name("Just").unwrap();
    let expected_just = Type::Forall(
      "a".to_string(),
      Kind::Star,
      Box::new(Type::Arrow(
        Box::new(Type::TypeVar("a".to_string())),
        Box::new(Type::App(
          Box::new(Type::Con("Maybe".to_string())),
          Box::new(Type::TypeVar("a".to_string())),
        )),
      )),
    );
    assert_eq!(just_type, expected_just);
  }

  #[test]
  fn test_register_either() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Either".to_string(),
        params: vec![("a".to_string(), Kind::Star), ("b".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![
          ("Left".to_string(), vec![Type::Con("a".to_string())]),
          ("Right".to_string(), vec![Type::Con("b".to_string())]),
        ],
      })
      .unwrap();

    // Either : * → * → *
    assert_eq!(
      interpreter
        .kind_of(&Type::Con("Either".to_string()))
        .unwrap(),
      Kind::arrow(Kind::Star, Kind::arrow(Kind::Star, Kind::Star))
    );

    // Left : ∀(a:*). ∀(b:*). a → Either a b
    let left_type = interpreter.type_of_name("Left").unwrap();
    let expected = Type::Forall(
      "a".to_string(),
      Kind::Star,
      Box::new(Type::Forall(
        "b".to_string(),
        Kind::Star,
        Box::new(Type::Arrow(
          Box::new(Type::TypeVar("a".to_string())),
          Box::new(Type::App(
            Box::new(Type::App(
              Box::new(Type::Con("Either".to_string())),
              Box::new(Type::TypeVar("a".to_string())),
            )),
            Box::new(Type::TypeVar("b".to_string())),
          )),
        )),
      )),
    );
    assert_eq!(left_type, expected);
  }

  #[test]
  fn test_invalid_field_type_fails() {
    let mut interpreter = Interpreter::new();
    let result = interpreter.process(Statement::Type {
      name: "Bad".to_string(),
      params: vec![],
      annotation: None,
      constructors: vec![("MkBad".to_string(), vec![Type::Con("Banana".to_string())])],
    });
    assert!(result.is_err());
  }

  #[test]
  fn test_duplicate_param_fails() {
    let mut interpreter = Interpreter::new();
    let result = interpreter.process(Statement::Type {
      name: "Bad".to_string(),
      params: vec![("a".to_string(), Kind::Star), ("a".to_string(), Kind::Star)],
      annotation: None,
      constructors: vec![],
    });
    assert!(result.is_err());
  }

  // ── Statement::Let ────────────────────────────────────────────────────────

  #[test]
  fn test_let_statement_simple() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Let {
        name: "answer".to_string(),
        annotation: None,
        value: Expr::Literal(Literal::Int(42)),
      })
      .unwrap();

    // answer should have type Int.
    assert_eq!(interpreter.type_of_name("answer").unwrap(), Type::int());
  }

  #[test]
  fn test_let_statement_polymorphic() {
    let mut interpreter = Interpreter::new();
    // let id = λx. x  — should be generalised to ∀a. a → a
    interpreter
      .process(Statement::Let {
        name: "id".to_string(),
        annotation: None,
        value: Expr::Lambda {
          type_params: vec![],
          params: vec![("x".to_string(), None)],
          body: Box::new(Expr::Ident("x".to_string())),
          return_type: None,
        },
      })
      .unwrap();

    let id_type = interpreter.type_of_name("id").unwrap();
    // Should be a Forall.
    assert!(
      matches!(id_type, Type::Forall(_, _, _)),
      "Expected ∀α. α → α, got {:?}",
      id_type
    );

    // Using id at two different types in a subsequent expression.
    let expr = Expr::Case {
      scrutinee: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("id".to_string())),
        params: vec![Expr::Literal(Literal::Bool(true))],
      }),
      arms: vec![
        (
          Pattern::Literal(Literal::Bool(true)),
          Expr::Call {
            type_args: vec![],
            callee: Box::new(Expr::Ident("id".to_string())),
            params: vec![Expr::Literal(Literal::Int(1))],
          },
        ),
        (
          Pattern::Literal(Literal::Bool(false)),
          Expr::Literal(Literal::Int(0)),
        ),
      ],
    };
    assert_eq!(interpreter.type_of(&expr).unwrap(), Type::int());
  }

  #[test]
  fn test_let_statement_with_annotation() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Let {
        name: "id".to_string(),
        annotation: Some(Type::forall(
          "a",
          Type::arrow(Type::type_var("a"), Type::type_var("a")),
        )),
        value: Expr::Lambda {
          type_params: vec![],
          params: vec![("x".to_string(), None)],
          body: Box::new(Expr::Ident("x".to_string())),
          return_type: None,
        },
      })
      .unwrap();

    // Applying id to an Int should give Int.
    let expr = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("id".to_string())),
      params: vec![Expr::Literal(Literal::Int(7))],
    };
    assert_eq!(interpreter.type_of(&expr).unwrap(), Type::int());
  }

  #[test]
  fn test_let_statement_annotation_mismatch_fails() {
    let mut interpreter = Interpreter::new();
    let result = interpreter.process(Statement::Let {
      name: "x".to_string(),
      annotation: Some(Type::int()),
      value: Expr::Literal(Literal::Bool(true)), // Bool ≠ Int
    });
    assert!(result.is_err());
  }

  // ── Interaction between statements ────────────────────────────────────────

  #[test]
  fn test_constructor_used_in_expression() {
    let mut interpreter = Interpreter::new();

    // Register Maybe.
    interpreter
      .process(Statement::Type {
        name: "Maybe".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![
          ("Nothing".to_string(), vec![]),
          ("Just".to_string(), vec![Type::Con("a".to_string())]),
        ],
      })
      .unwrap();

    // Just 42  should give  Maybe Int
    let expr = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("Just".to_string())),
      params: vec![Expr::Literal(Literal::Int(42))],
    };
    let typ = interpreter.type_of(&expr).unwrap();
    let expected = Type::App(
      Box::new(Type::Con("Maybe".to_string())),
      Box::new(Type::int()),
    );
    assert_eq!(typ, expected);
  }

  #[test]
  fn test_multiple_statements_in_sequence() {
    let mut interpreter = Interpreter::new();

    interpreter
      .process(Statement::Let {
        name: "forty_two".to_string(),
        annotation: None,
        value: Expr::Literal(Literal::Int(42)),
      })
      .unwrap();

    interpreter
      .process(Statement::Let {
        name: "is_answer".to_string(),
        annotation: None,
        // Use forty_two — it should be in scope.
        value: Expr::Annotation {
          expr: Box::new(Expr::Ident("forty_two".to_string())),
          ascribed_type: Type::int(),
        },
      })
      .unwrap();

    assert_eq!(interpreter.type_of_name("is_answer").unwrap(), Type::int());
  }
}

// ==============================================================================
// Tests — resolve_type
// ==============================================================================

#[cfg(test)]
mod resolve_tests {
  use super::*;

  #[test]
  fn test_resolve_forall_body() {
    // ∀(a:*). a → Int  — the parser emits Con("a") for the bound variable.
    let typ = Type::Forall(
      "a".to_string(),
      Kind::Star,
      Box::new(Type::Arrow(
        Box::new(Type::Con("a".to_string())),
        Box::new(Type::Con("Int".to_string())),
      )),
    );
    let resolved = resolve_type(typ, &HashSet::new());
    assert_eq!(
      resolved,
      Type::Forall(
        "a".to_string(),
        Kind::Star,
        Box::new(Type::Arrow(
          Box::new(Type::TypeVar("a".to_string())),
          Box::new(Type::Con("Int".to_string())),
        )),
      )
    );
  }

  #[test]
  fn test_resolve_does_not_affect_outer_con() {
    let typ = Type::Con("Int".to_string());
    assert_eq!(resolve_type(typ.clone(), &HashSet::new()), typ);
  }

  #[test]
  fn test_resolve_shadowing() {
    // ∀(a:*). (∀(a:*). a) → a
    let typ = Type::Forall(
      "a".to_string(),
      Kind::Star,
      Box::new(Type::Arrow(
        Box::new(Type::Forall(
          "a".to_string(),
          Kind::Star,
          Box::new(Type::Con("a".to_string())),
        )),
        Box::new(Type::Con("a".to_string())),
      )),
    );
    let resolved = resolve_type(typ, &HashSet::new());
    if let Type::Forall(_, _, outer_body) = resolved {
      if let Type::Arrow(inner_forall, outer_a) = *outer_body {
        assert_eq!(*outer_a, Type::TypeVar("a".to_string()));
        if let Type::Forall(_, _, inner_body) = *inner_forall {
          assert_eq!(*inner_body, Type::TypeVar("a".to_string()));
        } else {
          panic!("Expected inner Forall");
        }
      } else {
        panic!("Expected Arrow");
      }
    } else {
      panic!("Expected outer Forall");
    }
  }

  #[test]
  fn test_resolve_with_explicit_bound_set() {
    // Simulates a parser that collected explicit ∀[a, b] params before body.
    // Bug fix: Type::Arrow takes Box<Type> — use smart constructor.
    let body = Type::arrow(
      Type::Con("a".to_string()).app(Type::Con("b".to_string())),
      Type::Con("Int".to_string()),
    );
    let bound: HashSet<String> = vec!["a".to_string(), "b".to_string()].into_iter().collect();
    let resolved = resolve_type(body, &bound);
    if let Type::Arrow(app, _) = resolved {
      if let Type::App(f, a) = *app {
        assert_eq!(*f, Type::TypeVar("a".to_string()));
        assert_eq!(*a, Type::TypeVar("b".to_string()));
      } else {
        panic!("Expected App");
      }
    } else {
      panic!("Expected Arrow");
    }
  }
}

// ==============================================================================
// Tests — System Fω proper (higher-kinded params, kinded forall)
// ==============================================================================

#[cfg(test)]
mod omega_tests {
  use super::*;

  #[test]
  fn test_hkt_adt_functor_shape() {
    // type App (f: * → *) (a: *) = MkApp(f a)
    // kind of App: (* → *) → * → *
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "App".to_string(),
        params: vec![
          ("f".to_string(), Kind::arrow(Kind::Star, Kind::Star)),
          ("a".to_string(), Kind::Star),
        ],
        annotation: None,
        constructors: vec![(
          "MkApp".to_string(),
          vec![Type::App(
            Box::new(Type::Con("f".to_string())),
            Box::new(Type::Con("a".to_string())),
          )],
        )],
      })
      .unwrap();

    // App : (* → *) → * → *
    let expected_kind = Kind::arrow(
      Kind::arrow(Kind::Star, Kind::Star),
      Kind::arrow(Kind::Star, Kind::Star),
    );
    assert_eq!(
      interpreter.kind_of(&Type::Con("App".to_string())).unwrap(),
      expected_kind
    );

    // MkApp : ∀(f: * → *). ∀(a: *). f a → App f a
    let mk_app_type = interpreter.type_of_name("MkApp").unwrap();
    let expected = Type::Forall(
      "f".to_string(),
      Kind::arrow(Kind::Star, Kind::Star),
      Box::new(Type::Forall(
        "a".to_string(),
        Kind::Star,
        Box::new(Type::Arrow(
          Box::new(Type::App(
            Box::new(Type::TypeVar("f".to_string())),
            Box::new(Type::TypeVar("a".to_string())),
          )),
          Box::new(Type::App(
            Box::new(Type::App(
              Box::new(Type::Con("App".to_string())),
              Box::new(Type::TypeVar("f".to_string())),
            )),
            Box::new(Type::TypeVar("a".to_string())),
          )),
        )),
      )),
    );
    assert_eq!(mk_app_type, expected);
  }

  #[test]
  fn test_hkt_field_wrong_kind_fails() {
    // type Bad (a: * → *) = MkBad(a)  — field `a` alone: kind * → *, not *
    let mut interpreter = Interpreter::new();
    let result = interpreter.process(Statement::Type {
      name: "Bad".to_string(),
      params: vec![("a".to_string(), Kind::arrow(Kind::Star, Kind::Star))],
      annotation: None,
      constructors: vec![("MkBad".to_string(), vec![Type::Con("a".to_string())])],
    });
    assert!(result.is_err());
  }

  #[test]
  fn test_kinded_forall_kind_checks() {
    // ∀(f: * → *). f Int → f Bool  — well-kinded, result is *
    let registry = TypeRegistry::new();
    let typ = Type::Forall(
      "f".to_string(),
      Kind::arrow(Kind::Star, Kind::Star),
      Box::new(Type::Arrow(
        Box::new(Type::App(
          Box::new(Type::TypeVar("f".to_string())),
          Box::new(Type::int()),
        )),
        Box::new(Type::App(
          Box::new(Type::TypeVar("f".to_string())),
          Box::new(Type::bool()),
        )),
      )),
    );
    assert_eq!(registry.kind_of(&typ, &KindEnv::new()).unwrap(), Kind::Star);
  }

  #[test]
  fn test_kinded_forall_body_ill_kinded_fails() {
    // ∀(f: * → *). f  — body has kind * → *, not *
    let registry = TypeRegistry::new();
    let typ = Type::Forall(
      "f".to_string(),
      Kind::arrow(Kind::Star, Kind::Star),
      Box::new(Type::TypeVar("f".to_string())),
    );
    assert!(
      registry
        .check_kind(&typ, &Kind::Star, &KindEnv::new())
        .is_err()
    );
  }

  #[test]
  fn test_forall_kind_mismatch_unification_fails() {
    // ∀(f: * → *). f Int  vs  ∀(a: *). a → Int  — binder kinds differ
    let mut state = InferState::new();
    let t1 = Type::Forall(
      "f".to_string(),
      Kind::arrow(Kind::Star, Kind::Star),
      Box::new(Type::App(
        Box::new(Type::TypeVar("f".to_string())),
        Box::new(Type::int()),
      )),
    );
    let t2 = Type::Forall(
      "a".to_string(),
      Kind::Star,
      Box::new(Type::Arrow(
        Box::new(Type::TypeVar("a".to_string())),
        Box::new(Type::int()),
      )),
    );
    assert!(state.unify(&t1, &t2, &TypeRegistry::new()).is_err());
  }

  #[test]
  fn test_ty_abs_higher_kind_normalizes() {
    // (Λ(f: * → *). f Int) Maybe  →  Maybe Int
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Maybe".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![],
      })
      .unwrap();

    let typ = Type::App(
      Box::new(Type::type_abs(
        "f",
        Kind::arrow(Kind::Star, Kind::Star),
        Type::App(
          Box::new(Type::TypeVar("f".to_string())),
          Box::new(Type::int()),
        ),
      )),
      Box::new(Type::Con("Maybe".to_string())),
    );
    let normed = typ.normalize();
    assert_eq!(
      normed,
      Type::App(
        Box::new(Type::Con("Maybe".to_string())),
        Box::new(Type::int()),
      )
    );
    assert_eq!(interpreter.kind_of(&normed).unwrap(), Kind::Star);
  }

  #[test]
  fn test_kinded_forall_annotation_kind_checks_as_star() {
    // ∀(f: * → *). ∀(a: *). ∀(b: *). (a → b) → f a → f b
    let interpreter = Interpreter::new();
    let fmap_type = Type::Forall(
      "f".to_string(),
      Kind::arrow(Kind::Star, Kind::Star),
      Box::new(Type::Forall(
        "a".to_string(),
        Kind::Star,
        Box::new(Type::Forall(
          "b".to_string(),
          Kind::Star,
          Box::new(Type::Arrow(
            Box::new(Type::Arrow(
              Box::new(Type::TypeVar("a".to_string())),
              Box::new(Type::TypeVar("b".to_string())),
            )),
            Box::new(Type::Arrow(
              Box::new(Type::App(
                Box::new(Type::TypeVar("f".to_string())),
                Box::new(Type::TypeVar("a".to_string())),
              )),
              Box::new(Type::App(
                Box::new(Type::TypeVar("f".to_string())),
                Box::new(Type::TypeVar("b".to_string())),
              )),
            )),
          )),
        )),
      )),
    );
    assert_eq!(interpreter.kind_of(&fmap_type).unwrap(), Kind::Star);
  }
}

// ==============================================================================
// Tests — Type aliases (Statement::Type with annotation)
// ==============================================================================

#[cfg(test)]
mod alias_tests {
  use super::*;

  #[test]
  fn test_zero_param_alias() {
    // type MyInt = Int
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "MyInt".to_string(),
        params: vec![],
        annotation: Some(Type::Con("Int".to_string())),
        constructors: vec![],
      })
      .unwrap();

    // Kind of MyInt is *
    assert_eq!(
      interpreter
        .kind_of(&Type::Con("MyInt".to_string()))
        .unwrap(),
      Kind::Star
    );
  }

  #[test]
  fn test_one_param_alias_kind() {
    // type List2 (a: *) = List a  — but List isn't registered, so use Maybe
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Maybe".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![
          ("Nothing".to_string(), vec![]),
          ("Just".to_string(), vec![Type::Con("a".to_string())]),
        ],
      })
      .unwrap();

    // type MaybeAlias (a: *) = Maybe a
    interpreter
      .process(Statement::Type {
        name: "MaybeAlias".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: Some(Type::App(
          Box::new(Type::Con("Maybe".to_string())),
          Box::new(Type::Con("a".to_string())), // resolve_type converts → TypeVar("a")
        )),
        constructors: vec![],
      })
      .unwrap();

    // MaybeAlias alone: * → *
    assert_eq!(
      interpreter
        .kind_of(&Type::Con("MaybeAlias".to_string()))
        .unwrap(),
      Kind::arrow(Kind::Star, Kind::Star)
    );

    // MaybeAlias Int: *  (via Con alias expansion in kind_of App)
    let applied = Type::App(
      Box::new(Type::Con("MaybeAlias".to_string())),
      Box::new(Type::int()),
    );
    assert_eq!(interpreter.kind_of(&applied).unwrap(), Kind::Star);
  }

  #[test]
  fn test_hkt_alias() {
    // type Id (f: * → *) = f   — alias for an HKT param
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Maybe".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![],
      })
      .unwrap();

    // type WrapF (f: * → *) (a: *) = f a
    interpreter
      .process(Statement::Type {
        name: "WrapF".to_string(),
        params: vec![
          ("f".to_string(), Kind::arrow(Kind::Star, Kind::Star)),
          ("a".to_string(), Kind::Star),
        ],
        annotation: Some(Type::App(
          Box::new(Type::Con("f".to_string())),
          Box::new(Type::Con("a".to_string())),
        )),
        constructors: vec![],
      })
      .unwrap();

    // WrapF: (* → *) → * → *
    assert_eq!(
      interpreter
        .kind_of(&Type::Con("WrapF".to_string()))
        .unwrap(),
      Kind::arrow(
        Kind::arrow(Kind::Star, Kind::Star),
        Kind::arrow(Kind::Star, Kind::Star),
      )
    );
  }

  #[test]
  fn test_alias_body_ill_kinded_fails() {
    // type Bad = Maybe   — Maybe has kind * → *, not *
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Maybe".to_string(),
        params: vec![("a".to_string(), Kind::Star)],
        annotation: None,
        constructors: vec![],
      })
      .unwrap();

    let result = interpreter.process(Statement::Type {
      name: "Bad".to_string(),
      params: vec![],
      annotation: Some(Type::Con("Maybe".to_string())), // kind * → *, not *
      constructors: vec![],
    });
    assert!(result.is_err());
  }

  #[test]
  fn test_alias_unknown_rhs_fails() {
    // type Bad = Nonexistent
    let mut interpreter = Interpreter::new();
    let result = interpreter.process(Statement::Type {
      name: "Bad".to_string(),
      params: vec![],
      annotation: Some(Type::Con("Nonexistent".to_string())),
      constructors: vec![],
    });
    assert!(result.is_err());
  }
}
#[cfg(test)]
mod literal_coverage_tests {
  use super::*;
  #[test]
  fn float_literal_has_float_type() {
    assert_eq!(
      TypeChecker::new()
        .type_of(&Expr::Literal(Literal::Float(1.5)))
        .unwrap(),
      Type::float()
    );
  }
  #[test]
  fn string_literal_has_string_type() {
    assert_eq!(
      TypeChecker::new()
        .type_of(&Expr::Literal(Literal::String("s".into())))
        .unwrap(),
      Type::string()
    );
  }
  #[test]
  fn char_literal_has_char_type() {
    assert_eq!(
      TypeChecker::new()
        .type_of(&Expr::Literal(Literal::Char('c')))
        .unwrap(),
      Type::char()
    );
  }
}
#[cfg(test)]
mod type_method_tests {
  use super::*;
  #[test]
  fn subst_ty_replaces_free_var() {
    assert_eq!(
      Type::type_var("a").subst_type("a", &Type::int()),
      Type::int()
    );
  }
  #[test]
  fn subst_ty_skips_bound_forall_var() {
    let typ = Type::forall("a", Type::type_var("a"));
    assert_eq!(typ.subst_type("a", &Type::int()), typ);
  }
  #[test]
  fn subst_ty_skips_bound_tyabs_var() {
    let typ = Type::type_abs("a", Kind::Star, Type::type_var("a"));
    assert_eq!(typ.subst_type("a", &Type::int()), typ);
  }
  #[test]
  fn subst_ty_recurses_under_arrow() {
    assert_eq!(
      Type::arrow(Type::type_var("a"), Type::type_var("b")).subst_type("a", &Type::int()),
      Type::arrow(Type::int(), Type::type_var("b"))
    );
  }
  #[test]
  fn free_ty_vars_collects_named_only() {
    let fv = Type::arrow(
      Type::type_var("a"),
      Type::Con("F".into()).app(Type::type_var("b")),
    )
    .free_type_vars();
    assert!(fv.contains("a") && fv.contains("b") && fv.len() == 2);
  }
  #[test]
  fn free_ty_vars_removes_forall_bound() {
    let fv =
      Type::forall("a", Type::arrow(Type::type_var("a"), Type::type_var("b"))).free_type_vars();
    assert!(!fv.contains("a") && fv.contains("b") && fv.len() == 1);
  }
  #[test]
  fn free_unif_vars_collects_ids() {
    let fv = Type::arrow(Type::Var(0), Type::Var(1)).free_unification_vars();
    assert!(fv.contains(&0) && fv.contains(&1) && fv.len() == 2);
  }
  #[test]
  fn free_unif_vars_ignores_named() {
    assert!(Type::type_var("a").free_unification_vars().is_empty());
  }
  #[test]
  fn normalize_keeps_app_of_con() {
    let typ = Type::Con("F".into()).app(Type::int());
    assert_eq!(typ.clone().normalize(), typ);
  }
  #[test]
  fn normalize_reduces_under_forall() {
    let typ = Type::forall(
      "a",
      Type::type_abs("a", Kind::Star, Type::type_var("a")).app(Type::int()),
    );
    assert_eq!(typ.normalize(), Type::forall("a", Type::int()));
  }
  #[test]
  fn kind_n_ary_builds_arrow_chain() {
    assert_eq!(Kind::n_ary(0), Kind::Star);
    assert_eq!(Kind::n_ary(1), Kind::arrow(Kind::Star, Kind::Star));
    assert_eq!(
      Kind::n_ary(2),
      Kind::arrow(Kind::Star, Kind::arrow(Kind::Star, Kind::Star))
    );
  }
  #[test]
  fn kind_display_uses_star_and_arrow() {
    assert_eq!(format!("{}", Kind::Star), "*");
    assert_eq!(format!("{}", Kind::arrow(Kind::Star, Kind::Star)), "* → *");
  }
  #[test]
  fn type_display_arrow_and_app() {
    assert_eq!(
      format!("{}", Type::arrow(Type::int(), Type::int())),
      "Int → Int"
    );
    assert_eq!(
      format!("{}", Type::Con("Maybe".into()).app(Type::int())),
      "(Maybe Int)"
    );
  }
  #[test]
  fn type_display_forall_star_omits_kind() {
    assert_eq!(
      format!(
        "{}",
        Type::forall("a", Type::arrow(Type::type_var("a"), Type::type_var("a")))
      ),
      "∀a. a → a"
    );
  }
  #[test]
  fn type_display_unif_var_uses_question() {
    assert_eq!(format!("{}", Type::Var(3)), "?3");
  }
}
#[cfg(test)]
mod checker_coverage_tests {
  use super::*;
  #[test]
  fn define_makes_name_available() {
    let mut c = TypeChecker::new();
    c.define("x", Type::int());
    assert_eq!(c.type_of(&Expr::Ident("x".into())).unwrap(), Type::int());
  }
  #[test]
  fn define_polymorphic_instantiates_at_use() {
    let mut c = TypeChecker::new();
    c.define(
      "id",
      Type::forall("a", Type::arrow(Type::type_var("a"), Type::type_var("a"))),
    );
    let e = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("id".into())),
      params: vec![Expr::Literal(Literal::Int(1))],
    };
    assert_eq!(c.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn annot_accepts_matching_type() {
    let e = Expr::Annotation {
      expr: Box::new(Expr::Literal(Literal::Int(1))),
      ascribed_type: Type::int(),
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn annot_rejects_mismatched_type() {
    let e = Expr::Annotation {
      expr: Box::new(Expr::Literal(Literal::Int(1))),
      ascribed_type: Type::bool(),
    };
    assert!(TypeChecker::new().type_of(&e).is_err());
  }
  #[test]
  fn annot_rejects_ill_kinded_type() {
    let mut c = TypeChecker::new();
    c.registry.register(
      "Maybe".into(),
      TypeDecl::Adt {
        params: vec![("a".into(), Kind::Star)],
        constructors: vec![],
      },
    );
    let e = Expr::Annotation {
      expr: Box::new(Expr::Literal(Literal::Int(1))),
      ascribed_type: Type::Con("Maybe".into()),
    };
    assert!(c.type_of(&e).is_err());
  }
  #[test]
  fn multi_param_lambda_applies_two_args() {
    let f = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".into(), None), ("y".into(), None)],
      body: Box::new(Expr::Ident("x".into())),
      return_type: None,
    };
    let e = Expr::Call {
      type_args: vec![],
      callee: Box::new(f),
      params: vec![
        Expr::Literal(Literal::Int(1)),
        Expr::Literal(Literal::Int(2)),
      ],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn multi_arg_call_returns_last_param_type() {
    let f = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".into(), None), ("y".into(), None)],
      body: Box::new(Expr::Ident("y".into())),
      return_type: None,
    };
    let e = Expr::Call {
      type_args: vec![],
      callee: Box::new(f),
      params: vec![
        Expr::Literal(Literal::Int(1)),
        Expr::Literal(Literal::Bool(true)),
      ],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::bool());
  }
  #[test]
  fn return_annotation_mismatch_fails() {
    let f = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".into(), Some(Type::int()))],
      body: Box::new(Expr::Literal(Literal::Bool(true))),
      return_type: Some(Type::int()),
    };
    assert!(TypeChecker::new().type_of(&f).is_err());
  }
  #[test]
  fn case_bool_patterns_on_int_scrutinee_fails() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Int(1))),
      arms: vec![
        (
          Pattern::Literal(Literal::Bool(true)),
          Expr::Literal(Literal::Int(2)),
        ),
        (
          Pattern::Literal(Literal::Bool(false)),
          Expr::Literal(Literal::Int(3)),
        ),
      ],
    };
    assert!(TypeChecker::new().type_of(&e).is_err());
  }
  #[test]
  fn lambda_param_annotation_must_be_star_kinded() {
    let mut c = TypeChecker::new();
    c.registry.register(
      "Maybe".into(),
      TypeDecl::Adt {
        params: vec![("a".into(), Kind::Star)],
        constructors: vec![],
      },
    );
    let f = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".into(), Some(Type::Con("Maybe".into())))],
      body: Box::new(Expr::Ident("x".into())),
      return_type: None,
    };
    assert!(c.type_of(&f).is_err());
  }
  #[test]
  fn arrow_annotation_mismatch_fails_via_check() {
    let f = Expr::Lambda {
      type_params: vec![],
      params: vec![("x".into(), Some(Type::int()))],
      body: Box::new(Expr::Ident("x".into())),
      return_type: None,
    };
    assert!(
      TypeChecker::new()
        .check(&f, &Type::arrow(Type::int(), Type::bool()))
        .is_err()
    );
  }
}
#[cfg(test)]
mod interpreter_coverage_tests {
  use super::*;
  #[test]
  fn let_intrinsic_binds_name_without_value() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::LetIntrinsic {
        name: "magic".into(),
        annotation: Type::arrow(Type::int(), Type::int()),
      })
      .unwrap();
    assert_eq!(
      interpreter.type_of_name("magic").unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
    let e = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("magic".into())),
      params: vec![Expr::Literal(Literal::Int(1))],
    };
    assert_eq!(interpreter.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn expr_statement_yields_its_type() {
    let mut interpreter = Interpreter::new();
    assert_eq!(
      interpreter
        .process(Statement::Expr(Expr::Literal(Literal::Int(42))))
        .unwrap(),
      Type::int()
    );
  }
  #[test]
  fn process_stmts_returns_type_per_statement() {
    let mut interpreter = Interpreter::new();
    let stmts = vec![
      Statement::Let {
        name: "x".into(),
        annotation: None,
        value: Expr::Literal(Literal::Int(1)),
      },
      Statement::Expr(Expr::Ident("x".into())),
    ];
    let tys = interpreter.process_stmts(&stmts).unwrap();
    assert_eq!(tys.len(), 2);
    assert_eq!(tys.last().unwrap(), &Type::int());
  }
  #[test]
  fn zero_param_adt_constructor_has_base_type() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Color".into(),
        params: vec![],
        annotation: None,
        constructors: vec![("Red".into(), vec![]), ("Green".into(), vec![])],
      })
      .unwrap();
    assert_eq!(
      interpreter.type_of_name("Red").unwrap(),
      Type::Con("Color".into())
    );
    assert_eq!(
      interpreter.kind_of(&Type::Con("Color".into())).unwrap(),
      Kind::Star
    );
  }
  #[test]
  fn multi_field_constructor_applies_to_two_args() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Pair".into(),
        params: vec![("a".into(), Kind::Star), ("b".into(), Kind::Star)],
        annotation: None,
        constructors: vec![(
          "MkPair".into(),
          vec![Type::Con("a".into()), Type::Con("b".into())],
        )],
      })
      .unwrap();
    let e = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("MkPair".into())),
      params: vec![
        Expr::Literal(Literal::Int(1)),
        Expr::Literal(Literal::Bool(true)),
      ],
    };
    assert_eq!(
      interpreter.type_of(&e).unwrap(),
      Type::Con("Pair".into()).app(Type::int()).app(Type::bool())
    );
  }
  #[test]
  fn polymorphic_constructor_instantiates_per_use() {
    let mut interpreter = Interpreter::new();
    interpreter
      .process(Statement::Type {
        name: "Box".into(),
        params: vec![("a".into(), Kind::Star)],
        annotation: None,
        constructors: vec![("MkBox".into(), vec![Type::Con("a".into())])],
      })
      .unwrap();
    let e1 = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("MkBox".into())),
      params: vec![Expr::Literal(Literal::Int(1))],
    };
    let e2 = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("MkBox".into())),
      params: vec![Expr::Literal(Literal::Bool(true))],
    };
    assert_eq!(
      interpreter.type_of(&e1).unwrap(),
      Type::Con("Box".into()).app(Type::int())
    );
    assert_eq!(
      interpreter.type_of(&e2).unwrap(),
      Type::Con("Box".into()).app(Type::bool())
    );
  }
  #[test]
  fn type_of_name_unknown_is_none() {
    assert!(Interpreter::new().type_of_name("nope").is_none());
  }
}
#[cfg(test)]
mod system_f_coverage_tests {
  use super::*;
  fn poly_const() -> Expr {
    Expr::Lambda {
      type_params: vec!["a".into(), "b".into()],
      params: vec![
        ("x".into(), Some(Type::type_var("a"))),
        ("y".into(), Some(Type::type_var("b"))),
      ],
      body: Box::new(Expr::Ident("x".into())),
      return_type: None,
    }
  }
  #[test]
  fn nested_ty_lam_produces_nested_forall() {
    let typ = TypeChecker::new().type_of(&poly_const()).unwrap();
    assert!(matches!(typ, Type::Forall(_, _, ref b) if matches!(**b, Type::Forall(_, _, _))));
  }
  #[test]
  fn nested_ty_app_then_call_returns_first_arg_type() {
    let e = Expr::Call {
      callee: Box::new(poly_const()),
      type_args: vec![Type::int(), Type::bool()],
      params: vec![
        Expr::Literal(Literal::Int(1)),
        Expr::Literal(Literal::Bool(true)),
      ],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn ty_app_then_call_instantiates_monotype() {
    let id = Expr::Lambda {
      type_params: vec!["a".into()],
      params: vec![("x".into(), Some(Type::type_var("a")))],
      body: Box::new(Expr::Ident("x".into())),
      return_type: None,
    };
    let e = Expr::Call {
      callee: Box::new(id),
      type_args: vec![Type::int()],
      params: vec![Expr::Literal(Literal::Int(7))],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn polymorphic_parameter_annotation_rank_n() {
    let f = Expr::Lambda {
      type_params: vec![],
      params: vec![(
        "f".into(),
        Some(Type::forall(
          "a",
          Type::arrow(Type::type_var("a"), Type::type_var("a")),
        )),
      )],
      body: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("f".into())),
        params: vec![Expr::Literal(Literal::Int(1))],
      }),
      return_type: None,
    };
    assert_eq!(
      TypeChecker::new().type_of(&f).unwrap(),
      Type::arrow(
        Type::forall("a", Type::arrow(Type::type_var("a"), Type::type_var("a"))),
        Type::int()
      )
    );
  }
  #[test]
  fn ty_app_rejects_kind_mismatched_argument() {
    let mut c = TypeChecker::new();
    c.registry.register(
      "Maybe".into(),
      TypeDecl::Adt {
        params: vec![("a".into(), Kind::Star)],
        constructors: vec![],
      },
    );
    let id = Expr::Lambda {
      type_params: vec!["a".into()],
      params: vec![("x".into(), Some(Type::type_var("a")))],
      body: Box::new(Expr::Ident("x".into())),
      return_type: None,
    };
    // id : ∀(a:*). a → a; Maybe : * → * — applying at Maybe must be rejected
    let e = Expr::Call {
      callee: Box::new(id),
      type_args: vec![Type::Con("Maybe".into())],
      params: vec![],
    };
    assert!(c.type_of(&e).is_err());
  }
}
#[cfg(test)]
mod recursion_alias_tests {
  use super::*;
  #[test]
  fn recursive_let_binds_name_in_its_own_value() {
    // let f = λx. f x in f — previously "Unbound variable f"
    let e = Expr::Let {
      name: "f".into(),
      annotation: None,
      value: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".into(), None)],
        body: Box::new(Expr::Call {
          type_args: vec![],
          callee: Box::new(Expr::Ident("f".into())),
          params: vec![Expr::Ident("x".into())],
        }),
        return_type: None,
      }),
      body: Box::new(Expr::Ident("f".into())),
    };
    assert!(TypeChecker::new().type_of(&e).is_ok());
  }
  #[test]
  fn recursive_let_with_annotation_checks() {
    let e = Expr::Let {
      name: "f".into(),
      annotation: Some(Type::arrow(Type::int(), Type::int())),
      value: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("n".into(), Some(Type::int()))],
        body: Box::new(Expr::Call {
          type_args: vec![],
          callee: Box::new(Expr::Ident("f".into())),
          params: vec![Expr::Ident("n".into())],
        }),
        return_type: None,
      }),
      body: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("f".into())),
        params: vec![Expr::Literal(Literal::Int(0))],
      }),
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn recursive_let_top_level_statement() {
    let mut interp = Interpreter::new();
    interp
      .process(Statement::Let {
        name: "loop".into(),
        annotation: Some(Type::arrow(Type::int(), Type::int())),
        value: Expr::Lambda {
          type_params: vec![],
          params: vec![("n".into(), Some(Type::int()))],
          body: Box::new(Expr::Call {
            type_args: vec![],
            callee: Box::new(Expr::Ident("loop".into())),
            params: vec![Expr::Ident("n".into())],
          }),
          return_type: None,
        },
      })
      .unwrap();
    assert_eq!(
      interp.type_of_name("loop").unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
  }
  #[test]
  fn recursive_let_still_generalizes_for_body() {
    let e = Expr::Let {
      name: "id".into(),
      annotation: None,
      value: Box::new(Expr::Lambda {
        type_params: vec![],
        params: vec![("x".into(), None)],
        body: Box::new(Expr::Ident("x".into())),
        return_type: None,
      }),
      body: Box::new(Expr::Call {
        type_args: vec![],
        callee: Box::new(Expr::Ident("id".into())),
        params: vec![Expr::Literal(Literal::Int(1))],
      }),
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn alias_transparent_in_check() {
    let mut c = TypeChecker::new();
    c.registry
      .register("MyInt".into(), TypeDecl::Alias(Type::int()));
    c.define("x", Type::Con("MyInt".into()));
    // x : MyInt must unify with Int (previously failed)
    assert!(c.check(&Expr::Ident("x".into()), &Type::int()).is_ok());
  }
  #[test]
  fn alias_transparent_in_let_annotation() {
    let mut interp = Interpreter::new();
    interp
      .process(Statement::Type {
        name: "MyInt".into(),
        params: vec![],
        annotation: Some(Type::int()),
        constructors: vec![],
      })
      .unwrap();
    interp
      .process(Statement::Let {
        name: "x".into(),
        annotation: Some(Type::Con("MyInt".into())),
        value: Expr::Literal(Literal::Int(1)),
      })
      .unwrap();
    assert_eq!(interp.type_of_name("x").unwrap(), Type::Con("MyInt".into()));
  }
  #[test]
  fn parameterized_alias_transparent() {
    let mut c = TypeChecker::new();
    c.registry.register(
      "Id".into(),
      TypeDecl::Alias(Type::type_abs("a", Kind::Star, Type::type_var("a"))),
    );
    let e = Expr::Annotation {
      expr: Box::new(Expr::Literal(Literal::Int(1))),
      ascribed_type: Type::Con("Id".into()).app(Type::int()),
    };
    assert!(c.check(&e, &Type::int()).is_ok());
  }
}
#[cfg(test)]
mod case_tests {
  use super::*;
  fn with_maybe() -> Interpreter {
    let mut i = Interpreter::new();
    i.process(Statement::Type {
      name: "Maybe".into(),
      params: vec![("a".into(), Kind::Star)],
      annotation: None,
      constructors: vec![
        ("Nothing".into(), vec![]),
        ("Just".into(), vec![Type::Con("a".into())]),
      ],
    })
    .unwrap();
    i
  }
  fn just(n: i64) -> Expr {
    Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("Just".into())),
      params: vec![Expr::Literal(Literal::Int(n))],
    }
  }
  #[test]
  fn case_bool_exhaustive() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Bool(true))),
      arms: vec![
        (
          Pattern::Literal(Literal::Bool(true)),
          Expr::Literal(Literal::Int(1)),
        ),
        (
          Pattern::Literal(Literal::Bool(false)),
          Expr::Literal(Literal::Int(2)),
        ),
      ],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn case_bool_missing_false_fails() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Bool(true))),
      arms: vec![(
        Pattern::Literal(Literal::Bool(true)),
        Expr::Literal(Literal::Int(1)),
      )],
    };
    assert!(TypeChecker::new().type_of(&e).is_err());
  }
  #[test]
  fn case_wildcard_covers_infinite_domain() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Int(1))),
      arms: vec![(Pattern::Wildcard, Expr::Literal(Literal::Int(0)))],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn case_ident_binds_scrutinee() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Int(7))),
      arms: vec![(Pattern::Ident("x".into()), Expr::Ident("x".into()))],
    };
    assert_eq!(TypeChecker::new().type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn case_int_literals_non_exhaustive_fails() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Int(1))),
      arms: vec![
        (
          Pattern::Literal(Literal::Int(1)),
          Expr::Literal(Literal::Int(0)),
        ),
        (
          Pattern::Literal(Literal::Int(2)),
          Expr::Literal(Literal::Int(0)),
        ),
      ],
    };
    assert!(TypeChecker::new().type_of(&e).is_err());
  }
  #[test]
  fn case_adt_exhaustive() {
    let i = with_maybe();
    let e = Expr::Case {
      scrutinee: Box::new(just(1)),
      arms: vec![
        (
          Pattern::Constructor("Nothing".into(), vec![]),
          Expr::Literal(Literal::Int(0)),
        ),
        (
          Pattern::Constructor("Just".into(), vec![Pattern::Ident("x".into())]),
          Expr::Ident("x".into()),
        ),
      ],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn case_adt_missing_constructor_fails() {
    let i = with_maybe();
    let e = Expr::Case {
      scrutinee: Box::new(just(1)),
      arms: vec![(
        Pattern::Constructor("Just".into(), vec![Pattern::Ident("x".into())]),
        Expr::Ident("x".into()),
      )],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn case_adt_wildcard_subpattern_exhaustive() {
    let i = with_maybe();
    let e = Expr::Case {
      scrutinee: Box::new(just(1)),
      arms: vec![
        (
          Pattern::Constructor("Nothing".into(), vec![]),
          Expr::Literal(Literal::Int(0)),
        ),
        (
          Pattern::Constructor("Just".into(), vec![Pattern::Wildcard]),
          Expr::Literal(Literal::Int(1)),
        ),
      ],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn case_nested_adt_exhaustive() {
    let i = with_maybe();
    // Maybe (Maybe Int): Nothing | Just Nothing | Just (Just x)
    let inner = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("Just".into())),
      params: vec![just(1)],
    };
    let e = Expr::Case {
      scrutinee: Box::new(inner),
      arms: vec![
        (
          Pattern::Constructor("Nothing".into(), vec![]),
          Expr::Literal(Literal::Int(0)),
        ),
        (
          Pattern::Constructor(
            "Just".into(),
            vec![Pattern::Constructor("Nothing".into(), vec![])],
          ),
          Expr::Literal(Literal::Int(1)),
        ),
        (
          Pattern::Constructor(
            "Just".into(),
            vec![Pattern::Constructor(
              "Just".into(),
              vec![Pattern::Ident("x".into())],
            )],
          ),
          Expr::Ident("x".into()),
        ),
      ],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn case_nested_adt_missing_inner_fails() {
    let i = with_maybe();
    let inner = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("Just".into())),
      params: vec![just(1)],
    };
    // missing Just Nothing
    let e = Expr::Case {
      scrutinee: Box::new(inner),
      arms: vec![
        (
          Pattern::Constructor("Nothing".into(), vec![]),
          Expr::Literal(Literal::Int(0)),
        ),
        (
          Pattern::Constructor(
            "Just".into(),
            vec![Pattern::Constructor(
              "Just".into(),
              vec![Pattern::Ident("x".into())],
            )],
          ),
          Expr::Ident("x".into()),
        ),
      ],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn case_branch_type_mismatch_fails() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Bool(true))),
      arms: vec![
        (
          Pattern::Literal(Literal::Bool(true)),
          Expr::Literal(Literal::Int(1)),
        ),
        (
          Pattern::Literal(Literal::Bool(false)),
          Expr::Literal(Literal::Bool(false)),
        ),
      ],
    };
    assert!(TypeChecker::new().type_of(&e).is_err());
  }
  #[test]
  fn case_constructor_arity_mismatch_fails() {
    let i = with_maybe();
    let e = Expr::Case {
      scrutinee: Box::new(just(1)),
      arms: vec![
        (
          Pattern::Constructor(
            "Just".into(),
            vec![Pattern::Ident("x".into()), Pattern::Ident("y".into())],
          ),
          Expr::Literal(Literal::Int(0)),
        ),
        (
          Pattern::Constructor("Nothing".into(), vec![]),
          Expr::Literal(Literal::Int(0)),
        ),
      ],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn case_unknown_constructor_fails() {
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Literal(Literal::Int(1))),
      arms: vec![(
        Pattern::Constructor("Nope".into(), vec![]),
        Expr::Literal(Literal::Int(0)),
      )],
    };
    assert!(TypeChecker::new().type_of(&e).is_err());
  }
  #[test]
  fn case_empty_adt_zero_arms_exhaustive() {
    let mut i = Interpreter::new();
    i.process(Statement::Type {
      name: "Void".into(),
      params: vec![],
      annotation: None,
      constructors: vec![],
    })
    .unwrap();
    i.process(Statement::LetIntrinsic {
      name: "v".into(),
      annotation: Type::Con("Void".into()),
    })
    .unwrap();
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Ident("v".into())),
      arms: vec![],
    };
    assert!(i.type_of(&e).is_ok());
  }
  #[test]
  fn product_as_single_constructor_adt() {
    let mut i = Interpreter::new();
    i.process(Statement::Type {
      name: "Pair".into(),
      params: vec![("a".into(), Kind::Star), ("b".into(), Kind::Star)],
      annotation: None,
      constructors: vec![(
        "MkPair".into(),
        vec![Type::Con("a".into()), Type::Con("b".into())],
      )],
    })
    .unwrap();
    let scrut = Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident("MkPair".into())),
      params: vec![
        Expr::Literal(Literal::Int(1)),
        Expr::Literal(Literal::Bool(true)),
      ],
    };
    let e = Expr::Case {
      scrutinee: Box::new(scrut),
      arms: vec![(
        Pattern::Constructor(
          "MkPair".into(),
          vec![Pattern::Ident("x".into()), Pattern::Ident("y".into())],
        ),
        Expr::Ident("x".into()),
      )],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
}
#[cfg(test)]
mod mutual_recursion_tests {
  use super::*;
  fn call(name: &str, arg: Expr) -> Expr {
    Expr::Call {
      type_args: vec![],
      callee: Box::new(Expr::Ident(name.into())),
      params: vec![arg],
    }
  }
  fn lam_int(body: Expr) -> Expr {
    Expr::Lambda {
      type_params: vec![],
      params: vec![("n".into(), Some(Type::int()))],
      body: Box::new(body),
      return_type: None,
    }
  }
  fn let_int(name: &str, value: Expr) -> Statement {
    Statement::Let {
      name: name.into(),
      annotation: Some(Type::arrow(Type::int(), Type::int())),
      value,
    }
  }
  #[test]
  fn mutual_recursion_annotated() {
    let mut i = Interpreter::new();
    let stmts = vec![
      let_int("f", lam_int(call("g", Expr::Ident("n".into())))),
      let_int("g", lam_int(call("f", Expr::Ident("n".into())))),
      Statement::Expr(call("f", Expr::Literal(Literal::Int(0)))),
    ];
    let tys = i.process_stmts(&stmts).unwrap();
    assert_eq!(tys.last().unwrap(), &Type::int());
    assert_eq!(
      i.type_of_name("f").unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
  }
  #[test]
  fn mutual_recursion_inferred_generalizes() {
    let mut i = Interpreter::new();
    let stmts = vec![
      Statement::Let {
        name: "f".into(),
        annotation: None,
        value: Expr::Lambda {
          type_params: vec![],
          params: vec![("x".into(), None)],
          body: Box::new(call("g", Expr::Ident("x".into()))),
          return_type: None,
        },
      },
      Statement::Let {
        name: "g".into(),
        annotation: None,
        value: Expr::Lambda {
          type_params: vec![],
          params: vec![("x".into(), None)],
          body: Box::new(call("f", Expr::Ident("x".into()))),
          return_type: None,
        },
      },
    ];
    i.process_stmts(&stmts).unwrap();
    assert!(matches!(
      i.type_of_name("f").unwrap(),
      Type::Forall(_, _, _)
    ));
    assert!(matches!(
      i.type_of_name("g").unwrap(),
      Type::Forall(_, _, _)
    ));
  }
  #[test]
  fn mutual_recursion_three_way_cycle() {
    let mut i = Interpreter::new();
    let stmts = vec![
      let_int("f", lam_int(call("g", Expr::Ident("n".into())))),
      let_int("g", lam_int(call("h", Expr::Ident("n".into())))),
      let_int("h", lam_int(call("f", Expr::Ident("n".into())))),
    ];
    i.process_stmts(&stmts).unwrap();
    assert_eq!(
      i.type_of_name("h").unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
  }
  #[test]
  fn non_let_breaks_group_but_later_sees_earlier() {
    let mut i = Interpreter::new();
    let stmts = vec![
      let_int("f", lam_int(Expr::Ident("n".into()))),
      Statement::Type {
        name: "T".into(),
        params: vec![],
        annotation: None,
        constructors: vec![],
      },
      let_int("g", lam_int(call("f", Expr::Ident("n".into())))),
    ];
    i.process_stmts(&stmts).unwrap();
    assert_eq!(
      i.type_of_name("g").unwrap(),
      Type::arrow(Type::int(), Type::int())
    );
  }
}
#[cfg(test)]
mod adt_feature_tests {
  use super::*;
  fn con(n: &str) -> Type {
    Type::Con(n.into())
  }
  fn ident(n: &str) -> Expr {
    Expr::Ident(n.into())
  }
  fn call(n: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
      type_args: vec![],
      callee: Box::new(ident(n)),
      params: args,
    }
  }
  fn int(n: i64) -> Expr {
    Expr::Literal(Literal::Int(n))
  }
  fn adt(name: &str, params: Vec<(&str, Kind)>, ctors: Vec<(&str, Vec<Type>)>) -> Statement {
    Statement::Type {
      name: name.into(),
      params: params.into_iter().map(|(n, k)| (n.into(), k)).collect(),
      annotation: None,
      constructors: ctors.into_iter().map(|(n, f)| (n.into(), f)).collect(),
    }
  }
  #[test]
  fn recursive_monomorphic_adt_nat() {
    let mut i = Interpreter::new();
    i.process(adt(
      "Nat",
      vec![],
      vec![("Z", vec![]), ("S", vec![con("Nat")])],
    ))
    .unwrap();
    assert_eq!(i.type_of(&call("S", vec![ident("Z")])).unwrap(), con("Nat"));
    let e = Expr::Case {
      scrutinee: Box::new(call("S", vec![ident("Z")])),
      arms: vec![
        (Pattern::Constructor("Z".into(), vec![]), int(0)),
        (
          Pattern::Constructor("S".into(), vec![Pattern::Ident("n".into())]),
          int(1),
        ),
      ],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn recursive_generic_adt_list() {
    let mut i = Interpreter::new();
    i.process(adt(
      "List",
      vec![("a", Kind::Star)],
      vec![
        ("Nil", vec![]),
        ("Cons", vec![con("a"), con("List").app(con("a"))]),
      ],
    ))
    .unwrap();
    let e = call("Cons", vec![int(1), call("Nil", vec![])]);
    assert_eq!(i.type_of(&e).unwrap(), con("List").app(Type::int()));
    let case = Expr::Case {
      scrutinee: Box::new(e),
      arms: vec![
        (Pattern::Constructor("Nil".into(), vec![]), int(0)),
        (
          Pattern::Constructor(
            "Cons".into(),
            vec![Pattern::Ident("h".into()), Pattern::Ident("t".into())],
          ),
          ident("h"),
        ),
      ],
    };
    assert_eq!(i.type_of(&case).unwrap(), Type::int());
  }
  #[test]
  fn recursive_generic_adt_tree_two_recursive_fields() {
    let mut i = Interpreter::new();
    let tree_a = con("Tree").app(con("a"));
    i.process(adt(
      "Tree",
      vec![("a", Kind::Star)],
      vec![
        ("Leaf", vec![]),
        ("Node", vec![tree_a.clone(), con("a"), tree_a]),
      ],
    ))
    .unwrap();
    let e = call(
      "Node",
      vec![call("Leaf", vec![]), int(1), call("Leaf", vec![])],
    );
    assert_eq!(i.type_of(&e).unwrap(), con("Tree").app(Type::int()));
  }
  #[test]
  fn nested_generic_adt_maybe_list() {
    let mut i = Interpreter::new();
    i.process(adt(
      "Maybe",
      vec![("a", Kind::Star)],
      vec![("Nothing", vec![]), ("Just", vec![con("a")])],
    ))
    .unwrap();
    i.process(adt(
      "List",
      vec![("a", Kind::Star)],
      vec![
        ("Nil", vec![]),
        ("Cons", vec![con("a"), con("List").app(con("a"))]),
      ],
    ))
    .unwrap();
    let e = call(
      "Just",
      vec![call("Cons", vec![int(1), call("Nil", vec![])])],
    );
    assert_eq!(
      i.type_of(&e).unwrap(),
      con("Maybe").app(con("List").app(Type::int()))
    );
  }
  #[test]
  fn generic_adt_two_params_either() {
    let mut i = Interpreter::new();
    i.process(adt(
      "Either",
      vec![("a", Kind::Star), ("b", Kind::Star)],
      vec![("Left", vec![con("a")]), ("Right", vec![con("b")])],
    ))
    .unwrap();
    let e = call("Right", vec![Expr::Literal(Literal::Bool(true))]);
    // Right : ∀a b. b → Either a b; a stays unconstrained
    assert!(matches!(i.type_of(&e).unwrap(), Type::App(_, _)));
  }
  #[test]
  fn hkt_adt_parameter() {
    let mut i = Interpreter::new();
    i.process(adt(
      "App",
      vec![
        ("f", Kind::arrow(Kind::Star, Kind::Star)),
        ("a", Kind::Star),
      ],
      vec![("MkApp", vec![con("f").app(con("a"))])],
    ))
    .unwrap();
    assert_eq!(
      i.kind_of(&con("App")).unwrap(),
      Kind::arrow(
        Kind::arrow(Kind::Star, Kind::Star),
        Kind::arrow(Kind::Star, Kind::Star)
      )
    );
  }
  #[test]
  fn recursive_adt_non_exhaustive_case_fails() {
    let mut i = Interpreter::new();
    i.process(adt(
      "Nat",
      vec![],
      vec![("Z", vec![]), ("S", vec![con("Nat")])],
    ))
    .unwrap();
    let e = Expr::Case {
      scrutinee: Box::new(ident("Z")),
      arms: vec![(Pattern::Constructor("Z".into(), vec![]), int(0))],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn mutual_recursive_types() {
    let mut i = Interpreter::new();
    let stmts = vec![
      adt("A", vec![], vec![("MkA", vec![con("B")])]),
      adt("B", vec![], vec![("MkB", vec![con("A")])]),
    ];
    i.process_stmts(&stmts).unwrap();
    assert_eq!(
      i.type_of_name("MkA").unwrap(),
      Type::arrow(con("B"), con("A"))
    );
    assert_eq!(
      i.type_of_name("MkB").unwrap(),
      Type::arrow(con("A"), con("B"))
    );
  }
}
#[cfg(test)]
mod gadt_tests {
  use super::*;
  fn expr_gadt() -> Interpreter {
    let mut i = Interpreter::new();
    i.process(Statement::Gadt {
      name: "Expr".into(),
      params: vec![("a".into(), Kind::Star)],
      constructors: vec![
        (
          "IntLit".into(),
          vec![Type::int()],
          Type::Con("Expr".into()).app(Type::int()),
        ),
        (
          "BoolLit".into(),
          vec![Type::bool()],
          Type::Con("Expr".into()).app(Type::bool()),
        ),
      ],
    })
    .unwrap();
    i
  }
  fn call(n: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
      callee: Box::new(Expr::Ident(n.into())),
      type_args: vec![],
      params: args,
    }
  }
  fn int(n: i64) -> Expr {
    Expr::Literal(Literal::Int(n))
  }
  #[test]
  fn gadt_construction_refined_return() {
    let i = expr_gadt();
    assert_eq!(
      i.type_of(&call("IntLit", vec![int(5)])).unwrap(),
      Type::Con("Expr".into()).app(Type::int())
    );
    assert_eq!(
      i.type_of(&call("BoolLit", vec![Expr::Literal(Literal::Bool(true))]))
        .unwrap(),
      Type::Con("Expr".into()).app(Type::bool())
    );
  }
  #[test]
  fn gadt_case_concrete_scrutinee() {
    let i = expr_gadt();
    let e = Expr::Case {
      scrutinee: Box::new(call("IntLit", vec![int(5)])),
      arms: vec![
        (
          Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
          Expr::Ident("n".into()),
        ),
        (
          Pattern::Constructor("BoolLit".into(), vec![Pattern::Wildcard]),
          int(0),
        ),
      ],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn gadt_incompatible_refinements_are_local() {
    let i = expr_gadt();
    // f = [a](e: Expr a): Int => case e of IntLit n -> n | BoolLit b -> 0
    // IntLit refines a ~ Int, BoolLit refines a ~ Bool — locally, no global clash.
    let f = Expr::Lambda {
      type_params: vec!["a".into()],
      params: vec![(
        "e".into(),
        Some(Type::Con("Expr".into()).app(Type::type_var("a"))),
      )],
      body: Box::new(Expr::Case {
        scrutinee: Box::new(Expr::Ident("e".into())),
        arms: vec![
          (
            Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
            Expr::Ident("n".into()),
          ),
          (
            Pattern::Constructor("BoolLit".into(), vec![Pattern::Ident("b".into())]),
            int(0),
          ),
        ],
      }),
      return_type: Some(Type::int()),
    };
    assert!(matches!(i.type_of(&f).unwrap(), Type::Forall(_, _, _)));
  }
  #[test]
  fn gadt_wrong_field_type_fails() {
    let i = expr_gadt();
    assert!(
      i.type_of(&call("IntLit", vec![Expr::Literal(Literal::Bool(true))]))
        .is_err()
    );
  }
  #[test]
  fn gadt_non_exhaustive_fails() {
    let mut i = expr_gadt();
    i.process(Statement::LetIntrinsic {
      name: "e".into(),
      annotation: Type::Con("Expr".into()).app(Type::type_var("a")),
    })
    .unwrap();
    let e = Expr::Case {
      scrutinee: Box::new(Expr::Ident("e".into())),
      arms: vec![(
        Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
        Expr::Ident("n".into()),
      )],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn gadt_impossible_constructor_unreachable() {
    let i = expr_gadt();
    // Scrutinee Expr Int: BoolLit is impossible, so IntLit alone is exhaustive.
    let e = Expr::Case {
      scrutinee: Box::new(call("IntLit", vec![int(5)])),
      arms: vec![(
        Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
        Expr::Ident("n".into()),
      )],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn gadt_wildcard_arm_exhaustive() {
    let i = expr_gadt();
    let e = Expr::Case {
      scrutinee: Box::new(call("IntLit", vec![int(5)])),
      arms: vec![(Pattern::Wildcard, int(0))],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn gadt_pattern_arity_fails() {
    let i = expr_gadt();
    let e = Expr::Case {
      scrutinee: Box::new(call("IntLit", vec![int(5)])),
      arms: vec![
        (
          Pattern::Constructor(
            "IntLit".into(),
            vec![Pattern::Ident("n".into()), Pattern::Ident("m".into())],
          ),
          int(0),
        ),
        (Pattern::Wildcard, int(0)),
      ],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn gadt_unknown_constructor_fails() {
    let i = expr_gadt();
    let e = Expr::Case {
      scrutinee: Box::new(call("IntLit", vec![int(5)])),
      arms: vec![
        (Pattern::Constructor("Nope".into(), vec![]), int(0)),
        (Pattern::Wildcard, int(0)),
      ],
    };
    assert!(i.type_of(&e).is_err());
  }
  #[test]
  fn gadt_duplicate_param_fails() {
    let mut i = Interpreter::new();
    let r = i.process(Statement::Gadt {
      name: "Bad".into(),
      params: vec![("a".into(), Kind::Star), ("a".into(), Kind::Star)],
      constructors: vec![],
    });
    assert!(r.is_err());
  }
  #[test]
  fn gadt_recursive_construction() {
    let mut i = Interpreter::new();
    let expr_int = Type::Con("Expr".into()).app(Type::int());
    i.process(Statement::Gadt {
      name: "Expr".into(),
      params: vec![("a".into(), Kind::Star)],
      constructors: vec![
        ("IntLit".into(), vec![Type::int()], expr_int.clone()),
        (
          "Add".into(),
          vec![expr_int.clone(), expr_int.clone()],
          expr_int.clone(),
        ),
      ],
    })
    .unwrap();
    let e = call(
      "Add",
      vec![call("IntLit", vec![int(1)]), call("IntLit", vec![int(2)])],
    );
    assert_eq!(i.type_of(&e).unwrap(), expr_int);
  }
  #[test]
  fn gadt_polymorphic_constructor() {
    let mut i = Interpreter::new();
    i.process(Statement::Gadt {
      name: "Box".into(),
      params: vec![("a".into(), Kind::Star)],
      constructors: vec![(
        "MkBox".into(),
        vec![Type::type_var("a")],
        Type::Con("Box".into()).app(Type::type_var("a")),
      )],
    })
    .unwrap();
    assert_eq!(
      i.type_of(&call("MkBox", vec![int(1)])).unwrap(),
      Type::Con("Box".into()).app(Type::int())
    );
    assert_eq!(
      i.type_of(&call("MkBox", vec![Expr::Literal(Literal::Bool(true))]))
        .unwrap(),
      Type::Con("Box".into()).app(Type::bool())
    );
  }
  #[test]
  fn gadt_nested_constructor_pattern() {
    let mut i = Interpreter::new();
    let expr_int = Type::Con("Expr".into()).app(Type::int());
    i.process(Statement::Gadt {
      name: "Expr".into(),
      params: vec![("a".into(), Kind::Star)],
      constructors: vec![
        ("IntLit".into(), vec![Type::int()], expr_int.clone()),
        (
          "Add".into(),
          vec![expr_int.clone(), expr_int.clone()],
          expr_int.clone(),
        ),
      ],
    })
    .unwrap();
    let e = Expr::Case {
      scrutinee: Box::new(call(
        "Add",
        vec![call("IntLit", vec![int(1)]), call("IntLit", vec![int(2)])],
      )),
      arms: vec![
        (
          Pattern::Constructor(
            "Add".into(),
            vec![
              Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("x".into())]),
              Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("y".into())]),
            ],
          ),
          Expr::Ident("x".into()),
        ),
        (Pattern::Wildcard, int(0)),
      ],
    };
    assert_eq!(i.type_of(&e).unwrap(), Type::int());
  }
  #[test]
  fn gadt_return_kind_fails() {
    let mut i = Interpreter::new();
    i.process(Statement::Type {
      name: "Maybe".into(),
      params: vec![("a".into(), Kind::Star)],
      annotation: None,
      constructors: vec![],
    })
    .unwrap();
    // Maybe : * → *, cannot be a constructor return (must be *).
    let r = i.process(Statement::Gadt {
      name: "Bad".into(),
      params: vec![],
      constructors: vec![("MkBad".into(), vec![], Type::Con("Maybe".into()))],
    });
    assert!(r.is_err());
  }
  #[test]
  fn gadt_polymorphic_eval() {
    let i = expr_gadt();
    // eval = [a](e: Expr a): a => case e of IntLit n -> n | BoolLit b -> b
    let eval = Expr::Lambda {
      type_params: vec!["a".into()],
      params: vec![(
        "e".into(),
        Some(Type::Con("Expr".into()).app(Type::type_var("a"))),
      )],
      body: Box::new(Expr::Case {
        scrutinee: Box::new(Expr::Ident("e".into())),
        arms: vec![
          (
            Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
            Expr::Ident("n".into()),
          ),
          (
            Pattern::Constructor("BoolLit".into(), vec![Pattern::Ident("b".into())]),
            Expr::Ident("b".into()),
          ),
        ],
      }),
      return_type: Some(Type::type_var("a")),
    };
    assert_eq!(
      i.type_of(&eval).unwrap(),
      Type::Forall(
        "a".into(),
        Kind::Star,
        Box::new(Type::Arrow(
          Box::new(Type::Con("Expr".into()).app(Type::type_var("a"))),
          Box::new(Type::type_var("a")),
        )),
      )
    );
  }
  #[test]
  fn gadt_polymorphic_eval_wrong_arm_fails() {
    let i = expr_gadt();
    // IntLit refines a ~ Int, so returning Bool in that arm must fail.
    let eval = Expr::Lambda {
      type_params: vec!["a".into()],
      params: vec![(
        "e".into(),
        Some(Type::Con("Expr".into()).app(Type::type_var("a"))),
      )],
      body: Box::new(Expr::Case {
        scrutinee: Box::new(Expr::Ident("e".into())),
        arms: vec![
          (
            Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
            Expr::Literal(Literal::Bool(true)),
          ),
          (
            Pattern::Constructor("BoolLit".into(), vec![Pattern::Ident("b".into())]),
            Expr::Ident("b".into()),
          ),
        ],
      }),
      return_type: Some(Type::type_var("a")),
    };
    assert!(i.type_of(&eval).is_err());
  }
  #[test]
  fn gadt_polymorphic_eval_call() {
    let mut i = expr_gadt();
    i.process(Statement::Let {
      name: "eval".into(),
      annotation: None,
      value: Expr::Lambda {
        type_params: vec!["a".into()],
        params: vec![(
          "e".into(),
          Some(Type::Con("Expr".into()).app(Type::type_var("a"))),
        )],
        body: Box::new(Expr::Case {
          scrutinee: Box::new(Expr::Ident("e".into())),
          arms: vec![
            (
              Pattern::Constructor("IntLit".into(), vec![Pattern::Ident("n".into())]),
              Expr::Ident("n".into()),
            ),
            (
              Pattern::Constructor("BoolLit".into(), vec![Pattern::Ident("b".into())]),
              Expr::Ident("b".into()),
            ),
          ],
        }),
        return_type: Some(Type::type_var("a")),
      },
    })
    .unwrap();
    assert_eq!(
      i.type_of(&call("eval", vec![call("IntLit", vec![int(5)])]))
        .unwrap(),
      Type::int()
    );
    assert_eq!(
      i.type_of(&call(
        "eval",
        vec![call("BoolLit", vec![Expr::Literal(Literal::Bool(true))])]
      ))
      .unwrap(),
      Type::bool()
    );
  }
}
