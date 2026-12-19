use super::{
  ast::{Expr, Statement},
  infer::{InferState, TypeChecker},
  registry::{KindEnv, TypeDecl, TypeEnv, TypeRegistry},
  types::{resolve_type, Kind, Type},
};
use std::{collections::HashSet, mem::take};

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
