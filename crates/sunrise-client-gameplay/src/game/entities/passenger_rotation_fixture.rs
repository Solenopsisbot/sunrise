//! Headless passenger-list rotation check through the real remote client path (`remote_set_passengers`).
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use sunrise_core::geometry::Vec3;
use sunrise_game_data::Result;
use sunrise_gameplay_common::game::boats_common::Boat;
use sunrise_protocol::connection::Pipe;
use sunrise_sim::motion::PlayerMotion;

#[derive(Deserialize)]
struct Case {
    name: String,
    pose: std::collections::HashMap<String, [f32; 6]>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Step {
    Turn {
        turn: String,
        pose: [f32; 6],
    },
    Ride {
        vehicle: String,
        passengers: Vec<String>,
    },
}

fn entity_id(name: &str) -> i32 {
    match name {
        "player" => 1,
        "zombie" => 2,
        "horse" => 3,
        _ => 4,
    }
}

fn hex(value: f32) -> String {
    format!("{:08x}", value.to_bits())
}

impl crate::game::ClientGame<'_> {
    /// `[yRot, xRot, yRotO, xRotO, yHeadRot, yHeadRotO]` onto the fields the rider's snap writes.
    fn set_passenger_pose(&mut self, name: &str, pose: [f32; 6]) {
        let [yaw, pitch, yaw_old, pitch_old, head, head_old] = pose;
        let id = entity_id(name) as u32;
        match name {
            "player" => {
                self.common.yaw = yaw;
                self.common.pitch = pitch;
                self.client.rope_rot_old = (yaw_old, pitch_old);
                if let Some(player) = self.common.player.as_mut() {
                    player.head_yaw = head;
                }
                let model = self
                    .client
                    .player_model
                    .as_mut()
                    .expect("fixture player model");
                (model.head_pitch, model.previous_head_pitch) = (pitch, pitch_old);
            }
            "boat" => {
                let i = self
                    .common
                    .entities
                    .boats
                    .iter()
                    .position(|b| b.core.id == id)
                    .expect("fixture boat is registered");
                self.common.entities.boats.update(i, |b| {
                    b.yaw = yaw;
                    b.previous_yaw = yaw_old;
                });
            }
            _ => {
                if let Some(m) = self
                    .common
                    .mob_index
                    .get_mut(&mut self.common.entities.mobs, id)
                {
                    m.yaw = yaw;
                    m.previous_yaw = yaw_old;
                    m.head_pitch = pitch;
                    m.previous_head_pitch = pitch_old;
                    m.head_yaw = head;
                    m.previous_head_yaw = head_old;
                }
            }
        }
    }

    fn passenger_snapshot(&self) -> Value {
        let mut out = serde_json::Map::new();
        if let Some(player) = self.common.player.as_ref() {
            let model = self
                .client
                .player_model
                .as_ref()
                .expect("fixture player model");
            out.insert(
                "player".into(),
                json!({
                    "yRot": hex(self.common.yaw),
                    "yRotO": hex(self.client.rope_rot_old.0),
                    "xRot": hex(self.common.pitch),
                    "xRotO": hex(self.client.rope_rot_old.1),
                    "yHeadRot": hex(player.head_yaw),
                    "modelPitch": hex(model.head_pitch),
                    "modelPitchO": hex(model.previous_head_pitch),
                }),
            );
        }
        for (name, id) in [("zombie", 2), ("horse", 3)] {
            if let Some(m) = self.common.entities.mobs.iter().find(|m| m.core.id == id) {
                out.insert(
                    name.into(),
                    json!({
                        "yRot": hex(m.yaw),
                        "yRotO": hex(m.previous_yaw),
                        "xRot": hex(m.head_pitch),
                        "xRotO": hex(m.previous_head_pitch),
                        "yHeadRot": hex(m.head_yaw),
                        "yHeadRotO": hex(m.previous_head_yaw),
                    }),
                );
            }
        }
        if let Some(b) = self.common.entities.boats.iter().find(|b| b.core.id == 4) {
            out.insert(
                "boat".into(),
                json!({"yRot": hex(b.yaw), "yRotO": hex(b.previous_yaw)}),
            );
        }
        Value::Object(out)
    }

    pub(in crate::game::client_side) fn run_passenger_rotation_fixture(
        &mut self,
        directory: &Path,
    ) -> Result<()> {
        let cases: Vec<Case> =
            serde_json::from_str(&std::fs::read_to_string(directory.join("inputs.json"))?)?;
        let (client, peer) = Pipe::pair();
        self.connect_local(client, "PassengerRotationFixture")?;
        let remote = self.client.remote.as_mut().unwrap();
        remote.entity_id = 1;
        remote.logged_in = true;
        self.common.player = Some(PlayerMotion::new(
            self.common.motion,
            Vec3::new(0.0, 100.0, 0.0),
        ));
        self.tick_player_model();
        self.spawn_entity(2, "minecraft:zombie", [0.0, 100.0, 0.0], [0.0; 3]);
        self.spawn_entity(3, "minecraft:horse", [0.0, 100.0, 0.0], [0.0; 3]);
        self.spawn_entity(4, "minecraft:oak_boat", [0.0, 100.0, 0.0], [0.0; 3]);
        // The headless fixture has no boat models, so seed the object store separately.
        self.common.entities.boats.push(Boat::new(
            4,
            "oak".into(),
            Vec3::new(0.0, 100.0, 0.0),
            0.0,
        ));

        let mut output = Vec::new();
        for case in cases {
            // Empty lists dismount every rider the last case left aboard.
            self.remote_set_passengers(3, Vec::new());
            self.remote_set_passengers(4, Vec::new());
            for (name, pose) in &case.pose {
                self.set_passenger_pose(name, *pose);
            }
            let mut steps = Vec::new();
            for step in case.steps {
                match step {
                    Step::Turn { turn, pose } => self.set_passenger_pose(&turn, pose),
                    Step::Ride {
                        vehicle,
                        passengers,
                    } => {
                        let ids = passengers.iter().map(|p| entity_id(p)).collect();
                        self.remote_set_passengers(entity_id(&vehicle), ids);
                    }
                }
                steps.push(self.passenger_snapshot());
            }
            output.push(json!({"name": case.name, "steps": steps}));
        }
        peer.shutdown();
        self.client.remote = None;
        std::fs::write(directory.join("rust.json"), serde_json::to_vec(&output)?)?;
        Ok(())
    }
}
