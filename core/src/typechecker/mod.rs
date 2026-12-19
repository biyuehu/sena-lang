//! System Fω type checker — extends λ2 with kinds, type-level lambdas,
//! ADTs/GADTs, mutual recursion, alias transparency, and exhaustive `Case`.

#![allow(dead_code)]

mod ast;
mod infer;
mod interpreter;
mod registry;
mod types;

pub use ast::{Expr, Literal, Pattern, Statement};
pub use infer::TypeChecker;
pub use interpreter::Interpreter;
pub use registry::{KindEnv, TypeDecl, TypeEnv, TypeRegistry};
pub use types::{Kind, Type};

#[cfg(test)]
mod tests;
