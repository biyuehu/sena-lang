use std::{collections::HashSet, fmt};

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
