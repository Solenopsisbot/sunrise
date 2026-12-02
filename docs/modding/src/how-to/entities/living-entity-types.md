# Declaring a living entity type in code

A mod that wants a mob of its own, without copying a vanilla one, declares the
type in `Hooks::register` with `Registrar::declare_living_entity`. The type takes
vanilla's living pipeline — health, attributes, equipment, hurt and death, living
physics, the mob tick and its ground pathfinding — and nothing a vanilla mob has:
no vanilla goals, ambient sounds, model or saved class fields.

```rust,ignore
registrar.declare_living_entity(
    "robit",
    LivingEntityType {
        category: MobCategory::Misc,
        width: 0.8,
        height: 1.2,
        attributes: vec![("minecraft:max_health".to_owned(), 40.0)],
        ..LivingEntityType::default()
    },
)?;
```

The declaration is `mymod:robit` for a mod called `mymod`; an explicit
`namespace:path` keeps its namespace, as every declaration does. `LivingEntityType`
also carries `base` (only `LivingEntityBase::PathfinderMob` today), `eye_height`,
`fire_immune`, `allowed_in_peaceful`, `tracking_chunks` and `update_interval`;
`LivingEntityType::default()` is a player-sized pathfinder mob in the `creature`
category, tracked five chunks out and updated every three ticks.

## Attributes

`attributes` are bases on top of the bare `Mob`'s own supplier, exactly
`Mob.createMobAttributes`: every `LivingEntity` attribute at its default
(`minecraft:max_health` 20, `minecraft:movement_speed` 0.7 and the rest), plus
`minecraft:follow_range` 16. An attribute the declaration omits keeps that base; an
attribute the game does not know refuses the resource load, naming the type. No
vanilla mob's row is involved, so a type may name any attribute the game has.

## Behaviour

The mob is ticked by the game and its behaviour is the mod's, through the Part
attached to its type. `EntityPart::register_goals` runs at every construction and
puts the part's goals in the mob's selectors; the part's other hooks run for it as
they do for any mob of that type. It is not a vanilla `Animal`: it has no love
ticks, tempting or breeding, and no `Age` unless the part saves one.

## Appearance

A template-less type has no model of its own, so nothing is drawn for it until a
client mod registers a renderer for its type
([entity renderers](../client/entity-renderers.md)). Its hurt and death sounds are
`Mob`'s (`entity.generic.hurt` and `entity.generic.death`), and it has no ambient
sound; it plays no footstep sound unless the part plays one.

## Spawning and saving

The type joins the entity registry beside vanilla's and the content mods' types,
so `/summon mymod:robit` makes one, selectors can name it, and a world saves and
loads its instances under the mod's own id — nothing is saved as a vanilla class.
A mod spawns one from a level with `LevelRef::spawn_entity` and
`SpawnBody::Living { reason }` ([spawning from a level](../world/spawning.md)).

A world opened without the mod keeps the saved instances frozen in place, as it
does for a content mod's type. Clients join a server only with the same mods'
entity types, as with blocks and items.

## What it does not do yet

Synced data and interaction hooks for a template-less type are not part of the
declaration: a part reads and writes its state through attachments, and
`EntityRef`/`MobRef` reads. A type that needs a vanilla class's fields — a
villager's profession, a zombie's conversion — copies that class instead
([content mods](../content-mods.md)).
