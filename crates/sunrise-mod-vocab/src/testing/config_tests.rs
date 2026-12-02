use crate::prelude::ConfigServerHost;
use crate::testing::FakeHost;

#[test]
fn fake_answers_the_world_folder_a_test_sets_and_creates_nothing() {
    let mut host = FakeHost::new();
    // No world is open, as `ServerHost::world_dir`'s doc says for that case.
    assert_eq!(host.world_dir(), None);

    let folder = std::env::temp_dir().join(format!(
        "sunrise-fake-host-world-dir-{}",
        std::process::id()
    ));
    host.world_dir = Some(folder.clone());
    assert_eq!(host.world_dir(), Some(folder.clone()));
    assert!(!folder.exists(), "the fake creates nothing on disk");
}
