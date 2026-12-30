//! What a vanilla block entity reads of the NBT it is given: field by field, in the order it reads
//! them, the part each codec can read and the error it logs for the rest.
use super::args::Registries;
use super::codec::{get, no_key, not_list, not_map, snbt};
use super::item_tests::{
    COMPONENTS, Check, Entry, all, component_value, either, element, entries, entry, identifier_of,
    item, key, list, number, one_of, partial, parts, record, refuse, string, text,
};
use std::cell::RefCell;
use sunrise_core::nbt::{Compound, Tag, numeric_int};
use sunrise_world::datafix::dynamic::as_number;

/// How a field is read.
enum Field {
    /// Any number.
    Number,
    /// A string.
    Text,
    /// An int array.
    Ints,
    /// A list of stacks with their slots, unless a loot table was read.
    Stacks,
    /// The table a container rolls when it is opened.
    LootTable,
    /// One stack.
    Stack,
    /// One stack, unless a loot table was read.
    RolledStack,
    /// A beacon's effect: another effect is dropped without an error.
    Effect,
    /// Any other codec.
    Codec(fn(&Tag, &Registries) -> Check),
}
use Field::{Codec, Effect, Ints, LootTable, Number, RolledStack, Stack, Stacks, Text};

type Fields = &'static [(&'static str, Field)];

const NAME: (&str, Field) = ("CustomName", Codec(|t, _| text(t)));
const LOCK: (&str, Field) = ("lock", Codec(item));
const TABLE: (&str, Field) = ("LootTable", LootTable);
const SEED: (&str, Field) = ("LootTableSeed", Number);
const ITEMS: (&str, Field) = ("Items", Stacks);
const LISTENER: (&str, Field) = ("listener", Codec(|t, _| listener(t)));

/// The fields of a block entity type, in the order it reads them.
fn fields(kind: &str) -> Option<Fields> {
    Some(match kind.strip_prefix("minecraft:")? {
        "chest" | "trapped_chest" | "barrel" | "dispenser" | "dropper" | "shulker_box" => {
            &[LOCK, NAME, TABLE, SEED, ITEMS]
        }
        "hopper" => &[LOCK, NAME, TABLE, SEED, ITEMS, ("TransferCooldown", Number)],
        "crafter" => &[
            LOCK,
            NAME,
            ("crafting_ticks_remaining", Number),
            TABLE,
            SEED,
            ITEMS,
            ("disabled_slots", Ints),
            ("triggered", Number),
        ],
        "furnace" | "smoker" | "blast_furnace" => &[
            LOCK,
            NAME,
            ITEMS,
            ("cooking_time_spent", Number),
            ("cooking_total_time", Number),
            ("lit_time_remaining", Number),
            ("lit_total_time", Number),
            ("speed_multiplier", Number),
            ("RecipesUsed", Codec(|t, _| recipes_used(t))),
        ],
        "brewing_stand" => &[
            LOCK,
            NAME,
            ITEMS,
            ("BrewTime", Number),
            ("total_brew_time", Number),
            ("Fuel", Number),
            ("total_fuel", Number),
            ("speed_multiplier", Number),
        ],
        "sign" | "hanging_sign" => &[
            ("allow_op_features", Number),
            ("front_text", Codec(|t, _| sign_text(t))),
            ("back_text", Codec(|t, _| sign_text(t))),
            ("is_waxed", Number),
        ],
        "skull" => &[
            ("profile", Codec(|t, _| profile(t))),
            ("note_block_sound", Codec(|t, _| identifier_of(t))),
            ("custom_name", Codec(|t, _| text(t))),
        ],
        "banner" => &[NAME, ("patterns", Codec(patterns))],
        "beacon" => &[
            ("primary_effect", Effect),
            ("secondary_effect", Effect),
            NAME,
            LOCK,
        ],
        "jukebox" => &[("RecordItem", Stack), ("ticks_since_song_started", Number)],
        "lectern" => &[("Book", Stack), ("Page", Number)],
        "campfire" => &[ITEMS, ("CookingTimes", Ints), ("CookingTotalTimes", Ints)],
        "decorated_pot" => &[
            ("sherds", Codec(sherds)),
            TABLE,
            SEED,
            ("item", RolledStack),
        ],
        "brushable_block" => &[
            TABLE,
            SEED,
            ("item", RolledStack),
            ("hit_direction", Codec(|t, _| number(t))),
        ],
        "mob_spawner" => &[
            ("Delay", Number),
            ("SpawnData", Codec(|t, _| spawn_data(t))),
            ("SpawnPotentials", Codec(|t, _| spawn_potentials(t))),
            ("MinSpawnDelay", Number),
            ("MaxSpawnDelay", Number),
            ("SpawnCount", Number),
            ("MaxNearbyEntities", Number),
            ("RequiredPlayerRange", Number),
            ("SpawnRange", Number),
        ],
        "beehive" => &[
            ("bees", Codec(bees)),
            ("flower_pos", Codec(|t, _| int_list(t, 3))),
        ],
        "command_block" => &[
            ("Command", Text),
            ("SuccessCount", Number),
            NAME,
            ("TrackOutput", Number),
            ("LastOutput", Codec(|t, _| text(t))),
            ("UpdateLastExecution", Number),
            ("LastExecution", Number),
            ("powered", Number),
            ("conditionMet", Number),
            ("auto", Number),
        ],
        "conduit" => &[("Target", Codec(|t, _| int_list(t, 4)))],
        "creaking_heart" => &[("creaking", Codec(|t, _| int_list(t, 4)))],
        "end_gateway" => &[
            ("Age", Number),
            ("exit_portal", Codec(|t, _| int_list(t, 3))),
            ("ExactTeleport", Number),
        ],
        "enchanting_table" => &[NAME],
        "chiseled_bookshelf" => &[ITEMS, ("last_interacted_slot", Number)],
        "shelf" => &[ITEMS, ("align_items_to_bottom", Number)],
        "vault" => &[
            ("server_data", Codec(vault_data)),
            ("config", Codec(|t, _| vault_config(t))),
            ("shared_data", Codec(vault_data)),
        ],
        "jigsaw" => &[
            ("name", Codec(|t, _| identifier_of(t))),
            ("target", Codec(|t, _| identifier_of(t))),
            ("pool", Codec(|t, _| identifier_of(t))),
            ("final_state", Text),
            ("joint", Codec(|t, _| one_of(t, &["rollable", "aligned"]))),
            ("placement_priority", Number),
            ("selection_priority", Number),
        ],
        "structure_block" => &[
            ("name", Text),
            ("author", Text),
            ("metadata", Text),
            ("posX", Number),
            ("posY", Number),
            ("posZ", Number),
            ("sizeX", Number),
            ("sizeY", Number),
            ("sizeZ", Number),
            ("rotation", Codec(|t, _| constant(t, &ROTATIONS))),
            ("mirror", Codec(|t, _| constant(t, &MIRRORS))),
            ("mode", Codec(|t, _| constant(t, &STRUCTURE_MODES))),
            ("ignoreEntities", Number),
            ("strict", Number),
            ("powered", Number),
            ("showair", Number),
            ("showboundingbox", Number),
            ("integrity", Number),
            ("seed", Number),
        ],
        "sculk_sensor" | "calibrated_sculk_sensor" => {
            &[("last_vibration_frequency", Number), LISTENER]
        }
        "sculk_shrieker" => &[("warning_level", Number), LISTENER],
        "sculk_catalyst" => &[("cursors", Codec(|t, _| cursors(t)))],
        "test_block" => &[
            (
                "mode",
                Codec(|t, _| one_of(t, &["start", "log", "fail", "accept"])),
            ),
            ("message", Text),
            ("powered", Number),
        ],
        "test_instance_block" => &[
            ("data", Codec(|t, _| test_data(t))),
            ("errors", Codec(|t, _| list(t, &map))),
        ],
        "comparator" => &[("OutputSignal", Number)],
        "potent_sulfur" => &[("countdown", Number)],
        "trial_spawner"
        | "ender_chest"
        | "end_portal"
        | "daylight_detector"
        | "bell"
        | "copper_golem_statue" => &[],
        _ => return None,
    })
}

