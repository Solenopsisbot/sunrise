//! JSON integer conversion shared by loot codecs and their evaluators, and
//! the one `NumberProviders` evaluator both loot engines use.
//!
//! Vanilla 26.3 dispatches every number provider through
//! `ContextIntProviders` / `ContextFloatProviders`; a provider is a bare JSON
//! number (an inline `ConstantValue`) or an object whose `type` names one.
//! Evaluating a provider may draw randomness, so the draw order here is
//! vanilla's, byte for byte.

use super::types::{RollRandom, RuleMap};
use serde_json::Value;

/// Decode the signed 32-bit value used by `Codec.INT` and integer ranges.
///
/// The result is widened for JSON-facing integer/range callers. Integer tokens
/// retain their i64/u64 precision; floating representations are truncated and
/// narrowed modulo 2^32, rather than using Rust's saturating float cast. Decimal
/// information already lost by serde_json parsing is tracked in #2105.
pub fn int_value(number: &serde_json::Number) -> i64 {
    if let Some(value) = number.as_i64() {
        return i64::from(value as i32);
    }
    if let Some(value) = number.as_u64() {
        return i64::from(value as i32);
    }
    let bits = number.as_f64().unwrap_or(0.0).to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32 - 1023;
    if !(0..84).contains(&exponent) {
        return 0;
    }
    let significand = (bits & ((1_u64 << 52) - 1)) | (1_u64 << 52);
    let mut result = if exponent >= 52 {
        (significand as u32).wrapping_shl((exponent - 52) as u32)
    } else {
        (significand >> (52 - exponent)) as u32
    };
    if bits >> 63 != 0 {
        result = result.wrapping_neg();
    }
    i64::from(result as i32)
}

/// What a number provider reads of the roll besides randomness.
pub trait NumberContext {
    /// The roll's random, lent for one draw.
    fn random(&mut self) -> &mut dyn RollRandom;
    /// A condition nested in `conditional` or `number_dispatcher`, evaluated
    /// in the same roll and bindings.
    fn test_condition(&mut self, condition: &Value, bindings: Option<&RuleMap>) -> bool;
    /// `LootContextParams.ENCHANTMENT_LEVEL`; None when the roll has no such
    /// parameter, which reads as level 0.
    fn enchantment_level(&self) -> Option<i32> {
        None
    }
    /// `CommandStorage.get(storage)` then `path`'s single numeric tag, as
    /// Java's `Number.doubleValue`. Used by `storage` providers.
    fn storage_number(&self, storage: &str, path: &str) -> Option<f64> {
        let _ = (storage, path);
        None
    }
    /// `EnvironmentAttributeSystem.getValue` as an int.
    fn environment_attribute_int(&self, attribute: &str) -> Option<i32> {
        let _ = attribute;
        None
    }
    /// `EnvironmentAttributeSystem.getValue` as a float.
    fn environment_attribute_float(&self, attribute: &str) -> Option<f32> {
        let _ = attribute;
        None
    }
}

/// `ContextIntProvider.getInt`: the provider's value, 0 when its arithmetic
/// throws (`ArithmeticException` in vanilla).
pub fn int<C: NumberContext>(ctx: &mut C, value: &Value, bindings: Option<&RuleMap>) -> i32 {
    int_unsafe(ctx, value, bindings).unwrap_or(0)
}

/// `ContextFloatProvider.getFloat`: the provider's value, 0 when it is not
/// finite or its arithmetic throws (vanilla's `getFloat`).
pub fn float<C: NumberContext>(ctx: &mut C, value: &Value, bindings: Option<&RuleMap>) -> f32 {
    match float_unsafe(ctx, value, bindings) {
        Some(value) if value.is_finite() => value,
        _ => 0.0,
    }
}

/// `Mth.nextInt`.
fn next_int(random: &mut dyn RollRandom, min: i32, max: i32) -> i32 {
    if min >= max {
        min
    } else {
        random.next_int_bound(max - min + 1) + min
    }
}

