//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

impl CreativeTabsRegistrar for PartRegistrar {
    fn declare_creative_tab(
        &mut self,
        tab: CreativeTab,
    ) -> Result<(), crate::CreativeTabRegistrationError> {
        let id = match self.declaration_id(&tab.id) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return Err(crate::CreativeTabRegistrationError::InvalidId);
            }
        };
        let result = (|| {
            if id.starts_with("minecraft:") {
                return Err(crate::CreativeTabRegistrationError::InvalidId);
            }
            if self.declaration_side_not_both(&id) {
                return Err(crate::CreativeTabRegistrationError::WrongSide);
            }
            if self.creative_tabs.iter().any(|declared| declared.id == id) {
                return Err(crate::CreativeTabRegistrationError::Duplicate);
            }
            if tab.title.is_empty() {
                return Err(crate::CreativeTabRegistrationError::EmptyTitle);
            }
            let icon = match self.declaration_id(&tab.icon) {
                Ok(icon) => icon,
                Err(_) => return Err(crate::CreativeTabRegistrationError::InvalidIcon),
            };
            let (before, anchor_raw) = match &tab.order {
                TabOrder::Before(anchor) => (true, anchor.as_str()),
                TabOrder::After(anchor) => (false, anchor.as_str()),
                _ => unreachable!("TabOrder: unhandled variant"),
            };
            let anchor = match self.declaration_id(anchor_raw) {
                Ok(anchor) => anchor,
                Err(_) => return Err(crate::CreativeTabRegistrationError::InvalidAnchor),
            };
            let order = if before {
                TabOrder::Before(anchor)
            } else {
                TabOrder::After(anchor)
            };
            self.creative_tabs.push(CreativeTabDeclaration::new(
                self.mod_id.to_owned(),
                CreativeTab::new(id, tab.title.as_str(), icon, order),
            ));
            Ok(())
        })();
        if let Err(error) = &result {
            self.refused.push(format!(
                "mod {} creative tab {:?}: {error:?}",
                self.mod_id, tab.id
            ));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CreativeTabRegistrationError;

    fn tab(id: &str, title: &str, icon: &str, order: TabOrder) -> CreativeTab {
        CreativeTab::new(id, title, icon, order)
    }

    /// Bare ids and explicit namespaces succeed and appear in declarations;
    /// duplicate, `minecraft:`, malformed, empty-title, malformed icon or
    /// anchor refuse, naming the mod; the good declarations stand.
    #[test]
    fn creative_tab_declarations_validate() {
        let mut registrar = PartRegistrar::new("example");
        registrar
            .declare_creative_tab(tab(
                "cedar_works",
                "Cedar Works",
                "cedar_log",
                TabOrder::After("minecraft:building_blocks".into()),
            ))
            .unwrap();
        registrar
            .declare_creative_tab(tab(
                "foreign:cedar_works",
                "Foreign Cedar",
                "foreign:cedar_log",
                TabOrder::Before("minecraft:building_blocks".into()),
            ))
            .unwrap();
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "minecraft:cedar_works",
                "Nope",
                "minecraft:oak_log",
                TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(CreativeTabRegistrationError::InvalidId)
        );
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "Not An Id",
                "Nope",
                "example:cedar_log",
                TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(CreativeTabRegistrationError::InvalidId)
        );
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "cedar_works",
                "Again",
                "example:cedar_log",
                TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(CreativeTabRegistrationError::Duplicate)
        );
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "empty_title",
                "",
                "example:cedar_log",
                TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(CreativeTabRegistrationError::EmptyTitle)
        );
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "bad_icon",
                "Bad Icon",
                "Not An Id",
                TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(CreativeTabRegistrationError::InvalidIcon)
        );
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "bad_anchor",
                "Bad Anchor",
                "example:cedar_log",
                TabOrder::After("Not An Id".into()),
            )),
            Err(CreativeTabRegistrationError::InvalidAnchor)
        );
        assert_eq!(registrar.creative_tabs.len(), 2);
        let declared = &registrar.creative_tabs[0];
        assert_eq!(
            (declared.mod_id.as_str(), declared.id.as_str()),
            ("example", "example:cedar_works")
        );
        assert_eq!(declared.title, "Cedar Works");
        assert_eq!(declared.icon, "example:cedar_log");
        assert_eq!(
            declared.order,
            TabOrder::After("minecraft:building_blocks".into())
        );
        assert_eq!(
            (
                registrar.creative_tabs[1].mod_id.as_str(),
                registrar.creative_tabs[1].id.as_str()
            ),
            ("example", "foreign:cedar_works")
        );
        assert!(
            registrar
                .refused
                .iter()
                .all(|refusal| refusal.contains("mod example"))
        );
        assert_eq!(registrar.refused.len(), 6);
    }

    /// Fake-host / test registrar parity: attributes record through
    /// `PartRegistrar` the same way; there is no separate FakeHost recording
    /// for attribute declarations. Creative tabs follow that shape.
    #[test]
    fn creative_tab_registration_records_on_the_test_registrar() {
        let mut registrar = PartRegistrar::new("example");
        registrar
            .declare_creative_tab(tab(
                "example:cedar_works",
                "Cedar Works",
                "example:cedar_log",
                TabOrder::After("minecraft:building_blocks".into()),
            ))
            .unwrap();
        assert_eq!(registrar.creative_tabs.len(), 1);
        assert_eq!(registrar.creative_tabs[0].id, "example:cedar_works");
        assert_eq!(
            registrar.declare_creative_tab(tab(
                "example:cedar_works",
                "Cedar Works",
                "example:cedar_log",
                TabOrder::After("minecraft:building_blocks".into()),
            )),
            Err(CreativeTabRegistrationError::Duplicate)
        );
        assert!(
            registrar
                .refused
                .iter()
                .any(|refusal| refusal.contains("mod example"))
        );
    }
}