const ROTATIONS: [&str; 4] = [
    "NONE",
    "CLOCKWISE_90",
    "CLOCKWISE_180",
    "COUNTERCLOCKWISE_90",
];
const MIRRORS: [&str; 3] = ["NONE", "LEFT_RIGHT", "FRONT_BACK"];
const STRUCTURE_MODES: [&str; 4] = ["SAVE", "LOAD", "CORNER", "DATA"];
const BEACON_EFFECTS: [&str; 6] = [
    "minecraft:speed",
    "minecraft:haste",
    "minecraft:resistance",
    "minecraft:jump_boost",
    "minecraft:strength",
    "minecraft:regeneration",
];

/// Leaves of `tag`, the data given to a block entity of type `kind`, what vanilla reads, and
/// returns the errors it logs. A type a mod declared reads its own fields.
pub fn settle(kind: &str, tag: &mut Tag, reg: &Registries) -> Vec<String> {
    let (Some(fields), Tag::Compound(map)) = (fields(kind), tag) else {
        return Vec::new();
    };
    let mut errors = Vec::new();
    let mut rolls = false;
    for (name, field) in fields {
        let Some(given) = map.get_str(name) else {
            continue;
        };
        let skipped = match (*name, field) {
            (_, Stacks | RolledStack) => rolls,
            ("LastOutput", _) => is_off(map, "TrackOutput"),
            ("LastExecution", _) => is_off(map, "UpdateLastExecution"),
            _ => false,
        };
        if skipped {
            continue;
        }
        let read = match field {
            Number if as_number(given).is_some() => continue,
            Number => expected(name, "to contain number", given, &mut errors),
            Text if matches!(given, Tag::String(_)) => continue,
            Text => expected(name, "to contain value of type STRING", given, &mut errors),
            Ints if matches!(given, Tag::IntArray(_)) => continue,
            Ints => expected(name, "to contain value of type INT[]", given, &mut errors),
            Stacks => stacks(name, given, reg, &mut errors),
            LootTable => {
                let read = codec(name, given, identifier_of(given), &mut errors);
                rolls = read.is_some();
                read
            }
            Stack | RolledStack => codec(name, given, stack(given, reg, false), &mut errors),
            Effect => codec(name, given, effect(given, reg), &mut errors)
                .filter(|effect| BEACON_EFFECTS.iter().any(|known| is_text(effect, known))),
            Codec(read) => codec(name, given, read(given, reg), &mut errors),
        };
        match read {
            Some(read) => {
                map.insert((*name).into(), read);
            }
            None => {
                map.remove_str(name);
            }
        }
    }
    if kind == "minecraft:trial_spawner" {
        trial_spawner(map, reg, &mut errors);
    }
    if let Some(given) = map.get_str("components") {
        let read = entries(given, &|name, value| persistent(name, value, reg));
        if read.is_err() {
            let given = given.clone();
            match codec("components", &given, read, &mut errors) {
                Some(read) => map.insert("components".into(), read),
                None => map.remove_str("components"),
            };
        }
    }
    errors
}

