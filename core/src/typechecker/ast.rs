use super::types::{Kind, Type};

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
