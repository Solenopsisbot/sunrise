//! What a vanilla codec still reads of an item component with an unreadable part: that part is left out, and the rest stays.
use super::args::Registries;
use super::block_fields::{bees, duplicate, entity_data, patterns, profile, sherds, template};
use super::codec::{get, no_key, not_map, snbt};
use super::item_tests::{
    COMPONENTS, Check, Test, all, either, element, entries, entry, flag, identifier_of, item, key,
    list, names, number, one_of, parts, record, refuse, string, text,
};
use sunrise_core::java_number::float_to_string;
use sunrise_core::nbt::{Compound, Tag, numeric_int};
use sunrise_world::datafix::dynamic::as_number;

/// The component `id` as its codec reads `t`, or `None` for a component that is read whole or not at all.
pub(super) fn read(id: &str, t: &Tag, reg: &Registries) -> Option<Check> {
    let list = |test: Test| list(t, test);
    let optional = |fields: &[(&str, Test)]| fields_of(t, &[], fields);
    let of = |registry: &'static str| move |t: &Tag| names(t, reg, registry);
    Some(match id.strip_prefix("minecraft:")? {
        "enchantments" | "stored_enchantments" => enchantments(t, reg),
        "custom_name" | "item_name" => text(t),
        "lore" => list(&text),
        "attribute_modifiers" => list(&|t| attribute_modifier(t, reg)),
        "can_break" | "can_place_on" => {
            let one = |t: &Tag| block_predicate(t, reg);
            either(list(&one), || one(t))
        }
        "bundle_contents" | "charged_projectiles" => list(&|t| template(t, reg)),
        "use_remainder" => template(t, reg),
        "container" => list(&|t| {
            let slot = |t: &Tag| outside(t, 0, 255);
            record(t, true, &[("slot", &slot), ("item", &|t| template(t, reg))])
        }),
        "potion_contents" => {
            let effects = |t: &Tag| self::list(t, &|t| effect(t, reg));
            let potion = |t: &Tag| registered(t, reg, "minecraft:potion");
            let whole = optional(&[
                ("potion", &potion),
                ("custom_color", &number),
                ("custom_effects", &effects),
                ("custom_name", &string),
            ]);
            either(whole, || {
                Ok(Tag::Compound(Compound::from_iter([(
                    "potion".into(),
                    potion(t)?,
                )])))
            })
        }
        "suspicious_stew_effects" => list(&|t| {
            let id = |t: &Tag| registered(t, reg, "minecraft:mob_effect");
            // An unreadable duration is the usual one, without an error.
            let duration = |t: &Tag| Ok(number(t).unwrap_or(Tag::Int(160)));
            fields_of(t, &[("id", &id)], &[("duration", &duration)])
        }),
        "writable_book_content" => {
            optional(&[("pages", &|t| self::list(t, &|t| filterable(t, &string)))])
        }
        "written_book_content" => {
            let title = |t: &Tag| filterable(t, &string);
            let pages = |t: &Tag| self::list(t, &|t| filterable(t, &text));
            let rest: &[(&str, Test)] = &[
                ("generation", &|t| within(t, 0, 3)),
                ("pages", &pages),
                ("resolved", &flag),
            ];
            fields_of(t, &[("title", &title), ("author", &string)], rest)
        }
        "firework_explosion" => explosion(t),
        "fireworks" => optional(&[
            ("flight_duration", &number),
            ("explosions", &|t| self::list(t, &explosion)),
        ]),
        "banner_patterns" => patterns(t, reg),
        "recipes" => list(&identifier_of),
        "pot_decorations" => sherds(t, reg),
        "bees" => bees(t, reg),
        "lock" => item(t, reg),
        "profile" => profile(t),
        "custom_model_data" => optional(&[
            ("floats", &|t| self::list(t, &number)),
            ("flags", &|t| self::list(t, &flag)),
            ("strings", &|t| self::list(t, &string)),
            ("colors", &|t| self::list(t, &color)),
        ]),
        "dyed_color" => color(t),
        "tooltip_display" => optional(&[
            ("hide_tooltip", &flag),
            ("hidden_components", &|t| {
                self::list(t, &|t| registered(t, reg, COMPONENTS))
            }),
        ]),
        "trim" => record(
            t,
            true,
            &[
                ("material", &|t| holder(t, reg, "minecraft:trim_material")),
                ("pattern", &|t| holder(t, reg, "minecraft:trim_pattern")),
            ],
        ),
        "jukebox_playable" => holder(t, reg, "minecraft:jukebox_song"),
        "instrument" => holder(t, reg, "minecraft:instrument"),
        "food" => fields_of(
            t,
            &[("nutrition", &non_negative), ("saturation", &number)],
            &[("can_always_eat", &flag)],
        ),
        "tool" => {
            let rule = |t: &Tag| {
                fields_of(
                    t,
                    &[("blocks", &of("minecraft:block"))],
                    &[("speed", &above_zero), ("correct_for_drops", &flag)],
                )
            };
            fields_of(
                t,
                &[("rules", &|t| self::list(t, &rule))],
                &[
                    ("default_mining_speed", &number),
                    ("damage_per_block", &non_negative),
                    ("can_destroy_blocks_in_creative", &flag),
                ],
            )
        }
        "consumable" => optional(&[
            ("consume_seconds", &from_zero),
            ("animation", &|t| one_of(t, &ANIMATIONS)),
            ("has_consume_particles", &flag),
            ("on_consume_effects", &|t| {
                self::list(t, &|t| consume_effect(t, reg))
            }),
        ]),
        "death_protection" => optional(&[("death_effects", &|t| {
            self::list(t, &|t| consume_effect(t, reg))
        })]),
        "equippable" => {
            let rest: &[(&str, Test)] = &[
                ("asset_id", &identifier_of),
                ("camera_overlay", &identifier_of),
                ("allowed_entities", &of("minecraft:entity_type")),
                ("dispensable", &flag),
                ("swappable", &flag),
                ("damage_on_hurt", &flag),
                ("equip_on_interact", &flag),
                ("can_be_sheared", &flag),
            ];
            fields_of(t, &[("slot", &|t| one_of(t, &SLOTS))], rest)
        }
        "use_cooldown" => fields_of(
            t,
            &[("seconds", &above_zero)],
            &[("cooldown_group", &identifier_of)],
        ),
        "weapon" => optional(&[
            ("item_damage_per_attack", &non_negative),
            ("disable_blocking_for_seconds", &from_zero),
        ]),
        "blocks_attacks" => {
            let reduction = |t: &Tag| {
                fields_of(
                    t,
                    &[("base", &number), ("factor", &number)],
                    &[
                        ("type", &of("minecraft:damage_type")),
                        ("horizontal_blocking_angle", &above_zero),
                    ],
                )
            };
            let damage = |t: &Tag| {
                let fields: &[(&str, Test)] = &[
                    ("threshold", &from_zero),
                    ("base", &number),
                    ("factor", &number),
                ];
                record(t, true, fields)
            };
            optional(&[
                ("block_delay_seconds", &from_zero),
                ("disable_cooldown_scale", &from_zero),
                ("damage_reductions", &|t| self::list(t, &reduction)),
                ("item_damage", &damage),
            ])
        }
        "use_effects" => optional(&[
            ("can_sprint", &flag),
            ("interact_vibrations", &flag),
            ("speed_multiplier", &share),
        ]),
        "repairable" => record(t, true, &[("items", &of("minecraft:item"))]),
        "lodestone_tracker" => {
            let pos = |t: &Tag| super::block_fields::int_list(t, 3);
            let target = |t: &Tag| record(t, true, &[("dimension", &identifier_of), ("pos", &pos)]);
            optional(&[("target", &target), ("tracked", &flag)])
        }
        "container_loot" => fields_of(t, &[("loot_table", &identifier_of)], &[("seed", &number)]),
        "map_decorations" => entries(t, &|name, value| {
            let kind = |t: &Tag| registered(t, reg, "minecraft:map_decoration_type");
            let fields: &[(&str, Test)] = &[
                ("type", &kind),
                ("x", &number),
                ("z", &number),
                ("rotation", &number),
            ];
            entry(name.to_owned(), record(value, true, fields))
        }),
        "block_state" => entries(t, &|name, value| entry(name.to_owned(), string(value))),
        "debug_stick_state" => debug_stick(t, reg),
        "entity_data" => typed_data(t, reg, "minecraft:entity_type"),
        "block_entity_data" => typed_data(t, reg, "minecraft:block_entity_type"),
        "custom_data" | "bucket_entity_data" if !matches!(t, Tag::Compound(_) | Tag::String(_)) => {
            typed_data(t, reg, "")
        }
        _ => return None,
    })
}

