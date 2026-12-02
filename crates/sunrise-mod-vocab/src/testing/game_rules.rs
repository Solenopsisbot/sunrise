//! The level fake's game rules: vanilla's defaults in one table, the reads over it, and the
//! write the journal puts back.
use super::level::FakeLevel;
use crate::content::game_rules::{vanilla_rule, VanillaGameRule};
use crate::{GameRuleDecl, GameRuleDefault, GameRuleValue, LevelReadError, LevelRef};

/// What a rule accepts: its kind, its default and, for an integer rule, its range.
#[derive(Clone, Copy)]
enum RuleShape {
    Bool(bool),
    Int { default: i32, min: i32, max: i32 },
}

impl RuleShape {
    fn of_vanilla(rule: &VanillaGameRule) -> Self {
        match rule.default {
            GameRuleValue::Bool(default) => Self::Bool(default),
            GameRuleValue::Int(default) => Self::Int {
                default,
                min: rule.min,
                max: rule.max,
            },
        }
    }
    fn of_declared(rule: &GameRuleDecl) -> Self {
        match rule.default {
            GameRuleDefault::Bool(default) => Self::Bool(default),
            GameRuleDefault::Int { default, min, max } => Self::Int { default, min, max },
        }
    }
    fn value(&self) -> GameRuleValue {
        match *self {
            Self::Bool(default) => GameRuleValue::Bool(default),
            Self::Int { default, .. } => GameRuleValue::Int(default),
        }
    }
    /// Whether `value` is this rule's kind and, for an integer rule, within its range, as
    /// `/gamerule` asks.
    fn accepts(&self, value: GameRuleValue) -> bool {
        match (*self, value) {
            (Self::Bool(_), GameRuleValue::Bool(_)) => true,
            (Self::Int { min, max, .. }, GameRuleValue::Int(value)) => (min..=max).contains(&value),
            _ => false,
        }
    }
}

/// The id `rule` names: a vanilla rule's, or one this load's mods declared.
fn known_rule(rule: &str) -> Option<&'static str> {
    if let Some(vanilla) = vanilla_rule(rule) {
        return Some(vanilla.id);
    }
    declared_rule(rule).map(|declared| declared.name.as_str())
}

/// The rule this load's mods declared as `name` (`test:active`).
fn declared_rule(name: &str) -> Option<&'static GameRuleDecl> {
    crate::parts::game_rules()
        .iter()
        .find(|declared| declared.name == name)
}

/// The shape of the rule `id` names, vanilla's or a declared one's.
fn rule_shape(id: &str) -> Option<RuleShape> {
    vanilla_rule(id)
        .map(RuleShape::of_vanilla)
        .or_else(|| declared_rule(id).map(RuleShape::of_declared))
}

impl FakeLevel {
    /// Rule `rule` (`minecraft:keep_inventory` or `keep_inventory`) of this level, as
    /// [`LevelRef::game_rule`](crate::LevelRef::game_rule) answers it: `Ok(None)` for a rule the
    /// fake does not know, `Stale` for the handle of another level.
    pub(super) fn game_rule(
        &self,
        level: LevelRef,
        rule: &str,
    ) -> Result<Option<GameRuleValue>, LevelReadError> {
        let rules = self.rules(level)?;
        let Some(id) = known_rule(rule) else {
            return Ok(None);
        };
        match rules.get(id) {
            Some(value) => Ok(Some(*value)),
            None => Ok(rule_shape(id).map(|shape| shape.value())),
        }
    }

    /// Every rule this level has with its value, by `minecraft:` id, in registration order:
    /// vanilla's rules and then the ones this load's mods declared, as
    /// [`LevelRef::visit_game_rules`](crate::LevelRef::visit_game_rules) visits them.
    pub(super) fn visit_game_rules(
        &self,
        level: LevelRef,
        visit: &mut dyn FnMut(&str, GameRuleValue) -> core::ops::ControlFlow<()>,
    ) -> Result<core::ops::ControlFlow<()>, LevelReadError> {
        let rules = self.rules(level)?;
        let vanilla = crate::content::game_rules::VANILLA_GAME_RULES
            .iter()
            .map(|known| (known.id, RuleShape::of_vanilla(known).value()));
        let declared = crate::parts::game_rules().iter().map(|declared| {
            (
                declared.name.as_str(),
                RuleShape::of_declared(declared).value(),
            )
        });
        for (id, default) in vanilla.chain(declared) {
            let value = rules.get(id).copied().unwrap_or(default);
            if visit(id, value).is_break() {
                return Ok(core::ops::ControlFlow::Break(()));
            }
        }
        Ok(core::ops::ControlFlow::Continue(()))
    }

    /// The declared boolean rule `key` names, as
    /// [`LevelRef::game_rule_bool`](crate::LevelRef::game_rule_bool) reads it: `None` for a rule
    /// of the other kind, an uninstalled key and the handle of another level.
    pub(super) fn game_rule_bool(
        &self,
        level: LevelRef,
        key: crate::BoolGameRuleKey,
    ) -> Option<bool> {
        let rule = crate::__private::game_rule_bool_slot(key)
            .and_then(crate::parts::declared_game_rule)?;
        match self.game_rule(level, &rule.name).ok()?? {
            GameRuleValue::Bool(value) => Some(value),
            _ => None,
        }
    }

    /// The declared integer rule `key` names, as
    /// [`LevelRef::game_rule_int`](crate::LevelRef::game_rule_int) reads it.
    pub(super) fn game_rule_int(&self, level: LevelRef, key: crate::IntGameRuleKey) -> Option<i32> {
        let rule =
            crate::__private::game_rule_int_slot(key).and_then(crate::parts::declared_game_rule)?;
        match self.game_rule(level, &rule.name).ok()?? {
            GameRuleValue::Int(value) => Some(value),
            _ => None,
        }
    }

    /// Sets rule `rule` to `value` in this level's table, as
    /// [`LevelRef::set_game_rule`](crate::LevelRef::set_game_rule) does: `false` for a rule the
    /// fake does not know, a value of the other kind or outside the rule's range, and the handle
    /// of another level. True also when the rule already had the value.
    pub(super) fn set_game_rule(
        &mut self,
        level: LevelRef,
        rule: &str,
        value: GameRuleValue,
    ) -> bool {
        let Some(id) = known_rule(rule) else {
            return false;
        };
        let Some(shape) = rule_shape(id) else {
            return false;
        };
        if !shape.accepts(value) {
            return false;
        }
        let Ok(rules) = self.rules_mut(level) else {
            return false;
        };
        rules.insert(id, value);
        true
    }
}
