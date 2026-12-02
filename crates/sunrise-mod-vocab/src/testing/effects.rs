//! The client effects fake: the local sounds a hook plays for this player.
use crate::__private::game::sound_ref;
use crate::{
    SoundAttenuation, SoundEffects, SoundPlay, SoundRef, SoundSource, SoundState,
};
use std::cell::RefCell;

// no wire: in-process testing harness state, not a mod boundary payload.
/// One [`play_local_sound`](crate::ClientHost::play_local_sound) the fake was asked for, and
/// where its handle stands now.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FakeLocalSound {
    /// The sound event.
    pub identifier: String,
    /// The volume slider it plays under.
    pub source: SoundSource,
    /// Its base volume.
    pub volume: f32,
    /// Its base pitch.
    pub pitch: f32,
    /// Where it plays, in blocks of the client's level or as an offset from the listener when
    /// `relative`.
    pub position: [f64; 3],
    /// Its position is an offset from the listener, wherever they move.
    pub relative: bool,
    /// It restarts when it ends.
    pub looping: bool,
    /// The pause between repeats of a looping sound, in ticks; zero or negative for automatic
    /// looping.
    pub delay: i32,
    /// How it fades with distance.
    pub attenuation: SoundAttenuation,
    /// How the mixer shapes it.
    pub effects: SoundEffects,
    /// Its variant-selection seed, `None` when the play leaves it to the engine.
    pub seed: Option<i64>,
    /// `play_local_sound`'s `after`, in unpaused sound-engine ticks. The fake has no sound
    /// engine to tick, so a play with a delay never starts here: it stays
    /// [`Waiting`](SoundState::Waiting).
    pub after: u32,
    /// Where the handle is: `Waiting` for a delayed play, `Playing` once a play without a delay
    /// returns, `Stopped` once it is stopped or faded out at once.
    pub state: SoundState,
}

/// The local sounds this host was asked to play, in order: one record per play, answered by the
/// `SoundRef` that play returned.
///
/// A handle names the record at its place in the list, so [`state`](Self::state) and the four
/// writes answer for the play that issued it, and a handle this host never issued refuses: its
/// state is `None` and its writes `false`.
#[derive(Clone, Debug, Default)]
pub(super) struct FakeLocalSounds {
    played: RefCell<Vec<FakeLocalSound>>,
}

impl FakeLocalSounds {
    /// Keeps `sound` as the play `after` asks for and mints its handle.
    pub(super) fn record(&self, sound: &SoundPlay, after: u32) -> SoundRef {
        let mut played = self.played.borrow_mut();
        played.push(FakeLocalSound {
            identifier: sound.identifier.clone(),
            source: sound.source,
            volume: sound.volume,
            pitch: sound.pitch,
            position: sound.position,
            relative: sound.relative,
            looping: sound.looping,
            delay: sound.delay,
            attenuation: sound.attenuation,
            effects: sound.effects,
            seed: sound.seed,
            after,
            // Nothing ticks the fake, so a play without a delay has started by the time the
            // call returns and one with a delay waits for a tick that never comes.
            state: match after {
                0 => SoundState::Playing,
                _ => SoundState::Waiting,
            },
        });
        sound_ref(played.len() as u64)
    }

    /// Every record, in play order.
    pub(super) fn sounds(&self) -> Vec<FakeLocalSound> {
        self.played.borrow().clone()
    }

    /// The record `sound` names, if this host issued it.
    fn position(&self, sound: SoundRef) -> Option<usize> {
        let index = usize::try_from(sound.id.checked_sub(1)?).ok()?;
        (index < self.played.borrow().len()).then_some(index)
    }

    /// Where `sound` is, or `None` when this host never issued its handle.
    pub(super) fn state(&self, sound: SoundRef) -> Option<SoundState> {
        let index = self.position(sound)?;
        Some(self.played.borrow()[index].state)
    }

    /// Changes the record `sound` names, unless this host never issued it or it is over.
    fn change(
        &self,
        sound: SoundRef,
        change: impl FnOnce(&mut FakeLocalSound),
    ) -> bool {
        let Some(index) = self.position(sound) else {
            return false;
        };
        let mut played = self.played.borrow_mut();
        let record = &mut played[index];
        if record.state == SoundState::Stopped {
            return false;
        }
        change(record);
        true
    }

    pub(super) fn stop(&self, sound: SoundRef) -> bool {
        self.change(sound, |record| record.state = SoundState::Stopped)
    }

    /// A fade to zero or less with no ticks stops the sound now; the fake has no tick to fade
    /// over, so any other fade leaves the record as it is.
    pub(super) fn fade(&self, sound: SoundRef, volume: f32, ticks: u32) -> bool {
        if !volume.is_finite() {
            return false;
        }
        self.change(sound, |record| {
            if ticks == 0 && volume <= 0.0 {
                record.state = SoundState::Stopped;
            }
        })
    }

    pub(super) fn move_to(&self, sound: SoundRef, position: [f64; 3]) -> bool {
        if !position
            .into_iter()
            .all(|axis| (axis as f32).is_finite())
        {
            return false;
        }
        self.change(sound, |record| record.position = position)
    }

    pub(super) fn set_pitch(&self, sound: SoundRef, pitch: f32) -> bool {
        if !pitch.is_finite() {
            return false;
        }
        self.change(sound, |record| record.pitch = pitch)
    }
}

impl super::FakeHost {
    /// Every local sound this host was asked to play (`ClientHost::play_local_sound`), in order,
    /// with where its handle stands now.
    ///
    /// The fake keeps what it is told rather than checking it, as `host.sounds` keeps the level's
    /// sounds: a test asserts the event and the volume a click played without seeding a sound
    /// table. It clones, so read it after the call instead of holding it across a host use.
    pub fn local_sounds(&self) -> Vec<FakeLocalSound> {
        self.local_sounds.sounds()
    }
}