const ANIMATIONS: [&str; 11] = [
    "none",
    "eat",
    "drink",
    "block",
    "bow",
    "trident",
    "crossbow",
    "spyglass",
    "toot_horn",
    "brush",
    "bundle",
];
const SLOTS: [&str; 8] = [
    "mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle",
];
const SLOT_GROUPS: [&str; 11] = [
    "any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor", "body",
    "saddle",
];

/// A record: without one of the `needed` fields nothing is left, and an unreadable one of the `rest` is left out. A field this
/// does not name stays as it is.
fn fields_of(t: &Tag, needed: &[(&str, Test)], rest: &[(&str, Test)]) -> Check {
    let Tag::Compound(map) = t else {
        return refuse(not_map(t));
    };
    let mut errors = Vec::new();
    let mut read = map.clone();
    let mut whole = true;
    for (index, (name, test)) in needed.iter().chain(rest).enumerate() {
        let needed = index < needed.len();
        match get(map, name) {
            Some(value) => {
                let (value, error) = parts(test(value));
                errors.extend(error);
                match value {
                    Some(value) => {
                        read.insert((*name).into(), value);
                    }
                    None => {
                        read.remove_str(name);
                        whole &= !needed;
                    }
                }
            }
            None if needed => {
                errors.push(no_key(name, t));
                whole = false;
            }
            None => {}
        }
    }
    match all(errors, Tag::Compound(read)) {
        Err(error) if !whole => refuse(error.message),
        check => check,
    }
}

