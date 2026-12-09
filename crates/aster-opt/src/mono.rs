//! Monomorphization report.
//!
//! Generic instantiation is performed by the type checker, because it is the
//! phase that has enough information to infer and check type arguments. This
//! module makes the resulting instance set explicit for tooling and reports.

use aster_types::typed::TypedProgram;

#[derive(Clone, Debug, Default)]
pub struct MonoReport {
    pub functions: usize,
    pub instances: usize,
    pub struct_instances: usize,
    pub enum_instances: usize,
}

pub fn report(program: &TypedProgram) -> MonoReport {
    MonoReport {
        functions: program.funcs.len(),
        instances: program.funcs.iter().filter(|f| f.key.contains('$')).count(),
        struct_instances: program.structs.len(),
        enum_instances: program.enums.len(),
    }
}
