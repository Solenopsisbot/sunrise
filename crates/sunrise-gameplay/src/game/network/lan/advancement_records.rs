use super::*;
use sunrise_core::uuid::uuid_text;
use sunrise_sim::lan::playerdata::RecordWrite;
use sunrise_sim::save::root::{RelPath, RootHandle};

/// The `players/<dir>` folder a player's JSON record lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) enum RecordDir {
    Advancements,
    Stats,
}

impl RecordDir {
    fn name(self) -> &'static str {
        match self {
            Self::Advancements => "advancements",
            Self::Stats => "stats",
        }
    }

    /// `players/<dir>/<uuid>.json` under the world root.
    pub(in crate::game) fn rel(self, uuid: [i32; 4]) -> RelPath {
        RelPath::new(&format!("players/{}/{}.json", self.name(), uuid_text(uuid)))
            .expect("a record path is plain")
    }
}

/// `FileUtil.isValidPathSegment`: not `.` or `..`, and only the characters `[-._a-z0-9]`.
fn valid_path_segment(segment: &str) -> bool {
    segment != "."
        && segment != ".."
        && segment.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
}

/// A player's JSON record, atomically replaced; the error names the file.
pub(in crate::game) fn write_player_json(
    root: &RootHandle,
    dir: RecordDir,
    uuid: [i32; 4],
    json: &impl serde::Serialize,
) -> std::result::Result<(), String> {
    let rel = dir.rel(uuid);
    let text =
        serde_json::to_string_pretty(json).map_err(|e| format!("{rel} is not saved: {e}"))?;
    root.write_bytes_atomic(&rel, text.as_bytes())
        .map_err(|e| format!("{rel} is not saved: {e}"))
}

fn read_json(root: &RootHandle, rel: &RelPath) -> Option<serde_json::Value> {
    let bytes = root.read_bytes(rel).ok().flatten()?;
    serde_json::from_slice(&bytes).ok()
}

/// A player's JSON record; `None` when it is absent or unreadable.
pub(in crate::game) fn read_player_json(
    root: &RootHandle,
    dir: RecordDir,
    uuid: [i32; 4],
) -> Option<serde_json::Value> {
    read_json(root, &dir.rel(uuid))
}

/// `PlayerList.locateStatsFile`: the uuid file, with an older `stats/<name>.json` moved to it the first time.
pub(in crate::game) fn read_located_stats(
    root: &RootHandle,
    uuid: [i32; 4],
    name: &str,
) -> Option<serde_json::Value> {
    let uuid_rel = RecordDir::Stats.rel(uuid);
    if root.exists(&uuid_rel) {
        return read_json(root, &uuid_rel);
    }
    let file = format!("{name}.json");
    let named = valid_path_segment(&file)
        .then(|| RelPath::new(&format!("players/stats/{file}")).ok())
        .flatten()
        .filter(|named| root.exists(named));
    let Some(named) = named else {
        return read_json(root, &uuid_rel);
    };
    let moved = root
        .read_bytes(&named)
        .map_err(|e| e.to_string())
        .and_then(|bytes| bytes.ok_or_else(|| "it vanished".to_owned()))
        .and_then(|bytes| {
            root.write_bytes_atomic(&uuid_rel, &bytes)
                .and_then(|()| root.remove(&named))
                .map_err(|e| e.to_string())
        });
    match moved {
        Ok(()) => read_json(root, &uuid_rel),
        Err(error) => {
            log::warn!("Sunrise: failed to move the stats file {named} to {uuid_rel}: {error}");
            read_json(root, &named)
        }
    }
}

fn record_write(
    root: &RootHandle,
    dir: RecordDir,
    uuid: [i32; 4],
    json: impl serde::Serialize + Send + 'static,
) -> RecordWrite {
    let root = root.clone();
    Box::new(move || write_player_json(&root, dir, uuid, &json))
}

impl crate::game::ServerGame<'_> {
    /// `PlayerAdvancements.save`: a network player's advancement file as it is now.
    fn guest_advancements(
        &self,
        host: &LanHost,
        guest: &sunrise_sim::lan::guest::Guest,
    ) -> Option<RecordWrite> {
        if !guest.joined()
            || self.server.crash_save.excludes(guest.conn)
            || guest.released
            || !guest.participates_in_player_simulation()
            || self.common.adv.tree.list.is_empty()
        {
            return None;
        }
        let uuid = self.records_uuid(host, guest.uuid)?;
        let play = self.server.players.get(guest.player)?;
        let root = self.server.session.0.root().ok()?;
        let json = play
            .common
            .adv_progress
            .to_ordered_json(&self.common.adv.tree, sunrise_world::DATA_VERSION);
        Some(record_write(root, RecordDir::Advancements, uuid, json))
    }

    /// `ServerStatsCounter.save`: a network player's statistics file as it is now.
    fn guest_statistics(
        &self,
        host: &LanHost,
        guest: &sunrise_sim::lan::guest::Guest,
    ) -> Option<RecordWrite> {
        if !guest.joined() || guest.released || self.server.crash_save.excludes(guest.conn) {
            return None;
        }
        let uuid = self.records_uuid(host, guest.uuid)?;
        let play = self.server.players.get(guest.player)?;
        let root = self.server.session.0.root().ok()?;
        let json = play.common.stats.to_json();
        Some(record_write(root, RecordDir::Stats, uuid, json))
    }

    /// `PlayerList.saveAll`'s records of every connected player, statistics first: each belongs to
    /// the live record, independently of the dirty entries sent to its client.
    pub fn connected_guest_records(&self, host: &LanHost) -> Vec<(u128, RecordWrite)> {
        let owner = host.owner.as_ref().map(|owner| owner.uuid);
        let statistics = host
            .hub
            .guests
            .iter()
            .filter_map(|guest| Some((guest.uuid, self.guest_statistics(host, guest)?)));
        let advancements = host
            .hub
            .guests
            .iter()
            .filter(|guest| {
                Some(guest.uuid) != owner && self.server.players.contains_conn(host, guest.conn)
            })
            .filter_map(|guest| Some((guest.uuid, self.guest_advancements(host, guest)?)));
        statistics.chain(advancements).collect()
    }

    /// `PlayerAdvancements.save` and `ServerStatsCounter.save` of a network player, written before returning.
    pub fn save_guest_records(&self, host: &LanHost, guest: &sunrise_sim::lan::guest::Guest) {
        let Some(advancements) = self.guest_advancements(host, guest) else {
            return;
        };
        for write in std::iter::once(advancements).chain(self.guest_statistics(host, guest)) {
            if let Err(error) = write() {
                log::warn!("Sunrise: {error}");
            }
        }
    }
}
