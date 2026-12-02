//! Exports of `crate::parts` items defined in `parts/living_entity_types.rs`.
pub use parts::{LivingEntityBase, LivingEntityRegistrationError, LivingEntityType};
mod __private {
    pub use crate::parts::{LivingEntityTypeDeclaration, living_entity_type_declarations};
}
