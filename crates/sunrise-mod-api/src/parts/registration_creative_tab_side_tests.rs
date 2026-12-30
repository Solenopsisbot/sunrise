#![cfg(test)]
#[test]
fn client_only_creative_tab_does_not_join_the_both_side_catalog() {
    use super::*;
    use crate::parts::{CreativeTabsRegistrar, PartRegistrar};
    let packages = [("alpha", crate::Side::Client), ("zeta", crate::Side::Both)]
        .into_iter()
        .map(|(id, side)| {
            PackageInfo::new(
                id.to_owned(),
                "1".to_owned(),
                PackageKind::Code,
                side,
                vec![id.to_owned()],
                vec![],
            )
        })
        .collect::<Vec<_>>();
    crate::load_state::with_test_package_inventory(packages, || {
        let mut alpha = PartRegistrar::new("alpha");
        let mut zeta = PartRegistrar::new("zeta");
        assert_eq!(
            alpha.declare_creative_tab(crate::CreativeTab::new(
                "cedar_works",
                "Cedar Works",
                "minecraft:oak_log",
                crate::TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(crate::CreativeTabRegistrationError::WrongSide)
        );
        assert!(
            zeta.declare_creative_tab(crate::CreativeTab::new(
                "cedar_works",
                "Cedar Works",
                "minecraft:oak_log",
                crate::TabOrder::After("minecraft:building_blocks".into()),
            ))
            .is_ok()
        );
        assert!(alpha.creative_tabs.is_empty());
        assert_eq!(zeta.creative_tabs[0].id, "zeta:cedar_works");
        assert!(
            alpha
                .refused
                .iter()
                .any(|refusal| refusal.contains("mod alpha"))
        );
    });
}