/// The errors of one load as vanilla's log has them, below its heading. `/data` names the block
/// entity they are of.
pub fn report(errors: &[String], of: Option<(&str, [i32; 3])>) -> String {
    let path = of.map_or_else(String::new, |(kind, [x, y, z])| {
        let class = class_name(kind);
        format!("{kind} // {CLASSES}{class}@BlockPos{{x={x}, y={y}, z={z}}}")
    });
    match errors {
        [one] => format!("{path}: {one}"),
        many => format!("{path}:\n  {}", many.join("\n  ")),
    }
}

const CLASSES: &str = "net.minecraft.world.level.block.entity.";

/// The name of a vanilla type's class: mostly the type's own.
fn class_name(kind: &str) -> String {
    let name = kind.strip_prefix("minecraft:").unwrap_or(kind);
    match name {
        "mob_spawner" => return "SpawnerBlockEntity".into(),
        "end_gateway" => return "TheEndGatewayBlockEntity".into(),
        "end_portal" => return "TheEndPortalBlockEntity".into(),
        "chiseled_bookshelf" => return "ChiseledBookShelfBlockEntity".into(),
        "vault" => return "vault.VaultBlockEntity".into(),
        _ => {}
    }
    let words = name.strip_suffix("_block").unwrap_or(name).split('_');
    let mut class = String::new();
    for word in words {
        let (first, rest) = word.split_at(1);
        class.push_str(&first.to_uppercase());
        class.push_str(rest);
    }
    class + "BlockEntity"
}

fn is_text(t: &Tag, text: &str) -> bool {
    matches!(t, Tag::String(s) if s.0.iter().copied().eq(text.encode_utf16()))
}

fn is_off(map: &Compound, name: &str) -> bool {
    map.get_str(name)
        .and_then(as_number)
        .is_some_and(|n| n.double_value() == 0.0)
}

fn type_name(t: &Tag) -> &'static str {
    match t {
        Tag::End => "END",
        Tag::Byte(_) => "BYTE",
        Tag::Short(_) => "SHORT",
        Tag::Int(_) => "INT",
        Tag::Long(_) => "LONG",
        Tag::Float(_) => "FLOAT",
        Tag::Double(_) => "DOUBLE",
        Tag::ByteArray(_) => "BYTE[]",
        Tag::String(_) => "STRING",
        Tag::List(_) => "LIST",
        Tag::Compound(_) => "COMPOUND",
        Tag::IntArray(_) => "INT[]",
        Tag::LongArray(_) => "LONG[]",
    }
}

fn expected(name: &str, wanted: &str, given: &Tag, errors: &mut Vec<String>) -> Option<Tag> {
    let got = type_name(given);
    errors.push(format!("Expected field '{name}' {wanted}, but got {got}"));
    None
}

fn codec(name: &str, given: &Tag, read: Check, errors: &mut Vec<String>) -> Option<Tag> {
    let (value, error) = parts(read);
    if let Some(error) = error {
        let given = snbt(given);
        errors.push(format!(
            "Failed to decode value '{given}' from field '{name}': {error}"
        ));
    }
    value
}

fn stacks(name: &str, given: &Tag, reg: &Registries, errors: &mut Vec<String>) -> Option<Tag> {
    let Tag::List(given) = given else {
        return expected(name, "to contain value of type LIST", given, errors);
    };
    let mut read = Vec::with_capacity(given.len());
    for (index, given) in given.iter().enumerate() {
        let (value, error) = parts(stack(given, reg, true));
        read.extend(value);
        if let Some(error) = error {
            let given = snbt(given);
            errors.push(format!(
                "Failed to decode value '{given}' from field '{name}' at index {index}': {error}"
            ));
        }
    }
    Some(Tag::List(read))
}

/// An item of the registry, which air is not.
pub(super) fn item_id(t: &Tag, reg: &Registries) -> Check {
    let Tag::String(name) = string(t)? else {
        return refuse("Not a string");
    };
    match key(&name.to_string_lossy(), reg, "minecraft:item") {
        Ok(id) if id == "minecraft:air" => refuse("Item must not be minecraft:air"),
        Ok(id) => Ok(Tag::String(id.as_str().into())),
        Err(message) => refuse(message),
    }
}

