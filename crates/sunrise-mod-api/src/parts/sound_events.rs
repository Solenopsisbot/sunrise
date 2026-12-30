//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

impl SoundEventsRegistrar for PartRegistrar {
    fn declare_sound_event(
        &mut self,
        path: &str,
        category: crate::SoundSource,
        range: crate::SoundEventRange,
    ) -> Result<crate::SoundEventHandle, crate::DeclarationError> {
        use crate::DeclarationError;
        let id = qualified(self.mod_id, path);
        let result = (|| {
            if mod_vocab::__private::parts_installation::parts_installed()
                && !REGISTERING_KEYS.with_borrow(Option::is_some)
            {
                return Err(DeclarationError::RegistrationClosed { id });
            }
            if crate::Identifier::parse_namespaced(&id).is_none() {
                return Err(DeclarationError::InvalidId { id });
            }
            if id.starts_with("minecraft:") {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "vanilla sound event".into(),
                });
            }
            if self.declaration_side_not_both(&id) {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "only side = \"both\" packages may declare sound events".into(),
                });
            }
            if let Some(first) = self.sound_events.iter().find(|declared| declared.id == id) {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: format!(
                        "duplicate sound event declared by {} (second declaration by {})",
                        first.mod_id, self.mod_id
                    ),
                });
            }
            if self.has_builtin_entry("minecraft:sound_event", &id) {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "built-in sound event".into(),
                });
            }
            if !range.is_valid() {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "fixed range must be finite and greater than zero".into(),
                });
            }
            let Some(key) = crate::SoundEventKey::parse(&id) else {
                return Err(DeclarationError::InvalidId { id });
            };
            self.sound_events
                .push(SoundEventDeclaration::new(self.mod_id, id, category, range));
            Ok(sound_event_handle(key, category, range))
        })();
        result.inspect_err(|error| {
            self.refused.push(format!(
                "mod {} sound event declaration refused: {error}",
                self.mod_id
            ));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BlockSoundType, BlockSoundTypeIdentity, DeclarationError, Hooks, ModEntry, SoundEventKey,
        SoundEventRange, SoundSource,
    };
    use std::sync::{Arc, Mutex};

    fn declare(
        registrar: &mut PartRegistrar,
        id: &str,
    ) -> Result<crate::SoundEventHandle, DeclarationError> {
        registrar.declare_sound_event(id, SoundSource::Blocks, SoundEventRange::Variable)
    }

    #[test]
    fn sound_event_declaration_accepts_bare_and_explicit_namespaces_and_reads_back() {
        let mut registrar = PartRegistrar::new("demo");
        let handle = declare(&mut registrar, "chime").unwrap();
        assert_eq!(handle.id(), "demo:chime");
        assert_eq!(handle.key().as_str(), "demo:chime");
        assert_eq!(handle.category(), SoundSource::Blocks);
        assert_eq!(handle.range(), SoundEventRange::Variable);
        assert_eq!(registrar.sound_events[0].id, "demo:chime");
        assert_eq!(registrar.sound_events[0].mod_id, "demo");

        let other = registrar
            .declare_sound_event(
                "other:horn",
                SoundSource::Neutral,
                SoundEventRange::Fixed(16.0),
            )
            .unwrap();
        assert_eq!(other.id(), "other:horn");
        assert_eq!(other.category(), SoundSource::Neutral);
        assert_eq!(other.range(), SoundEventRange::Fixed(16.0));
        assert_eq!(
            registrar
                .sound_events
                .iter()
                .map(|declared| declared.id.as_str())
                .collect::<Vec<_>>(),
            ["demo:chime", "other:horn"]
        );
    }

    #[test]
    fn sound_event_declaration_refuses_duplicates_vanilla_malformed_and_invalid_range() {
        let mut registrar = PartRegistrar::new("demo");
        declare(&mut registrar, "chime").unwrap();
        assert_eq!(
            declare(&mut registrar, "demo:chime"),
            Err(DeclarationError::Rejected {
                id: "demo:chime".into(),
                reason: "duplicate sound event declared by demo (second declaration by demo)"
                    .into(),
            })
        );
        registrar.mod_id = "second";
        assert_eq!(
            declare(&mut registrar, "demo:chime"),
            Err(DeclarationError::Rejected {
                id: "demo:chime".into(),
                reason: "duplicate sound event declared by demo (second declaration by second)"
                    .into(),
            })
        );
        assert_eq!(
            declare(&mut registrar, "minecraft:demo.chime"),
            Err(DeclarationError::Rejected {
                id: "minecraft:demo.chime".into(),
                reason: "vanilla sound event".into(),
            })
        );
        for id in ["demo:", ":chime", "demo:Chime", "demo:a:b"] {
            assert_eq!(
                declare(&mut registrar, id),
                Err(DeclarationError::InvalidId { id: id.into() })
            );
        }
        for range in [
            SoundEventRange::Fixed(0.0),
            SoundEventRange::Fixed(-1.0),
            SoundEventRange::Fixed(f32::NAN),
            SoundEventRange::Fixed(f32::INFINITY),
        ] {
            assert_eq!(
                registrar.declare_sound_event("later", SoundSource::Blocks, range),
                Err(DeclarationError::Rejected {
                    id: "second:later".into(),
                    reason: "fixed range must be finite and greater than zero".into(),
                })
            );
        }
        assert_eq!(registrar.sound_events.len(), 1);
        assert!(
            registrar
                .refused
                .iter()
                .any(|reason| reason.contains("mod second") && reason.contains("demo:chime")),
            "{:?}",
            registrar.refused
        );
    }

    #[test]
    fn sound_event_declaration_refuses_a_builtin_key() {
        let data = mod_vocab::__private::RegistrationData::new(
            [("minecraft:sound_event".into(), vec!["other:builtin".into()])].into(),
            Default::default(),
            crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
            crate::RuntimeEnvironment::new(
                crate::Dist::Client,
                "26.3".into(),
                "test".into(),
                false,
            ),
        );
        crate::load_state::with_test_registration_data(data, || {
            let mut registrar = PartRegistrar::new("demo");
            assert_eq!(
                declare(&mut registrar, "other:builtin"),
                Err(DeclarationError::Rejected {
                    id: "other:builtin".into(),
                    reason: "built-in sound event".into(),
                })
            );
            assert!(registrar.sound_events.is_empty());
        });
    }

    #[test]
    fn sound_event_handle_fills_a_block_sound_type_slot() {
        let mut registrar = PartRegistrar::new("demo");
        let handle = declare(&mut registrar, "block.demo.step").unwrap();
        let silent = SoundEventKey::parse("minecraft:intentionally_empty").unwrap();
        let sounds = BlockSoundType {
            identity: BlockSoundTypeIdentity::Other,
            volume: 1.0,
            pitch: 1.0,
            break_sound: silent.clone(),
            step: handle.key(),
            place: silent.clone(),
            hit: silent.clone(),
            fall: silent,
        };
        assert_eq!(sounds.step.as_str(), "demo:block.demo.step");
        assert_eq!(
            sounds.event(crate::BlockSoundCause::Step).as_str(),
            handle.id()
        );
    }

    #[test]
    fn installed_sound_events_read_back_and_late_registration_refuses() {
        struct Declare(Arc<Mutex<Option<crate::SoundEventHandle>>>);
        #[mod_api::__subscriptions]
        impl Hooks for Declare {
            fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
                let handle = r
                    .declare_sound_event("chime", SoundSource::Blocks, SoundEventRange::Fixed(8.0))
                    .unwrap();
                *self.0.lock().unwrap() = Some(handle);
            }
        }

        let stored = Arc::new(Mutex::new(None));
        let mods: crate::Mods =
            vec![ModEntry::new("demo", Box::new(Declare(stored.clone())))].into();
        crate::testing::with_registered_mods(mods, || {
            let handle = stored.lock().unwrap().clone().expect("declared");
            assert_eq!(handle.id(), "demo:chime");
            let declared = mod_vocab::__private::sound_event_declarations();
            assert_eq!(declared.len(), 1);
            assert_eq!(declared[0].id, "demo:chime");
            assert_eq!(declared[0].mod_id, "demo");
            assert_eq!(declared[0].category, SoundSource::Blocks);
            assert_eq!(declared[0].range, SoundEventRange::Fixed(8.0));
            assert_eq!(
                mod_vocab::__private::sound_event_declaration("demo:chime").map(|d| d.id.as_str()),
                Some("demo:chime")
            );
            assert_eq!(
                mod_vocab::__private::sound_event_hearing_range("demo:chime", 0.25),
                8.0
            );
            assert_eq!(
                mod_vocab::__private::sound_event_hearing_range("demo:chime", 4.0),
                8.0
            );
            assert_eq!(
                mod_vocab::__private::sound_event_hearing_range("minecraft:ui.button.click", 0.5),
                16.0
            );

            let mut late = PartRegistrar::new("demo");
            assert_eq!(
                declare(&mut late, "late"),
                Err(DeclarationError::RegistrationClosed {
                    id: "demo:late".into(),
                })
            );
            assert!(late.sound_events.is_empty());
            assert!(
                late.refused
                    .iter()
                    .any(|reason| reason.contains("mod demo") && reason.contains("demo:late")),
                "{:?}",
                late.refused
            );
        })
        .unwrap();
        assert!(mod_vocab::__private::sound_event_declarations().is_empty());
    }

    #[test]
    fn fake_host_plays_a_declared_sound_event_by_handle() {
        struct Declare(Arc<Mutex<Option<crate::SoundEventHandle>>>);
        #[mod_api::__subscriptions]
        impl Hooks for Declare {
            fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
                let handle = r
                    .declare_sound_event("chime", SoundSource::Blocks, SoundEventRange::Variable)
                    .unwrap();
                *self.0.lock().unwrap() = Some(handle);
            }
        }

        let stored = Arc::new(Mutex::new(None));
        let mods: crate::Mods =
            vec![ModEntry::new("demo", Box::new(Declare(stored.clone())))].into();
        crate::testing::with_registered_mods(mods, || {
            let handle = stored.lock().unwrap().clone().expect("declared");
            let mut host = crate::testing::FakeHost::new();
            let level = host.level.level();
            let server: &mut dyn crate::ServerHost = &mut host;
            assert!(level.play_sound(
                server,
                handle.id(),
                [0.0, 64.0, 0.0],
                handle.category(),
                1.0,
                1.0,
                None,
            ));
            assert_eq!(host.sounds.len(), 1);
            assert_eq!(host.sounds[0].sound, "demo:chime");
            assert_eq!(host.sounds[0].source, SoundSource::Blocks);
            assert_eq!(
                mod_vocab::__private::sound_event_declaration(handle.id()).map(|d| d.range),
                Some(SoundEventRange::Variable)
            );
        })
        .unwrap();
    }
}