/// An entry of a registry by its id, in the words of a registry that packs don't add to.
fn registered(t: &Tag, reg: &Registries, registry: &str) -> Check {
    let Tag::String(name) = string(t)? else {
        return refuse("Not a string");
    };
    match key(&name.to_string_lossy(), reg, registry) {
        Ok(id) => Ok(Tag::String(id.as_str().into())),
        Err(message) => refuse(message),
    }
}

/// An entry of a registry by its id, or one written in place, which is not looked into.
fn holder(t: &Tag, reg: &Registries, registry: &str) -> Check {
    match t {
        Tag::Compound(_) => Ok(t.clone()),
        _ => element(t, reg, registry),
    }
}

fn int(t: &Tag) -> Result<i32, super::item_tests::Refusal> {
    numeric_int(t).ok_or_else(|| super::item_tests::Refusal {
        message: "Not a number".into(),
        partial: None,
    })
}

fn non_negative(t: &Tag) -> Check {
    match int(t)? {
        n if n < 0 => refuse(format!("Value must be non-negative: {n}")),
        _ => Ok(t.clone()),
    }
}

fn within(t: &Tag, least: i32, most: i32) -> Check {
    match int(t)? {
        n if n < least || n > most => {
            refuse(format!("Value must be within range [{least};{most}]: {n}"))
        }
        _ => Ok(t.clone()),
    }
}

fn outside(t: &Tag, least: i32, most: i32) -> Check {
    match int(t)? {
        n if n < least || n > most => {
            refuse(format!("Value {n} outside of range [{least}:{most}]"))
        }
        _ => Ok(t.clone()),
    }
}

fn float(t: &Tag, wanted: &str, fits: impl Fn(f32) -> bool) -> Check {
    match as_number(t).map(|n| n.float_value()) {
        Some(n) if fits(n) => Ok(t.clone()),
        Some(n) => refuse(format!("Value must be {wanted}: {}", float_to_string(n))),
        None => refuse("Not a number"),
    }
}

/// A part of one.
fn share(t: &Tag) -> Check {
    match as_number(t).map(|n| n.float_value()) {
        Some(n) if (0.0..=1.0).contains(&n) => Ok(t.clone()),
        Some(n) => {
            let n = float_to_string(n);
            refuse(format!("Value {n} outside of range [0.0:1.0]"))
        }
        None => refuse("Not a number"),
    }
}

fn above_zero(t: &Tag) -> Check {
    float(t, "positive", |n| n > 0.0)
}

fn from_zero(t: &Tag) -> Check {
    float(t, "non-negative", |n| n >= 0.0)
}

/// A color as one number, or as a list of its red, green and blue.
fn color(t: &Tag) -> Check {
    either(number(t), || {
        let read = list(t, &number)?;
        match &read {
            Tag::List(parts) if parts.len() != 3 => refuse("Input is not a list of 3 elements"),
            _ => Ok(read),
        }
    })
}

fn enchantments(t: &Tag, reg: &Registries) -> Check {
    let seen = std::cell::RefCell::default();
    entries(t, &|name, value| {
        let mut errors = Vec::new();
        let level = outside(value, 1, 255).map_err(|error| errors.push(error.message));
        let id = element(&Tag::String(name.into()), reg, "minecraft:enchantment")
            .map_err(|error| errors.push(error.message));
        let read = id.ok().zip(level.ok()).and_then(|(id, level)| match id {
            Tag::String(id) => Some((id.to_string_lossy(), level)),
            _ => None,
        });
        duplicate(errors, read, &seen, |id| {
            let name = reg.enchantment_names.get(id).map_or(id, String::as_str);
            format!("Reference{{ResourceKey[minecraft:enchantment / {id}]=Enchantment {name}}}")
        })
    })
}

