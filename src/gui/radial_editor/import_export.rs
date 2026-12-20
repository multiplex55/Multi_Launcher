//! Legacy editor adapter for shared package review and draft acceptance.
pub(super) use crate::radial::authoring::packages::PendingImport;
#[cfg(test)]
use crate::radial::authoring::packages::ImportAcceptError;
#[cfg(test)]
use crate::radial::package::{decode_mlradial, PackageError};
#[cfg(test)]
use crate::radial::model::RadialDocument;
#[cfg(test)]
use crate::radial::authoring::RadialAuthoringSession;
#[cfg(test)]
use std::sync::Arc;

#[cfg(test)]
pub(super) fn export_bytes(
    document: &RadialDocument,
    roots: &[crate::radial::model::MenuId],
    assets: &std::collections::BTreeMap<crate::radial::model::AssetId, Vec<u8>>,
) -> Result<Vec<u8>, PackageError> {
    let plan: crate::radial::package::ExportPlan =
        crate::radial::package::plan_export(document, roots, assets, Vec::new())?;
    crate::radial::package::encode_mlradial(&plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radial::authoring::{AuthoringSnapshot, DiskSha256};
    use crate::radial::package::{ExportPlan, encode_mlradial};
    use std::collections::BTreeMap;

    fn session() -> RadialAuthoringSession {
        let document = RadialDocument::starter();
        RadialAuthoringSession::new(AuthoringSnapshot {
            revision: document.revision,
            document: Arc::new(document),
            disk_sha256: DiskSha256("disk".into()),
        })
    }

    #[test]
    fn package_preview_does_not_mutate_and_accept_is_one_undo_unit() {
        let source = RadialDocument::starter();
        let bytes = export_bytes(
            &source,
            std::slice::from_ref(&source.default_menu_id),
            &BTreeMap::new(),
        )
        .unwrap();
        let mut target = session();
        let before = target.draft.clone();
        let preview = PendingImport::package(&bytes, &target).unwrap();
        assert_eq!(target.draft, before);
        preview.accept_create_new(&mut target).unwrap();
        assert_eq!(
            target.draft.menus.len(),
            before.menus.len() + source.menus.len()
        );
        assert!(target.undo());
        assert_eq!(target.draft, before);
    }

    #[test]
    fn changed_draft_and_hostile_or_unsupported_package_are_rejected() {
        let mut target = session();
        let source = RadialDocument::starter();
        let bytes = export_bytes(
            &source,
            std::slice::from_ref(&source.default_menu_id),
            &BTreeMap::new(),
        )
        .unwrap();
        let preview = PendingImport::package(&bytes, &target).unwrap();
        target.generation.0 += 1;
        assert_eq!(
            preview.accept_create_new(&mut target),
            Err(ImportAcceptError::DraftChanged)
        );
        assert!(PendingImport::package(b"not a zip", &target).is_err());

        let mut files = decode_mlradial(&bytes).unwrap();
        let mut manifest: crate::radial::package::PackageManifest =
            serde_json::from_slice(files.get(crate::radial::package::MANIFEST_FILE).unwrap())
                .unwrap();
        manifest.package_version += 1;
        files.insert(
            crate::radial::package::MANIFEST_FILE.into(),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        );
        let unsupported = encode_mlradial(&ExportPlan { manifest, files }).unwrap();
        assert!(matches!(
            PendingImport::package(&unsupported, &target),
            Err(PackageError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn unreferenced_skin_bundle_merges_without_a_menu_and_undoes_atomically() {
        let mut source = RadialDocument::starter();
        let mut unreferenced = source.skins[0].clone();
        unreferenced.id = crate::radial::model::SkinId::new("unreferenced-skin");
        unreferenced.name = "Unreferenced".into();
        source.skins.push(unreferenced);
        let plan = crate::radial::package::plan_skin_export(
            &source,
            &source.skins[1].id,
            &BTreeMap::new(),
            Vec::new(),
        )
        .unwrap();
        let bytes = crate::radial::package::encode_mlradial(&plan).unwrap();
        let mut target = session();
        let before_menus = target.draft.menus.clone();
        let preview = PendingImport::package(&bytes, &target).unwrap();
        assert!(preview.plan().is_none());
        preview.accept_create_new(&mut target).unwrap();
        assert_eq!(target.draft.menus, before_menus);
        assert!(
            target
                .draft
                .skins
                .iter()
                .any(|skin| skin.name == "Unreferenced")
        );
        assert!(target.undo());
        assert!(
            !target
                .draft
                .skins
                .iter()
                .any(|skin| skin.name == "Unreferenced")
        );
    }

    #[test]
    fn imported_managed_media_is_staged_and_undoes_with_the_skin() {
        use base64::Engine;
        use crate::radial::model::{AssetId, AssetRecord, MediaKind, MediaReference, Override};
        use crate::radial::package::{encode_mlradial, plan_skin_export, sha256_hex};

        let mut source = RadialDocument::starter();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
            .unwrap();
        let id = AssetId::new("package-image");
        source.assets.push(AssetRecord {
            id: id.clone(),
            kind: MediaKind::Image,
            relative_path: "package-image.png".into(),
            content_sha256: sha256_hex(&bytes),
            byte_len: bytes.len() as u64,
        });
        source.skins[0].style.values.images.center_image =
            Override::Value(MediaReference::Managed { asset_id: id.clone() });
        let plan = plan_skin_export(
            &source, &source.skins[0].id, &BTreeMap::from([(id, bytes)]), Vec::new(),
        ).unwrap();
        let mut target = session();
        let before = target.draft.clone();
        let preview = PendingImport::package(&encode_mlradial(&plan).unwrap(), &target).unwrap();
        assert!(target.pending_assets.is_empty());
        preview.accept_create_new(&mut target).unwrap();
        assert_eq!(target.pending_assets.additions.len(), 1);
        assert!(target.undo());
        assert_eq!(target.draft, before);
        assert!(target.pending_assets.is_empty());
        assert!(target.redo());
        assert_eq!(target.pending_assets.additions.len(), 1);
    }
}
