//! Effect Part registration and paired engine dispatch.
pub use parts::{MobEffectAttributeModifier, MobEffectDefinition, MobEffectPartError};
mod __private {
    pub use crate::parts::{
        MobEffectDeclaration, dispatch_mob_effect_tick, effect_key_listens,
        mob_effect_declarations, validate_effect_part_owners,
    };
}