/// `Mth.nextFloat`.
fn next_float(random: &mut dyn RollRandom, min: f32, max: f32) -> f32 {
    if min >= max {
        min
    } else {
        random.next_float() * (max - min) + min
    }
}

fn kind(value: &Value) -> &str {
    let kind = value["type"].as_str().unwrap_or("");
    kind.strip_prefix("minecraft:").unwrap_or(kind)
}

/// An object with no `type` is a range line, not a provider; a bare number is
/// an inline `ConstantValue`.
fn provider_kind(value: &Value) -> Option<&str> {
    value.as_object().map(|object| {
        if object.contains_key("type") {
            kind(value)
        } else {
            ""
        }
    })
}

/// `ContextIntProvider.getIntUnsafe`: None models `ArithmeticException`.
fn int_unsafe<C: NumberContext>(
    ctx: &mut C,
    value: &Value,
    bindings: Option<&RuleMap>,
) -> Option<i32> {
    if let Some(number) = value.as_number() {
        return Some(int_value(number) as i32);
    }
    let Some(kind) = provider_kind(value) else {
        return Some(0);
    };
    Some(match kind {
        "" => 0,
        "constant" => int_unsafe(ctx, &value["value"], bindings)?,
        "uniform" => {
            let min = int_unsafe(ctx, &value["min"], bindings)?;
            let max = int_unsafe(ctx, &value["max"], bindings)?;
            next_int(ctx.random(), min, max)
        }
        "binomial" => {
            let n = int_unsafe(ctx, &value["n"], bindings)?;
            let p = float_unsafe(ctx, &value["p"], bindings).filter(|p| p.is_finite())?;
            (0..n).filter(|_| ctx.random().next_float() < p).count() as i32
        }
        "add" => {
            let mut total = 0_i64;
            for input in inputs(value) {
                total = total.checked_add(i64::from(int_unsafe(ctx, input, bindings)?))?;
            }
            i32::try_from(total).ok()?
        }
        "avg" => {
            let mut total = 0_i64;
            let mut count = 0_i64;
            for input in inputs(value) {
                total = total.checked_add(i64::from(int_unsafe(ctx, input, bindings)?))?;
                count += 1;
            }
            if count == 0 {
                return None;
            }
            i32::try_from(total / count).ok()?
        }
        "min" => {
            let mut result = i32::MAX;
            for input in inputs(value) {
                result = result.min(int_unsafe(ctx, input, bindings)?);
            }
            result
        }
        "max" => {
            let mut result = i32::MIN;
            for input in inputs(value) {
                result = result.max(int_unsafe(ctx, input, bindings)?);
            }
            result
        }
        "mul" => {
            let mut total = 1_i64;
            for input in inputs(value) {
                total = total.checked_mul(i64::from(int_unsafe(ctx, input, bindings)?))?;
            }
            i32::try_from(total).ok()?
        }
        "sub" => int_unsafe(ctx, &value["left"], bindings)?.checked_sub(int_unsafe(
            ctx,
            &value["right"],
            bindings,
        )?)?,
        "div" => {
            let left = int_unsafe(ctx, &value["left"], bindings)?;
            let right = int_unsafe(ctx, &value["right"], bindings)?;
            if right == 0 {
                return None;
            }
            // Java's `int` division wraps Integer.MIN_VALUE / -1.
            left.wrapping_div(right)
        }
        "mod" => {
            let left = int_unsafe(ctx, &value["left"], bindings)?;
            let right = int_unsafe(ctx, &value["right"], bindings)?;
            if right == 0 {
                return None;
            }
            left.wrapping_rem(right)
        }
        "floor_div" => {
            let left = int_unsafe(ctx, &value["left"], bindings)?;
            let right = int_unsafe(ctx, &value["right"], bindings)?;
            if right == 0 || (left == i32::MIN && right == -1) {
                return None;
            }
            left.div_euclid(right)
        }
        "floor_mod" => {
            let left = int_unsafe(ctx, &value["left"], bindings)?;
            let right = int_unsafe(ctx, &value["right"], bindings)?;
            if right == 0 {
                return None;
            }
            left.rem_euclid(right)
        }
        "negate" => int_unsafe(ctx, &value["input"], bindings)?.checked_neg()?,
        "abs" => int_unsafe(ctx, &value["input"], bindings)?.checked_abs()?,
        "pow" => {
            let base = int_unsafe(ctx, &value["base"], bindings)?;
            let exponent = int_unsafe(ctx, &value["exponent"], bindings)?;
            if exponent < 0 || (base == 0 && exponent == 0) {
                return None;
            }
            base.checked_pow(exponent as u32)?
        }
        "from_float" => float_to_int(float_unsafe(ctx, &value["input"], bindings)?)?,
        "conditional" => {
            if ctx.test_condition(&value["condition"], bindings) {
                int_unsafe(ctx, &value["on_true"], bindings)?
            } else {
                int_unsafe(ctx, &value["on_false"], bindings)?
            }
        }
        "number_dispatcher" => {
            let mut picked = &value["default"];
            for case in value["cases"].as_array().into_iter().flatten() {
                if ctx.test_condition(&case["condition"], bindings) {
                    picked = &case["value"];
                    break;
                }
            }
            int_unsafe(ctx, picked, bindings)?
        }
        "weighted_list" => {
            let data = weighted(ctx, &value["distribution"])?;
            int_unsafe(ctx, data, bindings)?
        }
        "storage" => match ctx.storage_number(
            value["storage"].as_str().unwrap_or(""),
            value["path"].as_str().unwrap_or(""),
        ) {
            Some(number) => number as i32,
            None => int_unsafe(ctx, &value["fallback"], bindings)?,
        },
        // No scoreboard in the roll: every storage context that lacks one
        // reads the fallback.
        "score" => int_unsafe(ctx, &value["fallback"], bindings)?,
        "environment_attribute" => ctx
            .environment_attribute_int(value["attribute"].as_str().unwrap_or(""))
            .unwrap_or(0),
        // An unknown type reads 0, as vanilla's dispatch does.
        _ => 0,
    })
}

