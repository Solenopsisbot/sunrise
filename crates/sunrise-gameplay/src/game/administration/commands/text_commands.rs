//! `/tellraw` (TellRawCommand) and `/title` (TitleCommand).
use super::{Arg, Context, R, Target, err};
use serde_json::{Map, Value, json};
use sunrise_game_data::text::{GRAY, STYLE_KEYS, Text};
use sunrise_protocol::packets::play::{self, Clientbound as C};
use sunrise_sim::lan::data::component_nbt;

/// How deep a component is resolved; what lies below stays as written.
const RESOLVE_DEPTH: usize = 100;
/// How many nbt contents one component resolves; those past it come out empty.
const RESOLVE_NBT: usize = 65_536;

/// One component's resolution.
struct Resolving {
    /// The entity a score's `*` is, else the player the command runs for.
    scored: Option<Target>,
    /// The nbt contents resolved so far.
    nbt: usize,
}

/// `EntitySelector.COMPILABLE_CODEC`: a `selector` (or an nbt `entity`) that does not compile, or leaves text after it, makes the component invalid.
pub(in crate::game) fn invalid_selector(
    v: &serde_json::Value,
    reg: &sunrise_command::Registries,
) -> Option<String> {
    match v {
        serde_json::Value::Array(a) => a.iter().find_map(|x| invalid_selector(x, reg)),
        serde_json::Value::Object(o) => {
            let source = o.get("selector").and_then(|s| s.as_str()).or_else(|| {
                o.contains_key("nbt")
                    .then(|| o.get("entity").and_then(|s| s.as_str()))
                    .flatten()
            });
            if let Some(source) = source
                && let Some(why) = compile_selector(source, reg)
            {
                return Some(format!("Invalid selector component: {source}: {why}"));
            }
            o.values().find_map(|x| invalid_selector(x, reg))
        }
        _ => None,
    }
}

/// `EntitySelectorParser.parse` on all of `source`; the error's `getMessage` on failure.
pub(in crate::game) fn compile_selector(
    source: &str,
    reg: &sunrise_command::Registries,
) -> Option<String> {
    let mut reader = sunrise_command::Reader::new(source);
    match sunrise_command::selector::parse(&mut reader, reg, true) {
        Err(e) => Some(match e.context() {
            Some(context) => format!(
                "{} at position {}: {context}",
                e.message.plain(),
                e.java_cursor()
            ),
            None => e.message.plain(),
        }),
        Ok(_) if reader.can_read() => {
            let parsed = &source[..reader.cursor];
            let leftovers = &source[reader.cursor..];
            Some(
                sunrise_game_data::text::Text::tr(
                    "command.trailing_data",
                    &[&format!("{parsed}[{leftovers}]")],
                )
                .plain(),
            )
        }
        Ok(_) => None,
    }
}

/// The contents an object names, in the order its codec tries them unless `type` names one.
fn content_kind(o: &Map<String, Value>) -> &str {
    if let Some(kind) = o.get("type").and_then(Value::as_str) {
        return kind;
    }
    [
        "text",
        "translate",
        "keybind",
        "score",
        "selector",
        "nbt",
        "object",
    ]
    .into_iter()
    .find(|key| o.contains_key(*key))
    .unwrap_or("text")
}

/// `child` becomes a sibling below `parent`, whose style it takes.
fn append_component(parent: &mut Value, child: Value) {
    if !parent.is_object() {
        *parent = json!({ "text": parent.take() });
    }
    let Value::Object(fields) = parent else {
        return;
    };
    match fields.get_mut("extra") {
        Some(Value::Array(siblings)) => siblings.push(child),
        _ => {
            fields.insert("extra".into(), Value::Array(vec![child]));
        }
    }
}

/// `ComponentUtils.formatList`: one value is itself, several are joined by `separator`.
fn format_list(mut values: Vec<Text>, separator: &Text) -> Text {
    match values.len() {
        0 => Text::empty(),
        1 => values.remove(0),
        _ => {
            let mut out = Text::empty();
            for (i, value) in values.into_iter().enumerate() {
                if i > 0 {
                    out.push(separator.clone());
                }
                out.push(value);
            }
            out
        }
    }
}