/// A stack, with its slot in a container's list: only a stack without a readable item is left out.
fn stack(t: &Tag, reg: &Registries, slot: bool) -> Check {
    let Tag::Compound(map) = t else {
        return refuse(not_map(t));
    };
    let mut errors = Vec::new();
    let mut read = map.clone();
    let mut whole = true;
    if slot
        && let Some(slot) = get(map, "Slot")
        && let Err(error) = number(slot)
    {
        errors.push(error.message);
        read.remove_str("Slot");
    }
    match get(map, "id").map(|id| item_id(id, reg)) {
        Some(Ok(id)) => {
            read.insert("id".into(), id);
        }
        Some(Err(error)) => {
            errors.push(error.message);
            whole = false;
        }
        None => {
            errors.push(no_key("id", t));
            whole = false;
        }
    }
    let count = get(map, "count").map(|count| match numeric_int(count) {
        Some(1..=99) => Ok(()),
        Some(n) => Err(format!("Value must be within range [1;99]: {n}")),
        None => Err("Not a number".to_owned()),
    });
    if let Some(Err(error)) = count {
        errors.push(error);
        read.insert("count".into(), Tag::Int(1));
    }
    if let Some(given) = get(map, "components") {
        let (components, error) = parts(entries(given, &|name, value| patch(name, value, reg)));
        errors.extend(error);
        match components {
            Some(Tag::Compound(components)) if !components.is_empty() => {
                read.insert("components".into(), Tag::Compound(components));
            }
            _ => {
                read.remove_str("components");
            }
        }
    }
    match all(errors, Tag::Compound(read)) {
        Err(error) if !whole => refuse(error.message),
        check => check,
    }
}

/// A stack that names its item, or the item's id alone.
pub(super) fn template(t: &Tag, reg: &Registries) -> Check {
    either(stack(t, reg, false), || {
        let mut read = Compound::new();
        read.insert("id".into(), item_id(t, reg)?);
        Ok(Tag::Compound(read))
    })
}

/// A component of a stack, or with `!` one it goes without.
fn patch(name: &str, value: &Tag, reg: &Registries) -> Entry {
    let (removed, component) = match name.strip_prefix('!') {
        Some(component) => (true, component),
        None => (false, name),
    };
    let id = super::item_tests::named(&Tag::String(component.into()))
        .map_err(|error| error.message)
        .and_then(|id| {
            if !reg.ids(COMPONENTS).contains(&id) {
                return Err(format!("No component with type: '{id}'"));
            }
            if sunrise_world::item_defaults::is_transient_component(&id) {
                return Err(format!("'{id}' is not a persistent component"));
            }
            Ok(id)
        });
    // A name that is no identifier is looked up all the same.
    let id = id.map_err(
        |error| match error.starts_with("Not a valid resource location") {
            true => "No component with type: 'null'".to_owned(),
            false => error,
        },
    );
    match id {
        Ok(id) if removed => (Vec::new(), Some((format!("!{id}"), value.clone()))),
        // The stack's own reader writes the value in its form.
        Ok(id) => match super::item_tests::component_as_read(&id, value, reg) {
            Ok(()) => (Vec::new(), Some((name.to_owned(), value.clone()))),
            Err(error) => (
                vec![error.message],
                error.partial.map(|read| (name.to_owned(), read)),
            ),
        },
        Err(error) => (vec![error.clone(), error], None),
    }
}

/// A component of the block entity itself.
fn persistent(name: &str, value: &Tag, reg: &Registries) -> Entry {
    let id = key(name, reg, COMPONENTS).and_then(|id| {
        if sunrise_world::item_defaults::is_transient_component(&id) {
            return Err(format!("Encountered transient component {id}"));
        }
        Ok(id)
    });
    match id {
        Ok(id) => {
            let read = component_value(&id, value, reg);
            entry(id, read)
        }
        Err(error) => (vec![error.clone(), error], None),
    }
}

fn effect(t: &Tag, reg: &Registries) -> Check {
    let Tag::String(name) = string(t)? else {
        return refuse("Not a string");
    };
    match key(&name.to_string_lossy(), reg, "minecraft:mob_effect") {
        Ok(id) => Ok(Tag::String(id.as_str().into())),
        Err(message) => refuse(message),
    }
}

fn map(t: &Tag) -> Check {
    match t {
        Tag::Compound(_) => Ok(t.clone()),
        _ => refuse(not_map(t)),
    }
}

/// A constant by its own name.
fn constant(t: &Tag, known: &[&str]) -> Check {
    match string(t)? {
        name if known.iter().any(|known| is_text(&name, known)) => Ok(name),
        Tag::String(name) => refuse(format!("No value with id: {}", name.to_string_lossy())),
        _ => refuse("Not a string"),
    }
}

/// `count` ints; of a longer list the first ones are read.
pub(super) fn int_list(t: &Tag, count: usize) -> Check {
    let ints: Vec<i32> = match t {
        Tag::IntArray(ints) => ints.clone(),
        Tag::ByteArray(bytes) => bytes.iter().map(|b| i32::from(b.cast_signed())).collect(),
        Tag::LongArray(longs) => longs.iter().map(|long| *long as i32).collect(),
        Tag::List(values) => match values.iter().map(numeric_int).collect() {
            Some(ints) => ints,
            None => return refuse(format!("Some elements are not ints: {}", snbt(t))),
        },
        _ => return refuse("Not a list"),
    };
    let message = format!("Input is not a list of {count} ints");
    match ints.get(..count) {
        None => refuse(message),
        Some(_) if ints.len() == count => Ok(Tag::IntArray(ints)),
        Some(first) => partial(message, Tag::IntArray(first.to_vec())),
    }
}