/// `ContextFloatProvider.getFloatUnsafe`: None models `ArithmeticException`.
fn float_unsafe<C: NumberContext>(
    ctx: &mut C,
    value: &Value,
    bindings: Option<&RuleMap>,
) -> Option<f32> {
    if let Some(number) = value.as_number() {
        return Some(number.as_f64().unwrap_or(0.0) as f32);
    }
    let Some(kind) = provider_kind(value) else {
        return Some(0.0);
    };
    Some(match kind {
        "" => 0.0,
        "constant" => float_unsafe(ctx, &value["value"], bindings)?,
        "uniform" => {
            let min = float_unsafe(ctx, &value["min"], bindings)?;
            let max = float_unsafe(ctx, &value["max"], bindings)?;
            next_float(ctx.random(), min, max)
        }
        "add" => {
            let mut total = 0.0_f32;
            for input in inputs(value) {
                total += float_unsafe(ctx, input, bindings)?;
            }
            total
        }
        "avg" => {
            let mut total = 0.0_f32;
            let mut count = 0_i32;
            for input in inputs(value) {
                total += float_unsafe(ctx, input, bindings)?;
                count += 1;
            }
            total / count as f32
        }
        "min" => {
            let mut result = f32::MAX;
            for input in inputs(value) {
                result = sunrise_core::jmath::min_f32(result, float_unsafe(ctx, input, bindings)?);
            }
            result
        }
        "max" => {
            let mut result = -f32::MAX;
            for input in inputs(value) {
                result = max_f32(result, float_unsafe(ctx, input, bindings)?);
            }
            result
        }
        "mul" => {
            let mut total = 1.0_f32;
            for input in inputs(value) {
                total *= float_unsafe(ctx, input, bindings)?;
            }
            total
        }
        "sub" => {
            float_unsafe(ctx, &value["left"], bindings)?
                - float_unsafe(ctx, &value["right"], bindings)?
        }
        "div" => {
            float_unsafe(ctx, &value["left"], bindings)?
                / float_unsafe(ctx, &value["right"], bindings)?
        }
        // The codec evaluates the divisor first.
        "mod" => {
            let right = float_unsafe(ctx, &value["right"], bindings)?;
            if right == 0.0 {
                f32::NAN
            } else {
                float_unsafe(ctx, &value["left"], bindings)? % right
            }
        }
        "negate" => -float_unsafe(ctx, &value["input"], bindings)?,
        "abs" => float_unsafe(ctx, &value["input"], bindings)?.abs(),
        "pow" => {
            let base = float_unsafe(ctx, &value["base"], bindings)?;
            let exponent = float_unsafe(ctx, &value["exponent"], bindings)?;
            if base == 0.0 && exponent == 0.0 {
                f32::NAN
            } else {
                sunrise_core::jmath::pow(f64::from(base), f64::from(exponent)) as f32
            }
        }
        "from_int" => int_unsafe(ctx, &value["input"], bindings)? as f32,
        "floor" => (f64::from(float_unsafe(ctx, &value["input"], bindings)?)).floor() as f32,
        "ceil" => sunrise_core::mth::ceil_f32(float_unsafe(ctx, &value["input"], bindings)?) as f32,
        "round" => {
            sunrise_core::jmath::round_f32(float_unsafe(ctx, &value["input"], bindings)?) as f32
        }
        "sqrt" => (f64::from(float_unsafe(ctx, &value["input"], bindings)?)).sqrt() as f32,
        "sin" => sunrise_core::geometry::trig::sin(f64::from(float_unsafe(
            ctx,
            &value["input"],
            bindings,
        )?)),
        "cos" => sunrise_core::geometry::trig::cos(f64::from(float_unsafe(
            ctx,
            &value["input"],
            bindings,
        )?)),
        "truncate" => {
            let input = float_unsafe(ctx, &value["input"], bindings)?;
            if input > 0.0 {
                (f64::from(input)).floor() as f32
            } else {
                (f64::from(input)).ceil() as f32
            }
        }
        "length" => {
            let mut squares = 0.0_f32;
            for input in inputs(value) {
                let value = float_unsafe(ctx, input, bindings)?;
                squares += value * value;
            }
            (f64::from(squares)).sqrt() as f32
        }
        "enchantment_level" => {
            super::level_value(&value["amount"], ctx.enchantment_level().unwrap_or(0))
        }
        "conditional" => {
            if ctx.test_condition(&value["condition"], bindings) {
                float_unsafe(ctx, &value["on_true"], bindings)?
            } else {
                float_unsafe(ctx, &value["on_false"], bindings)?
            }
        }
        "number_dispatcher" => {
            let mut picked = &value["default"];
            for case in value["cases"].as_array().into_iter().flatten() {
                if ctx.test_condition(&case["condition"], bindings) {
                    picked = &case["value"];
                    break;
                }
            }
            float_unsafe(ctx, picked, bindings)?
        }
        "weighted_list" => {
            let data = weighted(ctx, &value["distribution"])?;
            float_unsafe(ctx, data, bindings)?
        }
        "storage" => match ctx.storage_number(
            value["storage"].as_str().unwrap_or(""),
            value["path"].as_str().unwrap_or(""),
        ) {
            Some(number) => number as f32,
            None => float_unsafe(ctx, &value["fallback"], bindings)?,
        },
        "environment_attribute" => ctx
            .environment_attribute_float(value["attribute"].as_str().unwrap_or(""))
            .unwrap_or(0.0),
        // An unknown type reads 0, as vanilla's dispatch does.
        _ => 0.0,
    })
}

