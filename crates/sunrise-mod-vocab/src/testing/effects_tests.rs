//! The local sounds a fake host keeps and the handles their plays return.
use crate::testing::FakeHost;
use crate::{ClientHost, SoundPlay, SoundSource, SoundState};

/// A screen's button press plays its click through `play_local_sound` (the call `SoundManager.play(`
/// `SimpleSoundInstance.forUI(..))` makes for one press). The fake keeps that play with the event,
/// source and volume it asked for, and the handle it returned answers where the play is: `Playing`
/// once it starts, `Stopped` after `stop` and from then on; a handle the fake never issued answers
/// nothing and refuses every write.
#[test]
fn a_button_click_is_kept_once_and_its_handle_answers_playing_then_stopped() {
    let host = FakeHost::new();
    let client: &dyn ClientHost = &host;

    let click = SoundPlay::ui("minecraft:ui.button.click").with_volume(0.25);
    let handle = client
        .play_local_sound(&click, 0)
        .expect("the fake keeps every play");

    let played = host.local_sounds();
    assert_eq!(played.len(), 1, "one press plays one sound");
    let record = &played[0];
    assert_eq!(record.identifier, "minecraft:ui.button.click");
    assert_eq!(record.source, SoundSource::Ui);
    assert_eq!(record.volume, 0.25);
    assert_eq!(record.pitch, 1.0);
    assert!(record.relative, "a UI sound plays at the listener");
    assert_eq!(record.after, 0);
    assert_eq!(
        record.state,
        SoundState::Playing,
        "no delay: it has started"
    );

    assert_eq!(handle.state(client), Some(SoundState::Playing));
    assert!(handle.stop(client));
    assert_eq!(handle.state(client), Some(SoundState::Stopped));
    assert_eq!(host.local_sounds()[0].state, SoundState::Stopped);
    assert!(!handle.stop(client), "a sound that is over refuses");
    assert!(!handle.fade(client, 0.5, 10));
    assert!(!handle.move_to(client, [0.0; 3]));
    assert!(!handle.set_pitch(client, 2.0));

    let never_issued = crate::__private::game::sound_ref(9_999);
    assert_eq!(never_issued.state(client), None, "no record to read");
    assert!(!never_issued.stop(client));
    assert!(!never_issued.fade(client, 0.0, 0));
    assert!(!never_issued.move_to(client, [0.0; 3]));
    assert!(!never_issued.set_pitch(client, 1.0));
}

/// A play with a delay waits for a sound-engine tick the fake never runs, and its handle still
/// moves, re-pitches and fades it, changing nothing on a value the mixer could not read; a fade to
/// zero with no ticks stops it now.
#[test]
fn a_delayed_local_sound_waits_and_its_handle_records_each_change() {
    let host = FakeHost::new();
    let client: &dyn ClientHost = &host;

    let hum = SoundPlay::at("test:gate.hum", SoundSource::Blocks, [10.0, 64.0, -3.0])
        .with_pitch(0.8)
        .looping(0);
    let handle = client
        .play_local_sound(&hum, 40)
        .expect("the fake keeps every play");
    assert_eq!(handle.state(client), Some(SoundState::Waiting));

    assert!(handle.move_to(client, [1.5, 70.0, 2.0]));
    assert!(handle.set_pitch(client, 1.25));
    assert!(
        handle.fade(client, 0.5, 20),
        "a fade over ticks keeps it waiting"
    );
    let record = &host.local_sounds()[0];
    assert_eq!(record.position, [1.5, 70.0, 2.0]);
    assert_eq!(record.pitch, 1.25);
    assert_eq!(record.after, 40);
    assert_eq!(record.state, SoundState::Waiting);

    assert!(
        !handle.move_to(client, [f64::NAN, 0.0, 0.0]),
        "the mixer could not read that position"
    );
    assert!(!handle.set_pitch(client, f32::INFINITY));
    assert!(!handle.fade(client, f32::NAN, 0));
    assert_eq!(
        host.local_sounds()[0].position,
        [1.5, 70.0, 2.0],
        "a refused change leaves the record as it was"
    );

    assert!(
        handle.fade(client, 0.0, 0),
        "a fade to zero with no ticks stops it"
    );
    assert_eq!(handle.state(client), Some(SoundState::Stopped));
}
