use super::{infer::InferState, types::resolve_type, *};
use std::collections::HashSet;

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
    assert!(r
      .kind_of(&Type::Con("Banana".to_string()), &kind_env())
      .is_err());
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
    assert!(state
      .unify(&lhs, &Type::int(), &TypeRegistry::new())
      .is_ok());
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
    assert!(registry
      .check_kind(&typ, &Kind::Star, &KindEnv::new())
      .is_err());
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
    assert!(TypeChecker::new()
      .check(&f, &Type::arrow(Type::int(), Type::bool()))
      .is_err());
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
    assert!(i
      .type_of(&call("IntLit", vec![Expr::Literal(Literal::Bool(true))]))
      .is_err());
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