fn inputs(value: &Value) -> impl Iterator<Item = &Value> {
    value["inputs"].as_array().into_iter().flatten()
}

/// `Math.max(float, float)`: NaN propagates, and positive zero beats negative
/// zero.
fn max_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == 0.0 && b == 0.0 {
        f32::from_bits(a.to_bits() & b.to_bits())
    } else {
        a.max(b)
    }
}

/// `ContextIntProvider.floatToIntSafe`: non-finite values throw, finite ones
/// truncate toward zero and must fit an `int`.
fn float_to_int(value: f32) -> Option<i32> {
    if !value.is_finite() {
        return None;
    }
    let wide = f64::from(value) as i64;
    i32::try_from(wide).ok()
}

/// `WeightedList.getRandomOrThrow`: draw one `data` entry by weight.
fn weighted<'v>(ctx: &mut dyn NumberContext, distribution: &'v Value) -> Option<&'v Value> {
    let entries = distribution.as_array()?;
    let total: i32 = entries
        .iter()
        .map(|entry| entry["weight"].as_i64().unwrap_or(1))
        .try_fold(0_i32, |total, weight| {
            total.checked_add(i32::try_from(weight).ok()?)
        })?;
    if total <= 0 {
        return None;
    }
    let mut pick = ctx.random().next_int_bound(total);
    for entry in entries {
        pick -= i32::try_from(entry["weight"].as_i64().unwrap_or(1)).ok()?;
        if pick < 0 {
            return Some(&entry["data"]);
        }
    }
    None
}