impl crate::game::ServerGame<'_> {
    /// ComponentArgument with its selectors, scores and nbt resolved for the source (ComponentUtils.updateForEntity).
    pub(in crate::game) fn component_arg(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        ctx: &Context,
        name: &str,
    ) -> R<Text> {
        let Some(Arg::Str(json)) = ctx.get(name) else {
            return Ok(Text::empty());
        };
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| err("argument.component.invalid", &[&e]))?;
        if let Some(message) = invalid_selector(&value, &self.common.ui.registries) {
            return Err(err("argument.component.invalid", &[&message]));
        }
        self.resolve_text_component(lp, &value, None)
    }
    /// `line` as a loot function writes it for `target`: resolved from that entity's place, with a game master's rights.
    pub(in crate::game) fn resolve_text_as(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        target: Target,
        line: &Value,
    ) -> R<Value> {
        let Some(pos) = self.target_position(lp, target) else {
            return Ok(line.clone());
        };
        let here = self.installed_level_id(lp);
        let source = super::execute::Source {
            entity: Some(target),
            pos,
            rot: self.target_rotation(lp, target),
            eyes: false,
            silent: true,
            store: None,
            level: here,
            origin: here,
            origin_player: false,
            native_output: None,
            teleport_level: None,
            block: None,
            cart: None,
        };
        self.with_command_source(source, |game| {
            game.with_source_permission(2, |game| {
                game.resolve_text_component(lp, line, Some(target))
            })
        })
        .map(|text| text.component())
    }
    /// A decoded component with each selector, nbt and score content replaced by its resolved text. A score's `*` is `scored`, else the player the command runs for.
    fn resolve_text_component(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        value: &Value,
        scored: Option<Target>,
    ) -> R<Text> {
        let mut cx = Resolving { scored, nbt: 0 };
        self.resolve_contents(lp, value, &mut cx, 0).map(Text::from)
    }
    /// `ComponentUtils.resolve`: the contents resolved, the siblings resolved below them, and the written style over the one the contents came with.
    fn resolve_contents(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        value: &Value,
        cx: &mut Resolving,
        depth: usize,
    ) -> R<Value> {
        if depth > RESOLVE_DEPTH {
            return Ok(value.clone());
        }
        let o = match value {
            Value::Object(o) => o,
            Value::Array(list) => {
                let Some((first, rest)) = list.split_first() else {
                    return Ok(value.clone());
                };
                let mut out = self.resolve_contents(lp, first, cx, depth)?;
                for sibling in rest {
                    let sibling = self.resolve_contents(lp, sibling, cx, depth + 1)?;
                    append_component(&mut out, sibling);
                }
                return Ok(out);
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                return Ok(value.clone());
            }
        };
        let mut out = match content_kind(o) {
            "selector" => self
                .resolve_selector_component(lp, o, cx, depth)?
                .component(),
            "score" => self.resolve_score_component(lp, o, cx)?.component(),
            "nbt" => self.resolve_nbt_component(lp, o, cx, depth)?,
            kind => {
                let mut contents = Map::new();
                for (key, field) in o {
                    if key == "extra" || STYLE_KEYS.contains(&key.as_str()) {
                        continue;
                    }
                    let field = match (key.as_str(), field) {
                        ("with", Value::Array(args)) => Value::Array(
                            args.iter()
                                .map(|arg| self.resolve_contents(lp, arg, cx, depth + 1))
                                .collect::<R<_>>()?,
                        ),
                        ("fallback", fallback) if kind == "object" => {
                            self.resolve_contents(lp, fallback, cx, depth + 1)?
                        }
                        _ => field.clone(),
                    };
                    contents.insert(key.clone(), field);
                }
                Value::Object(contents)
            }
        };
        if let Some(Value::Array(siblings)) = o.get("extra") {
            for sibling in siblings {
                let sibling = self.resolve_contents(lp, sibling, cx, depth + 1)?;
                append_component(&mut out, sibling);
            }
        }
        for key in STYLE_KEYS {
            let Some(written) = o.get(key) else {
                continue;
            };
            let mut written = written.clone();
            if key == "hover_event"
                && written.get("action").and_then(Value::as_str) == Some("show_text")
                && let Some(shown) = written.get_mut("value")
            {
                *shown = self.resolve_contents(lp, shown, cx, depth + 1)?;
            }
            if !out.is_object() {
                out = json!({ "text": out });
            }
            if let Value::Object(fields) = &mut out {
                fields.insert(key.into(), written);
            }
        }
        Ok(out)
    }
    /// A content's `separator` resolved as a component, or `default` without one.
    fn resolve_separator(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        o: &Map<String, Value>,
        default: Text,
        cx: &mut Resolving,
        depth: usize,
    ) -> R<Text> {
        match o.get("separator") {
            Some(separator) => self
                .resolve_contents(lp, separator, cx, depth + 1)
                .map(Text::from),
            None => Ok(default),
        }
    }
    /// `SelectorContents.resolve`: the matched entities' names joined by the separator (gray ", " by default).
    fn resolve_selector_component(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        o: &Map<String, Value>,
        cx: &mut Resolving,
        depth: usize,
    ) -> R<Text> {
        let separator = self.resolve_separator(lp, o, Text::colored(", ", GRAY), cx, depth)?;
        let raw = o
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut reader = sunrise_command::Reader::new(raw);
        let entities = sunrise_command::args::ArgType::Entity {
            single: false,
            players: false,
        };
        let Ok(Arg::Entity(sel)) = entities.parse(&mut reader, &self.common.ui.registries) else {
            return Ok(Text::literal(raw));
        };
        let found = self.select(lp, &sel);
        let names = found
            .into_iter()
            .map(|t| self.target_name_in_own_level(lp, t))
            .collect();
        Ok(format_list(names, &separator))
    }
    /// The text of a `score` component (ScoreContents.resolve): the named holder's score, `*` being `scored` or the player the command runs for.
    fn resolve_score_component(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        o: &serde_json::Map<String, serde_json::Value>,
        cx: &mut Resolving,
    ) -> R<Text> {
        let score = o.get("score");
        let field = |k: &str| score.and_then(|s| s.get(k)).and_then(|v| v.as_str());
        let (name, objective) = (
            field("name").unwrap_or(""),
            field("objective").unwrap_or(""),
        );
        // findTargetName: a selector that matches one entity is that entity, one that matches none is just the name.
        let mut reader = sunrise_command::Reader::new(name);
        let ty = sunrise_command::args::ArgType::Entity {
            single: false,
            players: false,
        };
        let mut holder = name.to_owned();
        if let Ok(Arg::Entity(sel)) = ty.parse(&mut reader, &self.common.ui.registries)
            && !reader.can_read()
        {
            let found = self.select(lp, &sel);
            if found.len() > 1 {
                return Err(err("argument.entity.toomany", &[]));
            }
            if let Some(t) = found.first().and_then(|t| self.holder_name(lp, *t)) {
                holder = t;
            }
        }
        if holder == "*" {
            holder = match cx.scored {
                Some(target) => self.holder_name(lp, target).unwrap_or(holder),
                None => self.acting_player_name(lp).to_owned(),
            };
        }
        let board = &self.common.score.board;
        let (Some(objective), Some(score)) =
            (board.objective(objective), board.score(&holder, objective))
        else {
            return Ok(Text::empty());
        };
        // numberFormatOrDefault(StyledFormat.NO_STYLE).
        let format = (score.number_format.clone())
            .or_else(|| objective.number_format.clone())
            .unwrap_or(sunrise_game_data::scoreboard::NumberFormat::Styled(
                serde_json::json!({}),
            ));
        Ok(format.format(score.value))
    }
    /// `NbtContents.resolve`: the path's values in the entity, block or storage data, rich-styled (or plain, or interpreted), joined by the separator.
    fn resolve_nbt_component(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        o: &serde_json::Map<String, serde_json::Value>,
        cx: &mut Resolving,
        depth: usize,
    ) -> R<Value> {
        use sunrise_core::nbt::Tag;
        let empty = || json!({ "text": "" });
        if cx.nbt > RESOLVE_NBT {
            return Ok(empty());
        }
        cx.nbt += 1;
        let path = o.get("nbt").and_then(|v| v.as_str()).unwrap_or("");
        let mut sources: Vec<Tag> = Vec::new();
        if let Some(sel) = o.get("entity").and_then(|v| v.as_str()) {
            let mut reader = sunrise_command::Reader::new(sel);
            let ty = sunrise_command::args::ArgType::Entity {
                single: false,
                players: false,
            };
            if let Ok(Arg::Entity(s)) = ty.parse(&mut reader, &self.common.ui.registries) {
                for t in self.select(lp, &s) {
                    if let Ok(tag) = self.data_of(lp, &super::data::DataRef::Entity(t)) {
                        sources.push(tag);
                    }
                }
            }
        } else if let Some(id) = o.get("storage").and_then(|v| v.as_str()) {
            let id = if id.contains(':') {
                id.to_owned()
            } else {
                format!("minecraft:{id}")
            };
            sources.push(self.common.score.storage.get(&id));
        } else if let Some(pos) = o.get("block").and_then(|v| v.as_str()) {
            // BlockDataSource: a BlockPosArgument, so `~` and `^` resolve against the source.
            let mut reader = sunrise_command::Reader::new(pos);
            let block_pos = sunrise_command::args::ArgType::BlockPos;
            if let Ok(Arg::Coords(c)) = block_pos.parse(&mut reader, &self.common.ui.registries) {
                let at = self.resolve_coords(lp, &c).map(|v| v.floor() as i32);
                if let Ok(tag) = self.data_of(lp, &super::data::DataRef::Block(at)) {
                    sources.push(tag);
                }
            }
        }
        let Ok(compiled) = sunrise_game_data::nbt_path::NbtPath::parse(path) else {
            return Ok(empty());
        };
        let separator = self
            .resolve_separator(lp, o, Text::literal(", "), cx, depth)?
            .component();
        // A text given to a command holds its yes and no as numbers.
        let flag = |name| sunrise_game_data::component::style_flag(o.get(name)) == Some(true);
        let (plain, interpret) = (flag("plain"), flag("interpret"));
        // Each value after the first goes below the first one, behind a separator.
        let mut out: Option<Value> = None;
        for data in &sources {
            for tag in compiled.get(data).unwrap_or_default() {
                let piece = if interpret {
                    let Some(tag) = sunrise_game_data::component::validated_component(&tag) else {
                        log::warn!("Failed to parse component: {tag:?}");
                        continue;
                    };
                    let written = sunrise_game_data::scoreboard::tag_to_json(&tag);
                    // A value that can't be resolved is left out; the text goes on without it.
                    match self.resolve_contents(lp, &written, cx, depth + 1) {
                        Ok(piece) => piece,
                        Err(error) => {
                            log::warn!("Failed to parse component: {tag:?}: {error:?}");
                            continue;
                        }
                    }
                } else if plain {
                    sunrise_game_data::snbt::pretty_plain(&tag).component()
                } else {
                    sunrise_game_data::snbt::pretty(&tag).component()
                };
                match &mut out {
                    Some(out) => {
                        append_component(out, separator.clone());
                        append_component(out, piece);
                    }
                    None => out = Some(piece),
                }
            }
        }
        Ok(out.unwrap_or_else(empty))
    }
    /// The players the command reaches: the window's own and the LAN guests.
    pub(in crate::game::server_side) fn player_targets(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        ctx: &Context,
    ) -> R<Vec<Target>> {
        let targets = self.entities(lp, ctx, "targets", true)?;
        Ok(targets
            .into_iter()
            .filter(|t| matches!(t, Target::Player | Target::Guest(_)))
            .collect())
    }
    pub(in crate::game::server_side) fn cmd_tellraw(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        ctx: &Context,
    ) -> R<i32> {
        let players = self.player_targets(lp, ctx)?;
        let message = self.component_arg(lp, ctx, "message")?;
        // Each player's chat (a guest's through the connection).
        for &t in &players {
            self.for_player(lp, t, |g, lp| g.server_system_message(lp, message.clone()));
        }
        Ok(players.len() as i32)
    }
    pub(in crate::game::server_side) fn cmd_title(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        ctx: &Context,
    ) -> R<i32> {
        let players = self.player_targets(lp, ctx)?;
        let n = players.len();
        let name = players
            .first()
            .map_or_else(Text::empty, |t| self.target_name_in_own_level(lp, *t));
        let single = n == 1;
        let key = if ctx.has("clear") {
            self.titles_or_packet(lp, &players, C::ClearTitles(play::Bool1 { value: false }));
            "cleared"
        } else if ctx.has("reset") {
            self.titles_or_packet(lp, &players, C::ClearTitles(play::Bool1 { value: true }));
            "reset"
        } else if ctx.has("times") {
            let get = |k: &str| match ctx.get(k) {
                Some(Arg::Int(v)) => *v,
                _ => -1,
            };
            let (fade_in, stay, fade_out) = (get("fadeIn"), get("stay"), get("fadeOut"));
            self.titles_or_packet(
                lp,
                &players,
                C::SetTitlesAnimation(play::TitlesAnimation {
                    fade_in,
                    stay,
                    fade_out,
                }),
            );
            "times"
        } else {
            let text = self.component_arg(lp, ctx, "title")?;
            let sent = play::Text {
                text: component_nbt(&text.component()),
            };
            if ctx.has("subtitle") {
                self.titles_or_packet(lp, &players, C::SetSubtitleText(sent));
                "show.subtitle"
            } else if ctx.has("actionbar") {
                self.titles_or_packet(lp, &players, C::SetActionBarText(sent));
                "show.actionbar"
            } else {
                self.titles_or_packet(lp, &players, C::SetTitleText(sent));
                "show.title"
            }
        };
        let message = if single {
            Text::translate(&format!("commands.title.{key}.single"), &[name])
        } else {
            Text::translate(
                &format!("commands.title.{key}.multiple"),
                &[Text::literal(n.to_string())],
            )
        };
        self.feedback(lp, message);
        Ok(n as i32)
    }
}

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;

