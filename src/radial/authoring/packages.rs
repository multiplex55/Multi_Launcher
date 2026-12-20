//! Side-effect-free package/legacy review and atomic draft acceptance.

use crate::radial::authoring::{
    AuthoringError, DraftGeneration, ManagedAssetAddition, RadialAuthoringSession,
};
use crate::radial::import::ImportPreview;
use crate::radial::model::{ConfigRevision, RadialDocument};
use crate::radial::package::{
    ImportPlan, PackageError, PackageManifest, PackagePayloadKind, SkinImportPlan, decode_mlradial,
    plan_import, plan_skin_import,
};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum ReviewedImport {
    Package(ImportPlan),
    Skin(SkinImportPlan),
    Legacy(ImportPreview),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingImport {
    pub review: ReviewedImport,
    pub revision: ConfigRevision,
    pub generation: DraftGeneration,
    pub disk_sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportAcceptError {
    DraftChanged,
    ExternalConflict,
    AssetBudget,
}

impl PendingImport {
    pub fn package(
        bytes: &[u8],
        session: &RadialAuthoringSession,
    ) -> Result<Self, PackageError> {
        let files = decode_mlradial(bytes)?;
        let manifest: PackageManifest = serde_json::from_slice(
            files
                .get(crate::radial::package::MANIFEST_FILE)
                .ok_or_else(|| {
                    PackageError::MissingFile(crate::radial::package::MANIFEST_FILE.into())
                })?,
        )
        .map_err(|error| PackageError::Malformed(error.to_string()))?;
        let review = match manifest.payload {
            PackagePayloadKind::MenuGraph => {
                ReviewedImport::Package(plan_import(files, &session.draft)?)
            }
            PackagePayloadKind::SkinBundle => {
                ReviewedImport::Skin(plan_skin_import(files, &session.draft)?)
            }
        };
        Ok(Self::new(review, session))
    }

    pub fn legacy(preview: ImportPreview, session: &RadialAuthoringSession) -> Self {
        Self::new(ReviewedImport::Legacy(preview), session)
    }

    fn new(review: ReviewedImport, session: &RadialAuthoringSession) -> Self {
        Self {
            review,
            revision: session.baseline.revision,
            generation: session.generation,
            disk_sha256: session.baseline.disk_sha256.0.clone(),
        }
    }

    pub fn plan(&self) -> Option<ImportPlan> {
        match &self.review {
            ReviewedImport::Package(plan) => Some(plan.clone()),
            ReviewedImport::Skin(_) => None,
            ReviewedImport::Legacy(preview) => Some(preview.apply_plan()),
        }
    }

    pub fn warnings(&self) -> Vec<String> {
        match &self.review {
            ReviewedImport::Package(plan) => plan
                .manifest
                .notices
                .iter()
                .map(|notice| notice.message.clone())
                .collect(),
            ReviewedImport::Skin(plan) => plan
                .manifest
                .notices
                .iter()
                .map(|notice| notice.message.clone())
                .collect(),
            ReviewedImport::Legacy(preview) => preview
                .warnings
                .iter()
                .map(|warning| format!("{warning:?}"))
                .collect(),
        }
    }

    pub fn destination(&self) -> String {
        match &self.review {
            ReviewedImport::Package(plan) => format!(
                "new menus: {}",
                plan.manifest
                    .root_menu_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ReviewedImport::Skin(plan) => format!("new skin: {}", plan.skin.name),
            ReviewedImport::Legacy(preview) => format!(
                "menu {}, skin {} ({})",
                preview.destination.menu_id,
                preview.destination.skin_id,
                preview.destination.display_name
            ),
        }
    }

    pub fn mappings(&self) -> Vec<String> {
        match &self.review {
            ReviewedImport::Package(plan) => remap_labels(&plan.remap),
            ReviewedImport::Skin(plan) => remap_labels(&plan.remap),
            ReviewedImport::Legacy(preview) => preview
                .mappings
                .iter()
                .map(|mapping| format!("{mapping:?}"))
                .collect(),
        }
    }

    /// Merge the reviewed graph into the current draft as exactly one undo
    /// unit. A changed draft or observed external publication requires a new
    /// preview so stale mappings can never be silently accepted.
    pub fn accept_create_new(
        self,
        session: &mut RadialAuthoringSession,
    ) -> Result<(), ImportAcceptError> {
        if session.conflict.is_some() {
            return Err(ImportAcceptError::ExternalConflict);
        }
        if session.baseline.revision != self.revision
            || session.baseline.disk_sha256.0 != self.disk_sha256
            || session.generation != self.generation
        {
            return Err(ImportAcceptError::DraftChanged);
        }
        let mut candidate = (*session.draft).clone();
        let mut mutations = session.pending_assets.clone();
        let (records, assets) = match &self.review {
            ReviewedImport::Package(plan) => {
                merge_create_new(&mut candidate, &plan.document);
                (&plan.document.assets, &plan.assets)
            }
            ReviewedImport::Skin(plan) => {
                candidate.skins.push(plan.skin.clone());
                candidate.assets.extend(plan.asset_records.clone());
                (&plan.asset_records, &plan.assets)
            }
            ReviewedImport::Legacy(preview) => {
                let plan = preview.apply_plan();
                merge_create_new(&mut candidate, &plan.document);
                return accept_candidate(
                    session,
                    candidate,
                    mutations,
                    &plan.document.assets,
                    &plan.assets,
                );
            }
        };
        for record in records {
            if let Some((_, bytes)) = assets.iter().find(|(path, bytes)| {
                path.starts_with("assets/")
                    && crate::radial::package::sha256_hex(bytes) == record.content_sha256
                    && bytes.len() as u64 == record.byte_len
            }) {
                mutations
                    .additions
                    .retain(|addition| addition.record.id != record.id);
                mutations.additions.push(ManagedAssetAddition {
                    record: record.clone(),
                    bytes: Arc::from(bytes.clone()),
                });
            }
        }
        session
            .replace_document_and_assets_atomic(candidate, mutations)
            .map_err(|error| match error {
                AuthoringError::AssetBudgetExceeded => ImportAcceptError::AssetBudget,
                _ => ImportAcceptError::DraftChanged,
            })
    }
}

fn remap_labels(remap: &crate::radial::package::IdRemap) -> Vec<String> {
    [
        ("Menu", &remap.menus),
        ("Skin", &remap.skins),
        ("Ring", &remap.rings),
        ("Cell", &remap.cells),
        ("Asset", &remap.assets),
        ("Shortcut", &remap.shortcuts),
        ("Hotstring", &remap.hotstrings),
        ("Context rule", &remap.contexts),
        ("Trigger", &remap.triggers),
    ]
    .into_iter()
    .flat_map(|(kind, entries)| entries.iter().map(move |(from, to)| format!("{kind} {from} → {to}")))
    .collect()
}

fn accept_candidate(
    session: &mut RadialAuthoringSession,
    candidate: RadialDocument,
    mut mutations: crate::radial::authoring::AssetMutations,
    records: &[crate::radial::model::AssetRecord],
    assets: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Result<(), ImportAcceptError> {
    for record in records {
        if let Some((_, bytes)) = assets.iter().find(|(path, bytes)| {
            path.starts_with("assets/")
                && crate::radial::package::sha256_hex(bytes) == record.content_sha256
                && bytes.len() as u64 == record.byte_len
        }) {
            mutations
                .additions
                .retain(|addition| addition.record.id != record.id);
            mutations.additions.push(ManagedAssetAddition {
                record: record.clone(),
                bytes: Arc::from(bytes.clone()),
            });
        }
    }
    session
        .replace_document_and_assets_atomic(candidate, mutations)
        .map_err(|error| match error {
            AuthoringError::AssetBudgetExceeded => ImportAcceptError::AssetBudget,
            _ => ImportAcceptError::DraftChanged,
        })
}

fn merge_create_new(target: &mut RadialDocument, imported: &RadialDocument) {
    target.menus.extend(imported.menus.clone());
    target.skins.extend(imported.skins.clone());
    target.assets.extend(imported.assets.clone());
    target.context_rules.extend(imported.context_rules.clone());
    target
        .custom_triggers
        .extend(imported.custom_triggers.clone());
}
