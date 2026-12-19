use super::types::{Kind, Type};
use std::collections::HashMap;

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
  pub(super) constructor_returns: HashMap<String, Type>,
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

// Type Environment
// ==============================================================================

#[derive(Clone, Debug)]
pub struct TypeEnv {
  pub(super) bindings: HashMap<String, Type>,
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

  pub(super) fn all_types(&self) -> Vec<Type> {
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