fn attribute_modifier(t: &Tag, reg: &Registries) -> Check {
    let attribute = |t: &Tag| registered(t, reg, "minecraft:attribute");
    let operation = |t: &Tag| {
        let known = ["add_value", "add_multiplied_base", "add_multiplied_total"];
        one_of(t, &known)
    };
    let display = |t: &Tag| {
        let kind = |t: &Tag| one_of(t, &["default", "hidden", "override"]);
        let shown = t.get("type").and_then(|t| kind(t).ok());
        match shown {
            Some(Tag::String(kind_name)) if kind_name.to_string_lossy() == "override" => {
                fields_of(t, &[("type", &kind), ("value", &text)], &[])
            }
            _ => fields_of(t, &[("type", &kind)], &[]),
        }
    };
    let needed: &[(&str, Test)] = &[
        ("type", &attribute),
        ("id", &identifier_of),
        ("amount", &number),
        ("operation", &operation),
    ];
    let slot = |t: &Tag| one_of(t, &SLOT_GROUPS);
    fields_of(t, needed, &[("slot", &slot), ("display", &display)])
}

fn block_predicate(t: &Tag, reg: &Registries) -> Check {
    let state = |t: &Tag| match t {
        Tag::Compound(_) => Ok(t.clone()),
        _ => refuse(not_map(t)),
    };
    let blocks = |t: &Tag| names(t, reg, "minecraft:block");
    fields_of(t, &[], &[("blocks", &blocks), ("state", &state)])
}

fn effect(t: &Tag, reg: &Registries) -> Check {
    let id = |t: &Tag| registered(t, reg, "minecraft:mob_effect");
    let rest: &[(&str, Test)] = &[
        ("amplifier", &number),
        ("duration", &number),
        ("ambient", &flag),
        ("show_particles", &flag),
        ("show_icon", &flag),
    ];
    fields_of(t, &[("id", &id)], rest)
}

fn consume_effect(t: &Tag, reg: &Registries) -> Check {
    let kind = |t: &Tag| registered(t, reg, "minecraft:consume_effect_type");
    let of_type: Option<String> = t.get("type").and_then(|t| match kind(t) {
        Ok(Tag::String(id)) => Some(id.to_string_lossy()),
        _ => None,
    });
    let effects = |t: &Tag| list(t, &|t| effect(t, reg));
    let removed = |t: &Tag| names(t, reg, "minecraft:mob_effect");
    match of_type.as_deref() {
        Some("minecraft:apply_effects") => fields_of(
            t,
            &[("type", &kind), ("effects", &effects)],
            &[("probability", &share)],
        ),
        Some("minecraft:remove_effects") => {
            fields_of(t, &[("type", &kind), ("effects", &removed)], &[])
        }
        Some("minecraft:teleport_randomly") => {
            fields_of(t, &[("type", &kind)], &[("diameter", &above_zero)])
        }
        _ => fields_of(t, &[("type", &kind)], &[]),
    }
}

/// A text with the one shown where it is filtered, or the text alone.
fn filterable(t: &Tag, of: Test) -> Check {
    either(fields_of(t, &[("raw", of)], &[("filtered", of)]), || of(t))
}

fn explosion(t: &Tag) -> Check {
    let shape = |t: &Tag| one_of(t, &["small_ball", "large_ball", "star", "creeper", "burst"]);
    let colors = |t: &Tag| list(t, &number);
    let rest: &[(&str, Test)] = &[
        ("colors", &colors),
        ("fade_colors", &colors),
        ("has_trail", &flag),
        ("has_twinkle", &flag),
    ];
    fields_of(t, &[("shape", &shape)], rest)
}

fn debug_stick(t: &Tag, reg: &Registries) -> Check {
    entries(t, &|name, value| match key(name, reg, "minecraft:block") {
        Err(error) => (vec![error.clone(), error], None),
        Ok(id) => {
            let property = string(value).and_then(|property| {
                let Tag::String(name) = &property else {
                    return Ok(property);
                };
                let name = name.to_string_lossy();
                let known = reg.blocks.get(&id).is_some_and(|properties| {
                    properties.iter().any(|(property, _)| *property == name)
                });
                match known {
                    true => Ok(property),
                    false => refuse(format!("No property on {id} with name: {name}")),
                }
            });
            entry(id, property)
        }
    })
}

/// The data of an entity or a block entity, which names its type.
fn typed_data(t: &Tag, reg: &Registries, registry: &str) -> Check {
    match t {
        Tag::Compound(_) => entity_data(t, reg, registry),
        Tag::String(_) => Ok(t.clone()),
        _ => {
            let own = format!("Not a compound tag: {}", snbt(t));
            refuse(super::codec::either(own, "Not a string".into()))
        }
    }
}
