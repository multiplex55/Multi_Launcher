use super::*;

// A 230 px viewport can intersect eight 36 px rows. Keep the working set
// smaller than the cache so the separate selected preview can stay resident.
const VISIBLE_ROWS: usize = 8;

impl ImageAssetPreview {
    pub(in crate::gpui_frontend::mkmacro::children::image_assets) fn library_scroll(
        &self,
    ) -> &gpui::ScrollHandle {
        &self.library_scroll
    }

    fn missing_rows<'a>(
        &self,
        rows: impl Iterator<Item = &'a MkImageRef>,
        offset: f32,
    ) -> Vec<MkImageRef> {
        // Filtering can shrink the list before GPUI clamps its scroll offset.
        let rows: Vec<_> = rows.collect();
        let first = ((-offset).max(0.) / 36.).floor() as usize;
        let last_page = rows.len().saturating_sub(VISIBLE_ROWS - 1);
        let visible: Vec<_> = rows.into_iter()
            .skip(first.min(last_page))
            .take(VISIBLE_ROWS)
            .collect();
        let available = PREVIEW_JOBS.saturating_sub(self.jobs.len());
        let missing = visible.iter().filter(|image| self.get(image).is_none()).count();
        if missing > available {
            self.waiting_for_load.set(true);
        }
        visible.iter().copied().filter(|image| self.get(image).is_none())
            .chain(visible.iter().copied().filter(|image| self.due(image, Instant::now())))
            .take(available)
            .cloned()
            .collect()
    }
}

impl Pane {
    pub(in crate::gpui_frontend::mkmacro::children::image_assets) fn library_thumbnail(
        &self,
        image: &MkImageRef,
    ) -> AnyElement {
        let cell = div().size(px(32.)).flex_shrink_0();
        match self
            .image_preview
            .as_ref()
            .and_then(|cache| cache.get(image))
        {
            Some(PreviewState::Ready(texture)) => {
                cell.child(gpui::img(texture.clone()).size_full())
            }
            Some(PreviewState::Failed(_)) => cell.child("!"),
            _ => cell,
        }
        .into_any_element()
    }

    pub(in crate::gpui_frontend::mkmacro::children::image_assets) fn queue_library_thumbnails(
        &self,
        selected: &str,
        query: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(cache) = &self.image_preview else {
            return;
        };
        let images = cache.missing_rows(
            self.image_assets
                .iter()
                .filter(|image| image_library_matches(image, selected, query)),
            f32::from(cache.library_scroll.offset().y),
        );
        if images.is_empty() {
            return;
        }
        let owner = cx.weak_entity();
        let generation = self.image_preview_request.clone();
        let mount = self.mount.clone();
        let draft = self
            .editor
            .as_ref()
            .map(|editor| editor.comment.entity_id());
        cx.defer(move |app| {
            let _ = owner.update(app, |pane, cx| {
                if !image_mount_current(&mount, &pane.mount)
                    || !Rc::ptr_eq(&generation, &pane.image_preview_request)
                    || !pane.editor.as_ref().is_some_and(|editor| {
                        Some(editor.comment.entity_id()) == draft
                            && matches!(editor.payload, action_draft::Payload::Image { .. })
                    })
                {
                    return;
                }
                for image in images {
                    pane.request_image_preview(image, cx);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn library_thumbnails_limit_work_to_visible_uncached_rows_and_available_jobs() {
        let mut cache = ImageAssetPreview::default();
        let rows: Vec<_> = (0..24)
            .map(|i| MkImageRef::new(format!("ref{i}.png")).unwrap())
            .collect();
        assert_eq!(cache.missing_rows(rows.iter(), -360.), rows[10..12]);
        assert_eq!(cache.missing_rows(rows[..3].iter(), -720.), rows[..2]);
        assert!(cache.begin(rows[10].clone(), Rc::new(())));
        assert_eq!(cache.missing_rows(rows.iter(), -360.), rows[11..12]);
        for image in &rows[11..18] {
            cache
                .entries
                .push_back((image.clone(), PreviewState::Failed("broken".into())));
        }
        assert!(cache.missing_rows(rows.iter(), -360.).is_empty());
        assert_eq!(cache.missing_rows(rows.iter(), -396.), rows[18..19]);
    }

    #[::core::prelude::v1::test]
    fn uncached_rows_precede_due_validations() {
        let mut cache = ImageAssetPreview::default();
        let rows: Vec<_> = (0..3).map(|i| MkImageRef::new(format!("ref{i}.png")).unwrap()).collect();
        let ticket = Rc::new(());
        assert!(cache.begin(rows[0].clone(), ticket.clone()));
        assert!(cache.finish(&rows[0], &ticket, Err("missing".into()), true));
        cache.validations.insert(rows[0].clone(), Validation {
            stamp: Stamp::Unavailable, checked: Instant::now() - VALIDATE_INTERVAL, ticket: None,
        });
        assert_eq!(cache.missing_rows(rows.iter(), 0.), rows[1..3]);
    }
}