#[cfg(test)]
pub(in crate::game) mod tests {
    use super::invalid_selector;
    use sunrise_command::Registries;

    fn check(json: &str) -> Option<String> {
        invalid_selector(&serde_json::from_str(json).unwrap(), &Registries::default())
    }

    #[test]
    fn a_selector_component_is_compiled_when_decoded() {
        assert_eq!(check(r#"{"selector":"@a"}"#), None);
        let bad = check(r#"{"selector":"@a[x"}"#).unwrap();
        assert!(
            bad.starts_with("Invalid selector component: @a[x: "),
            "{bad}"
        );
    }

    #[test]
    fn text_after_the_selector_is_trailing_data() {
        let bad = check(r#"["x",{"extra":[{"selector":"@s foo"}]}]"#).unwrap();
        assert!(
            bad.starts_with("Invalid selector component: @s foo: "),
            "{bad}"
        );
        assert!(
            bad.contains("command.trailing_data") || bad.contains("Trailing"),
            "{bad}"
        );
    }

    #[test]
    fn an_nbt_entity_is_compiled_and_a_score_name_is_not() {
        assert!(check(r#"{"nbt":"a","entity":"@e[type"}"#).is_some());
        assert_eq!(check(r#"{"nbt":"a","storage":"x:y"}"#), None);
        assert_eq!(
            check(r#"{"score":{"name":"@a foo","objective":"o"}}"#),
            None
        );
    }

    #[test]
    fn text_kinds_precede_the_selector_unless_the_type_names_it() {
        let kind = |json: &str| {
            let value = serde_json::from_str::<serde_json::Value>(json).unwrap();
            super::content_kind(value.as_object().unwrap()).to_owned()
        };
        assert_eq!(kind(r#"{"text":"t","selector":"@a"}"#), "text");
        assert_eq!(
            kind(r#"{"selector":"@a","separator":{"nbt":"a"}}"#),
            "selector"
        );
        assert_eq!(
            kind(r#"{"type":"selector","text":"t","selector":"@a"}"#),
            "selector"
        );
    }

    /// Text that reads itself: down to the depth limit, and with two of itself up to the count limit.
    #[test]
    #[ignore = "daily"]
    fn a_text_that_reads_itself_ends() {
        use crate::game::game_tests::tests::server_game;
        use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
        let mut resources = None;
        let mut fixture = server_game(&mut resources);
        let game = fixture.game_mut();
        game.with_turn(|game, lp| {
            game.build_registries();
            game.set_allow_commands(true);
            let read =
                |path: &str| serde_json::json!({"nbt": path, "storage": "t:s", "interpret": true});
            let two = serde_json::json!({"text": "", "extra": [read("two"), read("two")]});
            let merge = format!("data merge storage t:s {{one:{},two:{two}}}", read("one"));
            assert!(game.run_command(lp, &merge));
            for (path, count) in [("one", 101), ("two", super::RESOLVE_NBT + 1)] {
                let mut cx = super::Resolving {
                    scored: None,
                    nbt: 0,
                };
                let resolved = game.resolve_contents(lp, &read(path), &mut cx, 0);
                assert!(resolved.is_ok(), "{path}");
                assert_eq!(cx.nbt, count, "{path}");
            }
        });
    }

    #[test]
    fn a_sibling_goes_below_the_style_of_its_parent() {
        let mut parent = serde_json::json!("a");
        super::append_component(&mut parent, serde_json::json!("b"));
        super::append_component(&mut parent, serde_json::json!({"text": "c", "bold": true}));
        assert_eq!(
            parent,
            serde_json::json!({"text": "a", "extra": ["b", {"text": "c", "bold": true}]})
        );
    }
}