fn recipes_used(t: &Tag) -> Check {
    let seen = RefCell::default();
    entries(t, &|name, value| {
        let count = numeric_int(value).map(Tag::Int);
        let id = super::item_tests::named(&Tag::String(name.into()));
        let mut errors = Vec::new();
        if count.is_none() {
            errors.push("Not a number".to_owned());
        }
        let id = id.map_err(|error| errors.push(error.message)).ok();
        duplicate(errors, id.zip(count), &seen, |id| {
            format!("ResourceKey[minecraft:recipe / {id}]")
        })
    })
}

/// The entry of a map from a registry's ids: of two with one id, the first one stays. `shown` is how the log names an id.
pub(super) fn duplicate(
    mut errors: Vec<String>,
    read: Option<(String, Tag)>,
    seen: &RefCell<Vec<String>>,
    shown: impl Fn(&str) -> String,
) -> Entry {
    let Some((id, value)) = read else {
        return (errors, None);
    };
    if seen.borrow().contains(&id) {
        errors.push(format!("Duplicate entry for key: '{}'", shown(&id)));
        return (errors, None);
    }
    seen.borrow_mut().push(id.clone());
    (errors, Some((id, value)))
}

fn sign_text(t: &Tag) -> Check {
    let lines = |t: &Tag| {
        let Tag::List(given) = t else {
            return refuse(not_list(t));
        };
        let mut errors = Vec::new();
        let mut read = Vec::new();
        for line in given {
            let (line, error) = parts(text(line));
            read.extend(line);
            errors.extend(error);
        }
        let count = read.len();
        if count > 4 {
            read.truncate(4);
            let message = format!("List is too long: {count}, expected range [4-4]");
            return partial(message, Tag::List(read));
        }
        if count < 4 {
            return refuse(format!("List is too short: {count}, expected range [4-4]"));
        }
        all(errors, Tag::List(read))
    };
    let Tag::Compound(given) = t else {
        return refuse(not_map(t));
    };
    let mut errors = Vec::new();
    let mut read = given.clone();
    let messages = match get(given, "messages").map(lines) {
        Some(lines) => {
            let (lines, error) = parts(lines);
            errors.extend(error);
            lines
        }
        None => {
            errors.push(no_key("messages", t));
            None
        }
    };
    // Unreadable filtered lines are left out without an error.
    if let Some(filtered) = get(given, "filtered_messages")
        && lines(filtered).is_err()
    {
        read.remove_str("filtered_messages");
    }
    let color = |t: &Tag| one_of(t, &DYES);
    let rest: [(&str, &dyn Fn(&Tag) -> Check); 2] =
        [("color", &color), ("has_glowing_text", &number)];
    for (name, test) in rest {
        if let Some(value) = get(given, name)
            && let Err(error) = test(value)
        {
            errors.push(error.message);
            read.remove_str(name);
        }
    }
    let whole = messages.is_some();
    if let Some(lines) = messages {
        read.insert("messages".into(), lines);
    }
    match all(errors, Tag::Compound(read)) {
        Err(error) if !whole => refuse(error.message),
        check => check,
    }
}

const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

fn player_name(t: &Tag) -> Check {
    let Tag::String(name) = string(t)? else {
        return refuse("Not a string");
    };
    let length = name.0.len();
    if length > 16 {
        let name = name.to_string_lossy();
        return refuse(format!(
            "String \"{name}\" is too long: {length}, expected range [0-16]"
        ));
    }
    if name.0.iter().any(|unit| !(33..=126).contains(unit)) {
        let name = name.to_string_lossy();
        return refuse(format!(
            "Player name contained disallowed characters: '{name}'"
        ));
    }
    Ok(Tag::String(name))
}

/// A profile's properties: a map of names to values, or a list of properties. Both are written as a list.
fn properties(t: &Tag) -> Check {
    let property = |name: Tag, value: Tag, signature: Option<Tag>| {
        let mut read = Compound::new();
        read.insert("name".into(), name);
        read.insert("value".into(), value);
        if let Some(signature) = signature {
            read.insert("signature".into(), signature);
        }
        Tag::Compound(read)
    };
    let listed = |read: Tag| {
        let mut all = Vec::new();
        if let Tag::Compound(read) = read {
            for (name, values) in read {
                if let Tag::List(values) = values {
                    let named = |value| property(Tag::String(name.clone()), value, None);
                    all.extend(values.into_iter().map(named));
                }
            }
        }
        Tag::List(all)
    };
    let by_name = || {
        let read = entries(t, &|name, values| entry(name.into(), list(values, &string)));
        match read {
            Ok(read) => Ok(listed(read)),
            Err(mut error) => {
                error.partial = error.partial.map(listed);
                Err(error)
            }
        }
    };
    let one = |t: &Tag| {
        let read = record(t, true, &[("name", &string), ("value", &string)])?;
        let signature = match t.get("signature") {
            Some(signature) => Some(string(signature)?),
            None => None,
        };
        let field = |name| read.get(name).cloned().unwrap_or(Tag::End);
        Ok(property(field("name"), field("value"), signature))
    };
    either(by_name(), || match list(t, &one) {
        // Unlike other lists, one bad property leaves none.
        Err(error) if matches!(t, Tag::List(_)) => partial(error.message, Tag::End),
        read => read,
    })
}