/// `CommandStorage.get(storage)` then `path`'s single numeric tag, read as
/// `Number.doubleValue`.
pub fn storage_number(place: Option<&super::LootPlace>, storage: &str, path: &str) -> Option<f64> {
    let data = place?.storage.as_ref()?;
    let (namespace, name) = storage.split_once(':').unwrap_or(("minecraft", storage));
    let root = data.get(namespace)?.get(name)?;
    let nbt_path = crate::nbt_path::NbtPath::parse(path).ok()?;
    let tags = nbt_path.get(root).ok()?;
    if tags.len() != 1 {
        return None;
    }
    Some(match &tags[0] {
        sunrise_core::nbt::Tag::Byte(value) => f64::from(*value),
        sunrise_core::nbt::Tag::Short(value) => f64::from(*value),
        sunrise_core::nbt::Tag::Int(value) => f64::from(*value),
        sunrise_core::nbt::Tag::Long(value) => *value as f64,
        sunrise_core::nbt::Tag::Float(value) => f64::from(f32::from_bits(*value)),
        sunrise_core::nbt::Tag::Double(value) => f64::from_bits(*value),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sunrise_core::random::LegacyRandom;

    struct TestContext {
        random: LegacyRandom,
    }

    impl NumberContext for TestContext {
        fn random(&mut self) -> &mut dyn RollRandom {
            &mut self.random
        }

        fn test_condition(&mut self, _condition: &Value, _bindings: Option<&RuleMap>) -> bool {
            false
        }

        fn enchantment_level(&self) -> Option<i32> {
            Some(3)
        }

        fn storage_number(&self, storage: &str, path: &str) -> Option<f64> {
            (storage == "test:cache" && path == "value").then_some(7.0)
        }
    }

    impl super::super::condition::ConditionContext for TestContext {
        fn random_chance_with_enchanted_bonus(&mut self, _condition: &Value) -> bool {
            false
        }

        fn registered_condition(
            &mut self,
            _bindings: Option<&RuleMap>,
            _kind: &str,
            _condition: &Value,
        ) -> bool {
            false
        }
    }

    fn evaluate(value: Value) -> i32 {
        let mut ctx = TestContext {
            random: LegacyRandom::new(1),
        };
        int(&mut ctx, &value, None)
    }

    #[test]
    fn constants_and_aggregates_read_like_vanilla() {
        assert_eq!(evaluate(json!(7)), 7);
        assert_eq!(
            evaluate(json!({"type": "minecraft:constant", "value": 4})),
            4
        );
        // `add` is 26.3's Sum: the inputs in order, in a long, then narrowed.
        assert_eq!(
            evaluate(json!({"type": "minecraft:add", "inputs": [1, 2, 3]})),
            6
        );
        assert_eq!(
            evaluate(json!({"type": "minecraft:mul", "inputs": [2, 3, 4]})),
            24
        );
        assert_eq!(
            evaluate(json!({"type": "minecraft:add", "inputs": [2147483647, 1]})),
            0
        );
    }

    #[test]
    fn enchantment_level_reads_the_context_parameter() {
        // `EnchantmentLevelProvider` reads `LootContextParams.ENCHANTMENT_LEVEL`
        // (3 here) and applies `LevelBasedValue.calculate`:
        // linear `base + per_level_above_first * (level - 1)`.
        let mut ctx = TestContext {
            random: LegacyRandom::new(1),
        };
        let amount = json!({
            "type": "minecraft:linear",
            "base": 2.0,
            "per_level_above_first": 4.0
        });
        assert_eq!(
            float(
                &mut ctx,
                &json!({"type": "minecraft:enchantment_level", "amount": amount}),
                None,
            ),
            10.0
        );
    }

    #[test]
    fn storage_reads_its_access_and_falls_back_when_absent() {
        let mut ctx = TestContext {
            random: LegacyRandom::new(1),
        };
        assert_eq!(
            int(
                &mut ctx,
                &json!({"type": "minecraft:storage", "storage": "test:cache", "path": "value"}),
                None,
            ),
            7
        );
        assert_eq!(
            int(
                &mut ctx,
                &json!({
                    "type": "minecraft:storage",
                    "storage": "test:absent",
                    "path": "value",
                    "fallback": 3
                }),
                None,
            ),
            3
        );
    }

    #[test]
    fn a_range_line_reads_both_bounds_as_number_providers() {
        // `IntRangePredicate.Line` evaluates `min` then `max`, short-circuiting
        // the max when the min already fails.
        let mut ctx = TestContext {
            random: LegacyRandom::new(1),
        };
        assert!(super::super::condition::int_in_range(
            &mut ctx,
            &json!({
                "min": {"type": "minecraft:constant", "value": 5},
                "max": {"type": "minecraft:constant", "value": 10}
            }),
            7,
            None
        ));
        assert!(!super::super::condition::int_in_range(
            &mut ctx,
            &json!({"min": {"type": "minecraft:constant", "value": 5}}),
            4,
            None
        ));
    }

    #[test]
    fn json_int_conversion_pins_controls_and_issue_2105_precision_gaps() {
        // Independent values from the #2105 probe table. The known-gap rows
        // deliberately pin today's representation, not an unimplemented fix. A row whose float
        // parse rounds differently with serde_json's `float_roundtrip` (on in the workspace build,
        // off in this crate's own) is left out: "9007199254740993.0" reads 2 or 0 by build.
        for (token, expected) in [
            ("2.0", 2),
            ("1e1", 10),
            ("1.9", 1),
            ("-1.9", -1),
            ("4294967297", 1),
            ("9007199254740993", 1),
            ("9007199254740995.0", 4), // #2105: Java gives 3.
            ("1e20", 1661992960),
            ("-1e20", -1661992960),
            ("18446744073709551616", 0),
            ("18446744073709551617", 0),   // #2105: Java gives 1.
            ("18446744073709551615.0", 0), // #2105: Java gives -1.
            ("1.9999999999999999999", 2),  // #2105: Java gives 1.
        ] {
            let number: serde_json::Number = serde_json::from_str(token).unwrap();
            assert_eq!(int_value(&number), expected, "{token}; see #2105");
        }
    }
}
