//! Legacy editor access to shared radial skin authoring.
 pub(super) use crate::radial::authoring::skin::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radial::authoring::{AuthoringSnapshot, DiskSha256, RadialAuthoringSession};
    use crate::radial::model::RadialDocument;

    #[test]
    fn creating_skin_undo_redo_restores_prior_and_created_selection() {
        use crate::radial::authoring::StableSelection;

        let document = RadialDocument::starter();
        let prior = StableSelection::Menu(document.default_menu_id.clone());
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(
            std::sync::Arc::new(document.clone()),
            "test",
        ));
        session.select(Some(prior.clone()));
        let generation = session.generation;
        let created = create_skin(&mut session, "Created skin").unwrap();
        let created_selection = StableSelection::Skin(created.clone());
        let after = session.draft.clone();
        assert_eq!(session.generation.0, generation.0 + 1);
        assert_eq!(session.acceptance_history_depths(), (1, 0));
        assert_eq!(session.selection, Some(created_selection.clone()));
        assert!(session.undo());
        assert_eq!(*session.draft, document);
        assert_eq!(session.selection, Some(prior));
        assert!(session.redo());
        assert_eq!(*session.draft, *after);
        assert_eq!(session.selection, Some(created_selection));
        assert_eq!(session.acceptance_history_depths(), (1, 0));
    }

    #[test]
    fn duplicating_skin_undo_redo_restores_prior_and_duplicated_selection() {
        use crate::radial::authoring::StableSelection;

        let document = RadialDocument::starter();
        let source = document.skins[0].id.clone();
        let prior = StableSelection::Skin(source.clone());
        let source_style = document.skins[0].style.clone();
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(
            std::sync::Arc::new(document.clone()),
            "test",
        ));
        session.select(Some(prior.clone()));
        let generation = session.generation;
        let duplicated = duplicate_skin(&mut session, &source).unwrap();
        let duplicated_selection = StableSelection::Skin(duplicated.clone());
        let after = session.draft.clone();
        assert_eq!(session.generation.0, generation.0 + 1);
        assert_eq!(session.acceptance_history_depths(), (1, 0));
        assert_eq!(session.selection, Some(duplicated_selection.clone()));
        assert_eq!(
            session
                .draft
                .skins
                .iter()
                .find(|skin| skin.id == duplicated)
                .unwrap()
                .style,
            source_style,
        );
        assert!(session.undo());
        assert_eq!(*session.draft, document);
        assert_eq!(session.selection, Some(prior));
        assert!(session.redo());
        assert_eq!(*session.draft, *after);
        assert_eq!(session.selection, Some(duplicated_selection));
        assert_eq!(session.acceptance_history_depths(), (1, 0));
    }

    #[test]
    fn every_full_scope_field_roundtrips_inherit_set_clear_and_reports_provenance() {
        let document = RadialDocument::starter();
        let revision = document.revision;
        let skin = document.skins[0].id.clone();
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot {
            document: std::sync::Arc::new(document),
            revision,
            disk_sha256: DiskSha256("test".into()),
        });
        let scope = StyleScope::Skin(skin);
        let initial = rows(&session.draft, &scope).unwrap();
        assert_eq!(initial.len(), 72);
        for row in initial {
            set_override(
                &mut session,
                &scope,
                &row.section,
                &row.field,
                row.inherited.clone(),
            )
            .unwrap();
            set_override(
                &mut session,
                &scope,
                &row.section,
                &row.field,
                clear_value(),
            )
            .unwrap();
            set_override(
                &mut session,
                &scope,
                &row.section,
                &row.field,
                inherit_value(),
            )
            .unwrap();
        }
        let menu_scope = StyleScope::Menu(session.draft.menus[0].id.clone());
        assert!(
            rows(&session.draft, &menu_scope)
                .unwrap()
                .iter()
                .all(|row| row.source.is_some())
        );
        let encoded = serde_json::to_vec(&*session.draft).unwrap();
        let decoded: RadialDocument = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, *session.draft);
    }

    #[test]
    fn every_style_field_has_an_explicit_ergonomic_control() {
        let document = RadialDocument::starter();
        let scope = StyleScope::Skin(document.skins[0].id.clone());
        let fields: std::collections::BTreeMap<_, _> = rows(&document, &scope)
            .unwrap()
            .into_iter()
            .map(|row| {
                let kind = control_kind(&row.section, &row.field)
                    .unwrap_or_else(|| panic!("missing control for {}.{}", row.section, row.field));
                ((row.section, row.field), kind)
            })
            .collect();
        assert_eq!(fields.len(), 72);
        assert_eq!(
            fields.get(&("effects".into(), "emphasize_selection".into())),
            Some(&StyleControlKind::Toggle)
        );
        assert_eq!(
            fields.get(&("text".into(), "bold".into())),
            Some(&StyleControlKind::Toggle)
        );
        assert_eq!(
            fields.get(&("text".into(), "color".into())),
            Some(&StyleControlKind::Color)
        );
        assert_eq!(
            fields.get(&("text".into(), "font_family".into())),
            Some(&StyleControlKind::Font)
        );
        assert_eq!(
            fields.get(&("text".into(), "shadow_offset".into())),
            Some(&StyleControlKind::Offset)
        );
        assert_eq!(
            fields.get(&("quality".into(), "shape".into())),
            Some(&StyleControlKind::Quality)
        );
        assert_eq!(
            fields.get(&("sounds".into(), "on_show".into())),
            Some(&StyleControlKind::Resource)
        );
        assert_eq!(
            fields.get(&("images".into(), "icon_opacity".into())),
            Some(&StyleControlKind::Opacity)
        );
    }

    #[test]
    fn referenced_skin_delete_is_blocked_with_usage_paths() {
        let document = RadialDocument::starter();
        let revision = document.revision;
        let skin = document.skins[0].id.clone();
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot {
            document: std::sync::Arc::new(document),
            revision,
            disk_sha256: DiskSha256("test".into()),
        });
        let impact = delete_skin(&mut session, &skin).unwrap_err();
        assert!(impact.paths.iter().any(|path| path.contains("skin_id")));
        assert!(
            session
                .draft
                .skins
                .iter()
                .any(|candidate| candidate.id == skin)
        );
    }

    #[test]
    fn icon_resource_index_roundtrips_through_typed_style_control() {
        let document = RadialDocument::starter();
        let skin = document.skins[0].id.clone();
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(
            std::sync::Arc::new(document),
            "test",
        ));
        let scope = StyleScope::Skin(skin);
        let media = crate::radial::model::MediaReference::IconResource {
            path: "shell32.dll".into(),
            index: 42,
        };
        set_override(
            &mut session,
            &scope,
            "images",
            "center_image",
            with_payload(serde_json::to_value(media.clone()).unwrap()),
        )
        .unwrap();
        let row = rows(&session.draft, &scope)
            .unwrap()
            .into_iter()
            .find(|row| row.section == "images" && row.field == "center_image")
            .unwrap();
        let decoded: crate::radial::model::Override<crate::radial::model::MediaReference> =
            serde_json::from_value(row.current).unwrap();
        assert_eq!(decoded, crate::radial::model::Override::Value(media));
    }
}