/// A head's owner: a whole profile, or a name, an id or a texture to look one up by; or a bare name.
pub(super) fn profile(t: &Tag) -> Check {
    let Tag::Compound(map) = t else {
        return either(refuse(not_map(t)), || {
            let mut read = Compound::new();
            read.insert("name".into(), player_name(t)?);
            Ok(Tag::Compound(read))
        });
    };
    let uuid = |t: &Tag| int_list(t, 4);
    let own: [(&str, &dyn Fn(&Tag) -> Check); 3] = [
        ("name", &player_name),
        ("id", &uuid),
        ("properties", &properties),
    ];
    let mut read = Compound::new();
    let mut unread = Vec::new();
    for (name, test) in own {
        match get(map, name).map(test) {
            Some(Ok(value)) if matches!(&value, Tag::List(list) if list.is_empty()) => {}
            Some(Ok(value)) => {
                read.insert(name.into(), value);
            }
            Some(Err(error)) => unread.push((name, error.message)),
            None => {}
        }
    }
    if !unread.is_empty() {
        // The form that is only looked up fails first, then the whole one, which needs an id and a name.
        let of = |name| {
            let unread = unread.iter().find(|(unread, _)| *unread == name);
            unread.map(|(_, error)| error.clone())
        };
        let missing = |name| get(map, name).is_none().then(|| no_key(name, t));
        let looked_up = [of("properties"), of("id"), of("name")];
        let whole = [
            of("properties"),
            of("name").or_else(|| missing("name")),
            of("id").or_else(|| missing("id")),
        ];
        let errors: Vec<String> = looked_up.into_iter().chain(whole).flatten().collect();
        // With an id and a name the profile is whole, but for its properties.
        if read.get_str("id").is_some() && read.get_str("name").is_some() {
            return all(errors, Tag::Compound(read));
        }
        return refuse(super::codec::either(
            errors.join("; "),
            "Not a string".into(),
        ));
    }
    let mut errors = Vec::new();
    let model = |t: &Tag| one_of(t, &["slim", "wide"]);
    let skin: [(&str, &dyn Fn(&Tag) -> Check); 4] = [
        ("texture", &identifier_of),
        ("cape", &identifier_of),
        ("elytra", &identifier_of),
        ("model", &model),
    ];
    for (name, test) in skin {
        if let Some(value) = get(map, name) {
            let (value, error) = parts(test(value));
            errors.extend(error);
            if let Some(value) = value {
                read.insert(name.into(), value);
            }
        }
    }
    all(errors, Tag::Compound(read))
}

pub(super) fn patterns(t: &Tag, reg: &Registries) -> Check {
    let pattern = |t: &Tag| match t {
        Tag::String(_) => element(t, reg, "minecraft:banner_pattern"),
        _ => record(
            t,
            true,
            &[("asset_id", &identifier_of), ("translation_key", &string)],
        ),
    };
    let color = |t: &Tag| one_of(t, &DYES);
    list(t, &|t| {
        record(t, true, &[("pattern", &pattern), ("color", &color)])
    })
}

pub(super) fn sherds(t: &Tag, reg: &Registries) -> Check {
    let sherd = |t: &Tag| template(t, reg);
    let sides: [(&str, &dyn Fn(&Tag) -> Check); 4] = [
        ("back", &sherd),
        ("left", &sherd),
        ("right", &sherd),
        ("front", &sherd),
    ];
    record(t, false, &sides)
}

/// An entity to spawn, with the rules and equipment it may name.
fn spawn_data(t: &Tag) -> Check {
    let Tag::Compound(given) = t else {
        return refuse(not_map(t));
    };
    match get(given, "entity") {
        Some(Tag::Compound(_)) => {}
        Some(other) => return refuse(format!("Not a compound tag: {}", snbt(other))),
        None => return refuse(no_key("entity", t)),
    }
    let mut errors = Vec::new();
    let mut read = given.clone();
    // The entity's id is written whole, and one that is no id is taken out.
    if let Some(Tag::Compound(entity)) = read.get_str_mut("entity") {
        match entity.get_str("id").map(identifier_of) {
            Some(Ok(id)) => {
                entity.insert("id".into(), id);
            }
            _ => {
                entity.remove_str("id");
            }
        }
    }
    for name in ["custom_spawn_rules", "equipment"] {
        if let Some(value) = get(given, name)
            && !matches!(value, Tag::Compound(_))
        {
            errors.push(not_map(value));
            read.remove_str(name);
        }
    }
    all(errors, Tag::Compound(read))
}

