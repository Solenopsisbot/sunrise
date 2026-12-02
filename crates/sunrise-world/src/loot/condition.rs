//! The one loot-condition evaluator both engines use.
//!
//! Each engine supplies the parameters it has (a block state, a tool, an
//! explosion radius, a level, the scoreboard) through [`ConditionContext`];
//! the dispatch over `LootItemConditionTypes` and the range semantics are
//! shared. Numbers and their draw order come from [`super::number`].

use super::number::{self, NumberContext};
use super::types::RuleMap;
use serde_json::Value;

/// What a condition reads of the roll besides randomness and number providers.
pub trait ConditionContext: NumberContext {
    /// `LootItemCondition.test` for a condition kind that only the engine's
    /// registry can answer (NeoForge's `neoforge:*`).
    fn stock(&mut self, condition: &Value) -> Option<bool> {
        let _ = condition;
        None
    }
    /// A `Registries.PREDICATE` id named by a condition string.
    fn named(&mut self, id: &str) -> bool {
        let _ = id;
        false
    }
    /// Recursion through a nested condition (one arm of `all_of`, ...).
    fn sub(&mut self, nested: &Value, bindings: Option<&RuleMap>) -> bool
    where
        Self: Sized,
    {
        condition(self, nested, bindings)
    }
    fn entity_properties(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn killed_by_player(&mut self) -> bool {
        false
    }
    fn attacker_level(&mut self, enchantment: &str) -> i32 {
        let _ = enchantment;
        0
    }
    fn bonus_level(&mut self, enchantment: &str) -> i32 {
        let _ = enchantment;
        0
    }
    /// `LootItemRandomChanceWithEnchantedBonusCondition`: the context's own
    /// `LevelBasedValue`, since the two engines carry different tables.
    fn random_chance_with_enchanted_bonus(&mut self, condition: &Value) -> bool;
    fn damage_source_properties(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn weather_check(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    /// The level's clock total in ticks, already reduced by the condition's
    /// period.
    fn time_ticks(&self, condition: &Value) -> Option<i64> {
        let _ = condition;
        None
    }
    fn location_check(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn block_state_property(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn match_block(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn match_tool(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn table_bonus(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn survives_explosion(&mut self) -> bool {
        false
    }
    fn entity_scores(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn enchantment_active_check(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn environment_attribute_check(&mut self, condition: &Value) -> bool {
        let _ = condition;
        false
    }
    fn registered_condition(
        &mut self,
        bindings: Option<&RuleMap>,
        kind: &str,
        condition: &Value,
    ) -> bool;

    fn time_check(&mut self, condition: &Value, bindings: Option<&RuleMap>) -> bool
    where
        Self: Sized,
    {
        let Some(time) = self.time_ticks(condition) else {
            return false;
        };
        // TimeCheck casts the clock's long to an int (`l2i`).
        int_in_range(self, &condition["value"], time as i32, bindings)
    }
}

/// A range predicate written as `{min?, max?}`, not as a single provider.
pub fn is_line(range: &Value) -> bool {
    range.as_object().is_some_and(|o| !o.contains_key("type"))
}

/// A line with neither bound.
pub fn is_open_range(range: &Value) -> bool {
    is_line(range) && range["min"].is_null() && range["max"].is_null()
}

/// `IntRangePredicate.test`: a bare provider is a point, an object with no
/// `type` a line whose bounds are providers read lowest first.
pub fn int_in_range<C: ConditionContext>(
    ctx: &mut C,
    range: &Value,
    input: i32,
    bindings: Option<&RuleMap>,
) -> bool {
    if is_line(range) {
        (range["min"].is_null() || input >= number::int(ctx, &range["min"], bindings))
            && (range["max"].is_null() || input <= number::int(ctx, &range["max"], bindings))
    } else {
        input == number::int(ctx, range, bindings)
    }
}

/// `FloatRangePredicate.test`, as [`int_in_range`].
pub fn float_in_range<C: ConditionContext>(
    ctx: &mut C,
    range: &Value,
    input: f32,
    bindings: Option<&RuleMap>,
) -> bool {
    if is_line(range) {
        (range["min"].is_null() || input >= number::float(ctx, &range["min"], bindings))
            && (range["max"].is_null() || input <= number::float(ctx, &range["max"], bindings))
    } else {
        input == number::float(ctx, range, bindings)
    }
}

fn kind(value: &Value) -> &str {
    let kind = value["type"].as_str().unwrap_or("");
    kind.strip_prefix("minecraft:").unwrap_or(kind)
}

/// `LootItemCondition.test`, dispatching every built-in condition type.
pub fn condition<C: ConditionContext>(
    ctx: &mut C,
    value: &Value,
    bindings: Option<&RuleMap>,
) -> bool {
    if let Some(holds) = ctx.stock(value) {
        return holds;
    }
    match value {
        Value::Null => true,
        Value::Array(list) => list.iter().all(|condition| ctx.sub(condition, bindings)),
        Value::String(id) => ctx.named(id),
        Value::Object(_) => match kind(value) {
            "inverted" => !ctx.sub(&value["term"], bindings),
            "all_of" => value["terms"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|condition| ctx.sub(condition, bindings)),
            "any_of" => value["terms"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|condition| ctx.sub(condition, bindings)),
            "entity_properties" => ctx.entity_properties(value),
            "killed_by_player" => ctx.killed_by_player(),
            "random_chance_with_enchanted_bonus" => ctx.random_chance_with_enchanted_bonus(value),
            "damage_source_properties" => ctx.damage_source_properties(value),
            "weather_check" => ctx.weather_check(value),
            "time_check" => ctx.time_check(value, bindings),
            "int_value_check" => {
                let range = &value["test"];
                if is_open_range(range) {
                    return true;
                }
                let input = number::int(ctx, &value["value"], bindings);
                int_in_range(ctx, range, input, bindings)
            }
            "float_value_check" => {
                let range = &value["test"];
                if is_open_range(range) {
                    return true;
                }
                let input = number::float(ctx, &value["value"], bindings);
                float_in_range(ctx, range, input, bindings)
            }
            // The chance provider is read before the draw.
            "random_chance" => {
                let chance = number::float(ctx, &value["chance"], bindings);
                ctx.random().next_float() < chance
            }
            "location_check" => ctx.location_check(value),
            "match_block" => ctx.match_block(value),
            "match_tool" => ctx.match_tool(value),
            "table_bonus" => ctx.table_bonus(value),
            "survives_explosion" => ctx.survives_explosion(),
            "entity_scores" => ctx.entity_scores(value),
            "enchantment_active_check" => ctx.enchantment_active_check(value),
            "environment_attribute_check" => ctx.environment_attribute_check(value),
            // A registered condition answers in the current roll's order.
            kind if kind.contains(':') && !kind.starts_with("minecraft:") => {
                ctx.registered_condition(bindings, kind, value)
            }
            // An unknown type fails.
            _ => false,
        },
        _ => false,
    }
}
