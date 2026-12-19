use super::{
  ast::{Expr, Literal, Pattern},
  registry::{KindEnv, TypeDecl, TypeEnv, TypeRegistry},
  types::{Kind, Type},
};
use std::{
  collections::{HashMap, HashSet},
  mem::take,
};

// Inference State
// ==============================================================================

pub(super) struct InferState {
  next_var: usize,
  next_skolem: usize,
  next_gen: usize,
  substitutions: HashMap<usize, Type>,
  pub(super) constraints: Vec<(Type, Type)>,
}

impl InferState {
  pub(super) fn new() -> Self {
    Self {
      next_var: 0,
      next_skolem: 0,
      next_gen: 0,
      substitutions: HashMap::new(),
      constraints: Vec::new(),
    }
  }

  pub(super) fn fresh_var(&mut self) -> Type {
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

  pub(super) fn push_constraint(&mut self, t1: Type, t2: Type) {
    self.constraints.push((t1, t2));
  }

  pub(super) fn apply_subs(&self, typ: &Type) -> Type {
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

  pub(super) fn instantiate(&mut self, typ: &Type) -> Type {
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
  pub(super) fn generalize(&mut self, typ: &Type, env_free: &HashSet<usize>) -> Type {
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

  pub(super) fn env_free_unification_vars(&self, env: &TypeEnv) -> HashSet<usize> {
    env
      .all_types()
      .iter()
      .flat_map(|typ| self.apply_subs(typ).free_unification_vars())
      .collect()
  }

  // ── Unification ──────────────────────────────────────────────────────────

  pub(super) fn unify(
    &mut self,
    t1: &Type,
    t2: &Type,
    registry: &TypeRegistry,
  ) -> Result<(), String> {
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

  pub(super) fn solve_constraints(&mut self, registry: &TypeRegistry) -> Result<(), String> {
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

  pub(super) fn infer(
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