fn non_negative(t: &Tag) -> Check {
    match numeric_int(t) {
        Some(n) if n >= 0 => Ok(Tag::Int(n)),
        Some(n) => refuse(format!("Value must be non-negative: {n}")),
        None => refuse("Not a number"),
    }
}

fn whole_number(t: &Tag) -> Check {
    match numeric_int(t) {
        Some(n) if n >= 0 => Ok(Tag::Int(n)),
        Some(n) => refuse(format!("Value {n} outside of range [0:{}]", i32::MAX)),
        None => refuse("Not a number"),
    }
}

fn spawn_potentials(t: &Tag) -> Check {
    list(t, &|t| {
        record(t, true, &[("data", &spawn_data), ("weight", &non_negative)])
    })
}

/// Data that names the type it is for.
pub(super) fn entity_data(t: &Tag, reg: &Registries, registry: &str) -> Check {
    let Tag::Compound(given) = t else {
        let message = format!("Not a compound tag: {}", snbt(t));
        return refuse(super::codec::either(message, "Not a string".into()));
    };
    let Some(id) = get(given, "id") else {
        return refuse(format!("Expected 'id' field in {}", snbt(t)));
    };
    let Tag::String(name) = string(id)? else {
        return refuse("Not a string");
    };
    match key(&name.to_string_lossy(), reg, registry) {
        Ok(id) => {
            let mut read = given.clone();
            read.insert("id".into(), Tag::String(id.as_str().into()));
            Ok(Tag::Compound(read))
        }
        Err(message) => refuse(message),
    }
}

pub(super) fn bees(t: &Tag, reg: &Registries) -> Check {
    let entity = |t: &Tag| entity_data(t, reg, "minecraft:entity_type");
    list(t, &|t| {
        record(
            t,
            true,
            &[
                ("entity_data", &entity),
                ("ticks_in_hive", &number),
                ("min_ticks_in_hive", &number),
            ],
        )
    })
}

/// A vibration listener's data: a selector, and the ticks until its event arrives.
fn listener(t: &Tag) -> Check {
    let Tag::Compound(given) = t else {
        return refuse(not_map(t));
    };
    let mut errors = Vec::new();
    match get(given, "selector") {
        Some(Tag::Compound(_)) => {}
        Some(other) => errors.push(not_map(other)),
        None => errors.push(no_key("selector", t)),
    }
    if let Some(Err(error)) = get(given, "event_delay").map(non_negative) {
        errors.push(error.message);
    }
    all(errors, t.clone()).or_else(|error| refuse(error.message))
}

fn cursors(t: &Tag) -> Check {
    list(t, &|t| match t {
        Tag::Compound(cursor) if get(cursor, "pos").is_none() => refuse(no_key("pos", t)),
        Tag::Compound(_) => Ok(t.clone()),
        _ => refuse(not_map(t)),
    })
}

fn test_data(t: &Tag) -> Check {
    let size = |t: &Tag| int_list(t, 3);
    let rotation = |t: &Tag| one_of(t, &["none", "clockwise_90", "180", "counterclockwise_90"]);
    let status = |t: &Tag| one_of(t, &["cleared", "running", "finished"]);
    let (needed, error) = parts(record(
        t,
        true,
        &[
            ("size", &size),
            ("rotation", &rotation),
            ("ignore_entities", &number),
            ("status", &status),
        ],
    ));
    let (test, unread) = t
        .get("test")
        .map_or((None, None), |test| parts(identifier_of(test)));
    let errors: Vec<String> = unread.into_iter().chain(error).collect();
    let Some(Tag::Compound(_)) = needed else {
        return all(errors, Tag::End).or_else(|error| refuse(error.message));
    };
    let mut read = t.clone();
    if let Tag::Compound(read) = &mut read {
        match test {
            Some(test) => read.insert("test".into(), test),
            None => read.remove_str("test"),
        };
    }
    all(errors, read)
}

/// What a vault remembers: a field that cannot be read is left out without an error.
fn vault_data(t: &Tag, reg: &Registries) -> Check {
    let players = |t: &Tag| list(t, &|t| int_list(t, 4));
    let items = |t: &Tag| list(t, &|t| stack(t, reg, false));
    let item = |t: &Tag| stack(t, reg, false);
    let known: [(&str, &dyn Fn(&Tag) -> Check); 7] = [
        ("rewarded_players", &players),
        ("state_updating_resumes_at", &number),
        ("items_to_eject", &items),
        ("total_ejections_needed", &number),
        ("display_item", &item),
        ("connected_players", &players),
        ("connected_particles_range", &number),
    ];
    let mut read = map(t)?;
    if let Tag::Compound(read) = &mut read {
        for (name, test) in known {
            if read.get_str(name).is_some_and(|value| test(value).is_err()) {
                read.remove_str(name);
            }
        }
    }
    Ok(read)
}

fn vault_config(t: &Tag) -> Check {
    let range = |name, default| {
        t.get(name)
            .and_then(as_number)
            .map_or(default, |n| n.double_value())
    };
    let (near, far) = (
        range("activation_range", 4.0),
        range("deactivation_range", 4.5),
    );
    if near > far {
        let shown = sunrise_core::java_number::double_to_string;
        return refuse(format!(
            "Activation range must ({}) be less or equal to deactivation range ({})",
            shown(near),
            shown(far)
        ));
    }
    map(t)
}

/// A trial spawner's own settings that can be read: only those that differ from what it has without any.
fn own_settings(t: &Tag) -> Check {
    const NUMBERS: [(&str, f64); 6] = [
        ("spawn_range", 4.0),
        ("total_mobs", 6.0),
        ("simultaneous_mobs", 2.0),
        ("total_mobs_added_per_player", 2.0),
        ("simultaneous_mobs_added_per_player", 1.0),
        ("ticks_between_spawn", 40.0),
    ];
    const EJECTED: [&str; 2] = [
        "minecraft:spawners/trial_chamber/consumables",
        "minecraft:spawners/trial_chamber/key",
    ];
    const DROPPED: &str = "minecraft:spawners/trial_chamber/items_to_drop_when_ominous";
    let amount = |t: &Tag| match as_number(t).map(|n| n.float_value()) {
        Some(n) if (0.0..=f32::MAX).contains(&n) => Ok(Tag::Float(n.to_bits())),
        Some(n) => refuse(format!(
            "Value {} outside of range [0.0:3.4028235E38]",
            sunrise_core::java_number::float_to_string(n)
        )),
        None => refuse("Not a number"),
    };
    let ejected = |t: &Tag| {
        list(t, &|t| {
            let fields: [(&str, super::item_tests::Test); 2] =
                [("data", &identifier_of), ("weight", &non_negative)];
            record(t, true, &fields)
        })
    };
    let (mut read, error) = parts(record(
        t,
        false,
        &[
            ("spawn_range", &spawn_range),
            ("total_mobs", &amount),
            ("simultaneous_mobs", &amount),
            ("total_mobs_added_per_player", &amount),
            ("simultaneous_mobs_added_per_player", &amount),
            ("ticks_between_spawn", &whole_number),
            ("spawn_potentials", &spawn_potentials),
            ("loot_tables_to_eject", &ejected),
            ("items_to_drop_when_ominous", &identifier_of),
        ],
    ));
    if let Some(Tag::Compound(read)) = &mut read {
        for (name, usual) in NUMBERS {
            if (read.get_str(name).and_then(as_number)).is_some_and(|n| n.double_value() == usual) {
                read.remove_str(name);
            }
        }
        if matches!(read.get_str("spawn_potentials"), Some(Tag::List(l)) if l.is_empty()) {
            read.remove_str("spawn_potentials");
        }
        let one_of_each = |t: &Tag, id: &str| {
            t.get("weight") == Some(&Tag::Int(1)) && t.get("data").is_some_and(|t| is_text(t, id))
        };
        let usual = |l: &[Tag]| {
            l.len() == EJECTED.len() && l.iter().zip(EJECTED).all(|(t, id)| one_of_each(t, id))
        };
        if matches!(read.get_str("loot_tables_to_eject"), Some(Tag::List(l)) if usual(l)) {
            read.remove_str("loot_tables_to_eject");
        }
        if (read.get_str("items_to_drop_when_ominous")).is_some_and(|t| is_text(t, DROPPED)) {
            read.remove_str("items_to_drop_when_ominous");
        }
    }
    match (read, error) {
        (Some(read), None) => Ok(read),
        (partial, message) => Err(super::item_tests::Refusal {
            message: message.unwrap_or_default(),
            partial,
        }),
    }
}

/// A number of blocks from 1 to 128.
fn spawn_range(t: &Tag) -> Check {
    match numeric_int(t) {
        Some(n @ 1..=128) => Ok(Tag::Int(n)),
        Some(n) => refuse(format!("Value {n} outside of range [1:128]")),
        None => refuse("Not a number"),
    }
}

/// A trial spawner reads its settings with one codec, so they share one error.
fn trial_spawner(map: &mut Compound, reg: &Registries, errors: &mut Vec<String>) {
    const REGISTRY: &str = "minecraft:trial_spawner";
    let config = |t: &Tag| match t {
        Tag::String(_) => match element(t, reg, REGISTRY) {
            Err(error) if !reg.ids(REGISTRY).is_empty() => refuse(error.message),
            _ => Ok(t.clone()),
        },
        Tag::Compound(_) => own_settings(t),
        _ => refuse(not_map(t)),
    };
    let settings: [(&str, &dyn Fn(&Tag) -> Check); 4] = [
        ("normal_config", &config),
        ("ominous_config", &config),
        ("target_cooldown_length", &non_negative),
        ("required_player_range", &spawn_range),
    ];
    let mut unread = Vec::new();
    for (name, test) in settings {
        let Some(given) = map.get_str(name) else {
            continue;
        };
        let (read, error) = parts(test(given));
        unread.extend(error);
        match read {
            Some(Tag::Compound(read)) if read.is_empty() => {
                map.remove_str(name);
            }
            Some(read) => {
                map.insert(name.into(), read);
            }
            None => {
                map.remove_str(name);
            }
        }
    }
    if let Err(error) = all(unread, Tag::End) {
        errors.push(format!("Failed to decode from map: {}", error.message));
    }
}

#[cfg(test)]
#[path = "block_fields_tests.rs"]
mod tests;
