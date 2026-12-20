//! Menu-scoped appearance proposals and bounded gallery demand.
use super::*;
use multi_launcher::radial::{appearance::{self, BUILTIN_SKINS}, gallery::*, model::{MenuId, SkinDefinition, SkinId}};
use gpui_kit::RenderImage;
use std::{collections::BTreeMap, sync::atomic::{AtomicBool, Ordering}};
use multi_launcher::hotkey::launcher_invocation::exclusive_owners;

#[derive(Clone, PartialEq)]
struct Entry {
    skin: SkinDefinition,
    builtin: Option<usize>,
    key: GalleryContentKey,
}

#[derive(Clone, PartialEq, Eq)]
struct Receipt {
    session: authoring::AuthoringSessionId,
    generation: authoring::DraftGeneration,
    selection: Option<StableSelection>,
    destination: Option<MenuId>,
    interest: u64,
}

impl Receipt {
    fn capture(view: &Designer) -> Self {
        Self { session: view.session.editor_session, generation: view.session.generation,
            selection: view.session.selection.clone(), destination: view.gallery.destination.clone(), interest: view.gallery.interest }
    }

    fn current(&self, view: &Designer) -> bool { *self == Self::capture(view) }
}

#[derive(Default)]
pub(super) struct AppearanceAdmission {
    pub(super) closed_or_retired: bool,
    pub(super) prompt_or_delete: bool,
    pub(super) conflict_or_pending: bool,
    pub(super) package_or_picker: bool,
    pub(super) native_or_owner: bool,
    pub(super) fenced: bool,
}

impl AppearanceAdmission {
    pub(super) fn allowed(&self) -> bool {
        !(self.closed_or_retired || self.prompt_or_delete || self.conflict_or_pending
            || self.package_or_picker || self.native_or_owner || self.fenced)
    }
}

pub(super) struct Choice {
    pub token: u64,
    session: authoring::AuthoringSessionId,
    generation: authoring::DraftGeneration,
    selection: Option<StableSelection>,
    pub destination: MenuId,
    pub skin: SkinId,
    candidate: Arc<RadialDocument>,
    entry: Entry,
}

struct Tile {
    image: Result<Arc<RenderImage>, String>,
    bytes: usize,
    touched: u64,
}

#[derive(Default)]
pub(super) struct Gallery {
    destination: Option<MenuId>,
    source: Option<(authoring::AuthoringSessionId, authoring::DraftGeneration, u32, u64)>,
    entries: Vec<Entry>,
    cache: BTreeMap<GalleryContentKey, Tile>,
    pending: Option<GalleryCorrelation>,
    interest: u64,
    live: Arc<AtomicBool>,
    serial: u64,
    clock: u64,
    revision: u64,
    page: usize,
    active: bool,
    pub choice: Option<Choice>,
    pub prepared: Option<u64>,
    reset_descendants: bool,
}

fn selected_menu(selection: Option<&StableSelection>) -> Option<MenuId> {
    match selection? {
        StableSelection::Menu(id) => Some(id.clone()),
        StableSelection::Ring { menu_id, .. } | StableSelection::Cell { menu_id, .. } => Some(menu_id.clone()),
        StableSelection::CellSet(cells) => Some(cells.primary.menu_id.clone()),
        _ => None,
    }
}

impl Gallery {
    pub(super) fn synchronize(&mut self, session: &RadialAuthoringSession, dpi: f32) { self.sync(session, dpi); }

    pub(super) fn destination(&self) -> Option<MenuId> { self.destination.clone() }

    pub(super) fn retire(&mut self) {
        self.live.store(false, Ordering::Release);
        self.pending = None;
        self.active = false;
        self.choice = None;
        self.prepared = None;
        self.source = None;
    }

    pub(super) fn suspend(&mut self, cancel_proposal: bool) {
        if self.active { self.interest = self.interest.wrapping_add(1); }
        self.live.store(false, Ordering::Release);
        self.pending = None;
        self.active = false;
        if cancel_proposal { self.choice = None; self.prepared = None; }
    }

    fn refresh_resources(&mut self) {
        self.suspend(true);
        self.revision = self.revision.wrapping_add(1);
        self.cache.clear();
        self.source = None;
    }

    fn sync(&mut self, session: &RadialAuthoringSession, dpi: f32) {
        if let Some(menu) = selected_menu(session.selection.as_ref()) {
            self.destination = Some(menu);
        }
        self.destination = self.destination.take().filter(|id| session.draft.menus.iter().any(|menu| &menu.id == id));
        if self.choice.as_ref().is_some_and(|c| !self.current(c, session)) {
            self.choice = None;
            self.prepared = None;
        }
        let dpi = (dpi * 1000.0).round().clamp(1.0, 4000.0) as u32;
        let source = (session.editor_session, session.generation, dpi, self.revision);
        if self.active && self.source == Some(source) { return; }
        self.active = true;
        self.live.store(false, Ordering::Release);
        self.live = Arc::new(AtomicBool::new(true));
        self.pending = None;
        self.interest = self.interest.wrapping_add(1);
        self.source = Some(source);
        let mut skins: Vec<_> = BUILTIN_SKINS.iter().enumerate().map(|(i, p)| (p.definition(), Some(i))).collect();
        skins.extend(session.draft.skins.iter().cloned().map(|s| (s, None)));
        self.entries = skins.into_iter().map(|(skin, builtin)| {
            let key = content_key(&skin, &session.draft, &session.pending_assets, dpi, self.revision);
            Entry { skin, builtin, key }
        }).collect();
        self.page = self.page.min(self.entries.len().saturating_sub(1) / 4);
        let refresh = self.choice.as_ref().and_then(|choice| self.entries.iter().position(|entry|
            entry.builtin == choice.entry.builtin && entry.skin == choice.entry.skin && entry.key != choice.entry.key));
        if let Some(index) = refresh { let _ = self.choose(session, index); }
    }

    fn current(&self, choice: &Choice, session: &RadialAuthoringSession) -> bool {
        choice.session == session.editor_session && choice.generation == session.generation
            && choice.selection == session.selection && self.destination.as_ref() == Some(&choice.destination)
            && selected_menu(session.selection.as_ref()).is_none_or(|id| id == choice.destination)
    }

    pub(super) fn proposal(&self, session: &RadialAuthoringSession) -> Option<&Choice> {
        self.choice.as_ref().filter(|choice| self.current(choice, session))
    }

    pub(super) fn native_available(&self, session: &RadialAuthoringSession) -> bool {
        self.proposal(session).is_none()
    }

    pub(super) fn document(&self, session: &RadialAuthoringSession) -> Arc<RadialDocument> {
        self.proposal(session).map_or_else(|| Arc::clone(&session.draft), |c| Arc::clone(&c.candidate))
    }

    fn choose(&mut self, session: &RadialAuthoringSession, index: usize) -> Result<(), String> {
        let destination = self.destination.clone().ok_or("Select a destination menu first.")?;
        let entry = self.entries.get(index).ok_or("Appearance no longer exists.")?.clone();
        let candidate = if entry.builtin.is_some() {
            appearance::preset_candidate(&session.draft, &destination, &entry.skin)?
        } else {
            if !session.draft.skins.iter().any(|skin| skin == &entry.skin) {
                return Err("Authored skin changed.".into());
            }
            let mut candidate = (*session.draft).clone();
            candidate.menus.iter_mut().find(|menu| menu.id == destination).ok_or("Menu missing.")?.skin_id = entry.skin.id.clone();
            candidate
        };
        multi_launcher::radial::validation::validate(&candidate).map_err(|e| format!("{e:?}"))?;
        let skin = candidate.menus.iter().find(|m| m.id == destination).ok_or("Menu missing.")?.skin_id.clone();
        self.serial = self.serial.wrapping_add(1);
        self.choice = Some(Choice { token: self.serial, session: session.editor_session, generation: session.generation,
            selection: session.selection.clone(), destination, skin, candidate: Arc::new(candidate), entry });
        self.prepared = None;
        Ok(())
    }

    fn apply(&mut self, session: &mut RadialAuthoringSession) -> Result<(), String> {
        let choice = self.proposal(session).ok_or("Appearance proposal is stale.")?;
        if self.prepared != Some(choice.token) { return Err("Preview this appearance before applying it.".into()); }
        let candidate = (*choice.candidate).clone();
        session.replace_document_atomic(candidate).map_err(|e| format!("{e:?}"))?;
        self.choice = None;
        self.prepared = None;
        self.source = None;
        Ok(())
    }

    pub(super) fn accept(&mut self, reply: GalleryReply, session: &RadialAuthoringSession) -> bool {
        if self.pending != Some(reply.correlation) { return false; }
        self.pending = None;
        let c = reply.correlation;
        if !self.active || c.editor_session != session.editor_session || c.draft_generation != session.generation
            || c.interest_generation != self.interest || !self.entries.iter().any(|entry| entry.key == c.key) { return false; }
        self.clock = self.clock.wrapping_add(1);
        let mut bytes = 0;
        let image = reply.result.and_then(|tile| {
            let size = tile.raster.image.as_raw().len();
            if size > MAX_GALLERY_BYTES { return Err("Thumbnail exceeds gallery budget.".into()); }
            let pixels = super::super::screenshot_editor::bgra_for_render_image(&tile.raster.image).ok_or("Could not display thumbnail.")?;
            bytes = size;
            Ok(Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])))
        });
        self.cache.insert(c.key, Tile { image, bytes, touched: self.clock });
        self.evict();
        true
    }

    fn evict(&mut self) {
        while self.cache.len() > MAX_GALLERY_ENTRIES || self.cache.values().map(|t| t.bytes).sum::<usize>() > MAX_GALLERY_BYTES {
            let Some(key) = self.cache.iter().min_by_key(|(key, tile)| (tile.touched, **key)).map(|(key, _)| *key) else { break; };
            self.cache.remove(&key);
        }
    }

    fn demand(&mut self, session: &RadialAuthoringSession, client: &AuthoringClient) {
        if !self.active || self.pending.is_some() { return; }
        let Some(entry) = self.entries.iter().skip(self.page * 4).take(4).find(|e| !self.cache.contains_key(&e.key)) else { return; };
        let key = entry.key;
        let document = Arc::new(demonstration(entry.skin.clone(), &session.draft));
        let Ok(assets) = multi_launcher::radial::assets::ManagedAssetOverlay::validated(session.pending_assets.additions.iter()
            .map(|a| (a.record.clone(), Arc::clone(&a.bytes)))) else { return; };
        self.serial = self.serial.wrapping_add(1);
        let correlation = GalleryCorrelation { request_id: self.serial, editor_session: session.editor_session,
            draft_generation: session.generation, interest_generation: self.interest, key };
        let request = GalleryRequest { correlation, document, projection: multi_launcher::radial::preparation::PreviewProjection { assets, ..Default::default() }, interest: Arc::clone(&self.live) };
        if client.try_send_gallery(request).is_ok() { self.pending = Some(correlation); }
    }

    fn change_page(&mut self, page: usize) {
        if page == self.page { return; }
        self.live.store(false, Ordering::Release);
        self.live = Arc::new(AtomicBool::new(true));
        self.pending = None;
        self.interest = self.interest.wrapping_add(1);
        self.page = page;
    }

    fn simple_edit(&mut self, session: &mut RadialAuthoringSession, edit: appearance::SimpleEdit) -> Result<(), String> {
        let destination = self.destination.as_ref().ok_or("Select a destination menu first.")?;
        let candidate = appearance::simple_candidate(&session.draft, destination, &edit)?;
        session.replace_document_atomic(candidate).map_err(|e| format!("{e:?}"))?;
        self.choice = None;
        self.prepared = None;
        Ok(())
    }
}

impl Designer {
    pub(super) fn suspend_hidden_gallery(&mut self) {
        if !work_area::gallery_visible(&self.work_area.preferences) {
            if self.gallery.choice.is_some() { self.retire_proposal_preview(); }
            self.gallery.suspend(true);
        }
    }

    fn appearance_blocked(&self, cx: &Context<Self>) -> bool {
        self.appearance_blocked_with_picker(cx, None)
    }

    fn appearance_blocked_with_picker(&self, cx: &Context<Self>, picker: Option<&Arc<()>>) -> bool {
        let own_picker = self.style_picker.as_ref().zip(picker)
            .is_some_and(|(active, token)| Arc::ptr_eq(active, token));
        !AppearanceAdmission {
            closed_or_retired: self.retired || self.session.is_closed(),
            prompt_or_delete: self.prompt_close || self.delete_target.is_some(),
            conflict_or_pending: self.session.conflict.is_some() || self.session.pending_native_preview.is_some(),
            package_or_picker: self.package_blocks_bulk() || (self.style_picker.is_some() && !own_picker)
                || self.action_picker.is_some() || self.item_input.is_some(),
            native_or_owner: self.native_preview_active() || self.session.native_preview_may_be_open
                || exclusive_owners() != 0 || !self.root.upgrade().is_some_and(|root| root.read(cx).radial_runtime.idle()),
            fenced: self.admission.is_fenced(),
        }.allowed()
    }

    pub(super) fn appearance_available(&self, cx: &Context<Self>) -> bool {
        !self.appearance_blocked(cx) && !self.session.is_initial_snapshot_pending() && self.session.pending_request.is_none()
    }

    pub(super) fn appearance_available_for_picker(&self, cx: &Context<Self>, picker: &Arc<()>) -> bool {
        self.style_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, picker))
            && !self.appearance_blocked_with_picker(cx, Some(picker))
            && !self.session.is_initial_snapshot_pending() && self.session.pending_request.is_none()
    }

    fn gallery_permit(&self, receipt: &Receipt, cx: &Context<Self>) -> Option<crate::gpui_restart::EffectPermit> {
        if !work_area::gallery_visible(&self.work_area.preferences) || !self.appearance_available(cx) || !receipt.current(self) { return None; }
        self.admission.admit()
    }

    pub(super) fn synchronize_gallery(&mut self, dpi: f32, cx: &Context<Self>) {
        self.synchronize_style(cx);
        if work_area::gallery_visible(&self.work_area.preferences) && self.appearance_available(cx) {
            self.gallery.synchronize(&self.session, dpi);
        } else {
            let cancel = !work_area::gallery_visible(&self.work_area.preferences) || self.appearance_blocked(cx);
            if cancel && self.gallery.choice.is_some() { self.retire_proposal_preview(); }
            self.gallery.suspend(cancel);
        }
    }

    fn simple_action(&mut self, receipt: &Receipt, edit: appearance::SimpleEdit, cx: &mut Context<Self>) {
        if !work_area::gallery_visible(&self.work_area.preferences) || !self.appearance_available(cx) || !receipt.current(self) { return; }
        let Some(_permit) = self.admission.admit() else { return; };
        if !self.apply_name(cx) || !receipt.current(self) || !self.appearance_available(cx) { return; }
        self.retire_test_authority();
        self.status = self.gallery.simple_edit(&mut self.session, edit).err();
        self.retire_embedded_preview();
        cx.notify();
    }

    pub(super) fn simple_appearance_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        use appearance::{SimpleControl as C, SimpleEdit as E};
        let mut panel = div().flex().flex_col().gap_1();
        if !self.appearance_available(cx) { return panel; }
        let Some(destination) = self.gallery.destination.clone() else { return panel; };
        let Ok(state) = appearance::simple_state(&self.session.draft, &destination) else { return panel; };
        let receipt = Receipt::capture(self);
        panel = panel.child(Label::new("Simple appearance · destination menu"))
            .child(Input::new(&self.simple_input).aria_label("Accent RGB"));
        let action = receipt.clone();
        panel = panel.child(Button::new("simple-accent").label("Set accent RGB").on_click(cx.listener(move |view, _, _, cx| {
            if !view.appearance_available(cx) || !action.current(view) { return; }
            let input = view.simple_input.read(cx).value().to_string();
            let hex = input.trim().trim_start_matches('#');
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                view.status = Some("Enter an accent as #RRGGBB.".into()); cx.notify(); return;
            }
            let rgb = [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i+2], 16).unwrap_or(0));
            view.simple_action(&action, E::Accent(rgb), cx);
        })));
        let numbers: [(C, &str, Result<f32, String>, f32, f32, f32, fn(f32) -> E); 4] = [
            (C::Opacity, "Opacity", Ok(state.opacity.unwrap_or(1.0)), 0.05, 0.0, 1.0, E::Opacity),
            (C::Scale, "Menu scale", appearance::value(&state.values.geometry.menu_scale), 0.05, 0.55, 2.0, E::Scale),
            (C::Spacing, "Radial spacing", appearance::value(&state.values.geometry.radius_scale), 0.05, 0.55, 2.0, E::Spacing),
            (C::LabelSize, "Label size", appearance::value(&state.values.text.font_size), 1.0, 8.0, 32.0, E::LabelSize),
        ];
        for (control, label, value, step, min, max, make) in numbers {
            let Ok(value) = value else { continue; };
            let text = if control == C::Opacity && state.opacity.is_none() { "Opacity · Mixed".into() }
                else { format!("{label} · {value:.2}") };
            let mut row = div().flex().gap_1().child(Label::new(text));
            for (suffix, sign, symbol) in [("minus", -1.0, "−"), ("plus", 1.0, "+")] {
                let next = (value + sign * step).clamp(min, max);
                let action = receipt.clone();
                row = row.child(Button::new(format!("simple-{control:?}-{suffix}")).label(symbol).disabled(next == value)
                    .on_click(cx.listener(move |view, _, _, cx| view.simple_action(&action, make(next), cx))));
            }
            panel = panel.child(row);
        }
        for (control, label, value, make) in [
            (C::Labels, "Labels", appearance::value(&state.values.text.visible), E::Labels as fn(bool) -> E),
            (C::Bold, "Bold", appearance::value(&state.values.text.bold), E::Bold),
            (C::Shadow, "Shadow", appearance::value(&state.values.text.shadow_enabled), E::Shadow),
        ] {
            let Ok(value) = value else { continue; };
            let action = receipt.clone();
            panel = panel.child(Button::new(format!("simple-{control:?}")).label(format!("{label} · {}", if value { "On" } else { "Off" }))
                .on_click(cx.listener(move |view, _, _, cx| view.simple_action(&action, make(!value), cx))));
        }
        let descendants = self.gallery.reset_descendants;
        let toggle = receipt.clone();
        panel = panel.child(Button::new("simple-reset-descendants").label(format!("Also reset ring and cell overrides · {}", if descendants { "On" } else { "Off" }))
            .on_click(cx.listener(move |view, _, _, cx| {
                let Some(_permit) = view.gallery_permit(&toggle, cx) else { return; };
                view.gallery.reset_descendants = !descendants; cx.notify();
            })));
        for control in [C::Accent, C::Opacity, C::Scale, C::Spacing, C::LabelSize, C::Labels, C::Bold, C::Shadow] {
            let sources: std::collections::BTreeSet<_> = control.fields().iter().filter_map(|f| state.provenance.get(f)).collect();
            let masks: std::collections::BTreeSet<_> = control.fields().iter().filter_map(|f| state.masks.get(f)).flatten().collect();
            let sources = sources.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(", ");
            panel = panel.child(Label::new(format!("{control:?} · {sources}")));
            for mask in masks.iter().take(8) { panel = panel.child(Label::new(format!("Masked by {mask:?}"))); }
            if masks.len() > 8 { panel = panel.child(Label::new(format!("and {} more masking owners", masks.len() - 8))); }
            let action = receipt.clone();
            panel = panel.child(Button::new(format!("simple-reset-{control:?}")).label(format!("Reset {control:?} to inherit"))
                .on_click(cx.listener(move |view, _, _, cx| view.simple_action(&action, E::Reset { control, descendants }, cx))));
        }
        panel
    }

    pub(super) fn gallery_reply(&mut self, cx: &mut Context<Self>) {
        let visible = work_area::gallery_visible(&self.work_area.preferences);
        let available = visible && self.appearance_available(cx);
        if !available {
            let cancel = !visible || self.appearance_blocked(cx);
            if cancel && self.gallery.choice.is_some() { self.retire_proposal_preview(); }
            self.gallery.suspend(cancel);
        }
        while let Some(reply) = self.client.try_recv_gallery() {
            if available && self.gallery.accept(reply, &self.session) { cx.notify(); }
        }
        if available { self.gallery.demand(&self.session, &self.client); }
    }

    pub(super) fn gallery_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.appearance_available(cx) { return div(); }
        self.gallery.demand(&self.session, &self.client);
        let receipt = Receipt::capture(self);
        let mut panel = div().flex().flex_col().gap_2().child(Label::new("Appearance gallery"));
        if let Some(destination) = &self.gallery.destination {
            panel = panel.child(Label::new(format!("Destination menu: {destination}")));
        }
        if selected_menu(self.session.selection.as_ref()).is_none() {
            for menu in &self.session.draft.menus {
                let destination = menu.id.clone();
                let action = receipt.clone();
                panel = panel.child(Button::new(format!("gallery-destination-{destination}")).label(format!("Target {} [{}]", menu.name, destination))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let Some(_permit) = view.gallery_permit(&action, cx) else { return; };
                        if !view.session.draft.menus.iter().any(|m| m.id == destination) { return; }
                        view.gallery.destination = Some(destination.clone());
                        view.gallery.choice = None; view.gallery.prepared = None;
                        view.retire_embedded_preview(); cx.notify();
                    })));
            }
        }
        let page = self.gallery.page;
        let pages = self.gallery.entries.len().div_ceil(4).max(1);
        let mut tiles = div().flex().flex_wrap().gap_2();
        for (index, entry) in self.gallery.entries.iter().enumerate().skip(page * 4).take(4) {
            let mut tile = div().flex().flex_col().gap_1();
            if let Some(cached) = self.gallery.cache.get_mut(&entry.key) {
                self.gallery.clock = self.gallery.clock.wrapping_add(1);
                cached.touched = self.gallery.clock;
                match &cached.image {
                    Ok(image) => { tile = tile.child(gpui::img(image.clone()).w(px(140.)).h(px(140.))); }
                    Err(error) => { tile = tile.child(Label::new(error.clone())); }
                }
            } else { tile = tile.child(Label::new("Preparing thumbnail…")); }
            let origin = if entry.builtin.is_some() { "Built-in" } else { "Authored" };
            let label = format!("{origin} · {}", entry.skin.name);
            let expected = entry.clone();
            let action = receipt.clone();
            tile = tile.child(Button::new(format!("gallery-choice-{index}")).label(label).on_click(cx.listener(move |view, _, _, cx| {
                let Some(_permit) = view.gallery_permit(&action, cx) else { return; };
                if !view.apply_name(cx) || !action.current(view) || !view.appearance_available(cx)
                    || view.gallery.entries.get(index) != Some(&expected) { return; }
                view.status = view.gallery.choose(&view.session, index).err();
                view.retire_embedded_preview();
                cx.notify();
            })));
            tiles = tiles.child(tile);
        }
        let prev = receipt.clone();
        let next = receipt.clone();
        let refresh = receipt.clone();
        panel = panel.child(tiles).child(div().flex().gap_2()
            .child(Button::new("gallery-prev").label("Previous appearances").disabled(page == 0).on_click(cx.listener(move |view, _, _, cx| {
                let Some(_permit) = view.gallery_permit(&prev, cx) else { return; };
                view.gallery.change_page(page.saturating_sub(1)); cx.notify();
            })))
            .child(Button::new("gallery-next").label("Next appearances").disabled(page + 1 >= pages).on_click(cx.listener(move |view, _, _, cx| {
                let Some(_permit) = view.gallery_permit(&next, cx) else { return; };
                view.gallery.change_page(page + 1); cx.notify();
            })))
            .child(Button::new("gallery-refresh").label("Refresh appearance resources").on_click(cx.listener(move |view, _, _, cx| {
                let Some(_permit) = view.gallery_permit(&refresh, cx) else { return; };
                view.gallery.refresh_resources();
                view.retire_embedded_preview();
                cx.notify();
            }))));
        if let Some(choice) = self.gallery.proposal(&self.session) {
            let token = choice.token;
            let can_apply = self.gallery.prepared == Some(token);
            let preview = receipt.clone();
            let apply = receipt.clone();
            let cancel = receipt.clone();
            panel = panel.child(Label::new(format!("Proposed skin: {}", choice.skin)))
                .child(Button::new("gallery-preview").label("Preview appearance proposal").on_click(cx.listener(move |view, _, _, cx| {
                    let Some(_permit) = view.gallery_permit(&preview, cx) else { return; };
                    if view.gallery.proposal(&view.session).is_some_and(|c| c.token == token) { view.request_preview(0, cx); }
                })))
                .child(Button::new("gallery-apply").label("Apply appearance to menu").disabled(!can_apply).on_click(cx.listener(move |view, _, _, cx| {
                    let Some(_permit) = view.gallery_permit(&apply, cx) else { return; };
                    if view.gallery.proposal(&view.session).is_none_or(|c| c.token != token) || !view.apply_name(cx) { return; }
                    if !apply.current(view) || !view.appearance_available(cx) { return; }
                    view.retire_test_authority();
                    view.status = view.gallery.apply(&mut view.session).err();
                    view.retire_embedded_preview();
                    cx.notify();
                })))
                .child(Button::new("gallery-cancel").label("Cancel appearance proposal").on_click(cx.listener(move |view, _, _, cx| {
                    let Some(_permit) = view.gallery_permit(&cancel, cx) else { return; };
                    if view.gallery.choice.as_ref().is_some_and(|c| c.token == token) {
                        view.gallery.choice = None; view.gallery.prepared = None; view.retire_embedded_preview(); cx.notify();
                    }
                })));
        }
        panel
    }
}

impl Drop for Gallery {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn hiding_gallery_retires_demand_and_proposal_identity() {
        let session = session();
        let mut gallery = Gallery::default();
        gallery.synchronize(&session, 1.0);
        let old_interest = gallery.interest;
        let live = gallery.live.clone();
        gallery.suspend(true);
        assert!(!live.load(Ordering::Acquire));
        assert!(!gallery.active);
        assert!(gallery.pending.is_none());
        assert_ne!(gallery.interest, old_interest);
        gallery.synchronize(&session, 1.0);
        assert_ne!(gallery.interest, old_interest);
        assert!(gallery.active);
    }

    fn session() -> RadialAuthoringSession {
        RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(RadialDocument::starter()), "test"))
    }

    #[::core::prelude::v1::test]
    fn retained_destination_proposal_cancel_apply_and_undo() {
        let mut session = session();
        let menu = session.draft.menus[0].id.clone();
        let ring = session.draft.menus[0].rings[0].id.clone();
        session.select(Some(StableSelection::Ring { menu_id: menu.clone(), ring_id: ring }));
        let original = Arc::clone(&session.draft);
        let mut gallery = Gallery::default();
        gallery.sync(&session, 1.0);
        gallery.choose(&session, 1).unwrap();
        assert!(!gallery.native_available(&session));
        assert!(!session.is_dirty());
        assert_eq!(&*session.draft, &*original);
        assert_eq!(gallery.proposal(&session).unwrap().destination, menu);
        assert!(gallery.apply(&mut session).is_err());
        gallery.choice = None;
        assert!(gallery.native_available(&session));
        assert!(!session.is_dirty());
        gallery.choose(&session, 1).unwrap();
        let token = gallery.proposal(&session).unwrap().token;
        gallery.prepared = Some(token);
        let candidate = gallery.document(&session);
        gallery.apply(&mut session).unwrap();
        assert_eq!(&*session.draft, &*candidate);
        assert!(session.undo());
        assert_eq!(&*session.draft, &*original);
    }

    #[::core::prelude::v1::test]
    fn selection_dpi_and_resource_changes_retire_prepared_identity() {
        let mut session = session();
        let menu = session.draft.menus[0].id.clone();
        session.select(Some(StableSelection::Menu(menu.clone())));
        let mut gallery = Gallery::default();
        gallery.sync(&session, 1.0);
        gallery.choose(&session, 0).unwrap();
        let token = gallery.proposal(&session).unwrap().token;
        gallery.prepared = Some(token);
        gallery.sync(&session, 1.25);
        assert_ne!(gallery.proposal(&session).unwrap().token, token);
        assert!(gallery.prepared.is_none());
        let token = gallery.proposal(&session).unwrap().token;
        gallery.revision += 1;
        gallery.sync(&session, 1.25);
        assert_ne!(gallery.proposal(&session).unwrap().token, token);
        session.select(Some(StableSelection::Skin(session.draft.skins[0].id.clone())));
        gallery.sync(&session, 1.25);
        assert_eq!(gallery.destination, Some(menu));
        assert!(gallery.proposal(&session).is_none());
        assert!(gallery.apply(&mut session).is_err());
    }

    #[::core::prelude::v1::test]
    fn gallery_correlates_failures_and_bounds_cache() {
        let session = session();
        let mut gallery = Gallery::default();
        gallery.sync(&session, 1.0);
        let correlation = GalleryCorrelation { request_id: 1, editor_session: session.editor_session,
            draft_generation: session.generation, interest_generation: gallery.interest, key: gallery.entries[0].key };
        gallery.pending = Some(correlation);
        let wrong = GalleryCorrelation { request_id: 2, ..correlation };
        assert!(!gallery.accept(GalleryReply { correlation: wrong, result: Err("failure".into()) }, &session));
        assert_eq!(gallery.pending, Some(correlation));
        assert!(gallery.accept(GalleryReply { correlation, result: Err("failure".into()) }, &session));
        assert!(gallery.cache[&correlation.key].image.is_err());
        for n in 0..20 {
            let key = GalleryContentKey { appearance: n, ..correlation.key };
            gallery.cache.insert(key, Tile { image: Err("failure".into()), bytes: MAX_GALLERY_BYTES / 2, touched: n });
        }
        gallery.evict();
        assert!(gallery.cache.len() <= MAX_GALLERY_ENTRIES);
        assert!(gallery.cache.values().map(|t| t.bytes).sum::<usize>() <= MAX_GALLERY_BYTES);
        let live = Arc::clone(&gallery.live);
        gallery.retire();
        assert!(!live.load(Ordering::Acquire));
        assert!(gallery.pending.is_none());
    }

    #[::core::prelude::v1::test]
    fn authored_origin_remains_distinct_and_simple_reset_is_scoped() {
        let mut session = session();
        let mut doc = (*session.draft).clone();
        let mut first = BUILTIN_SKINS[0].definition();
        first.id = SkinId::new("custom-first");
        let mut second = first.clone();
        second.id = SkinId::new("custom-second");
        doc.skins.push(first);
        doc.skins.push(second.clone());
        session.replace_document_atomic(doc).unwrap();
        session.select(Some(StableSelection::Menu(session.draft.menus[0].id.clone())));
        let mut gallery = Gallery::default();
        gallery.sync(&session, 1.0);
        assert_eq!(gallery.entries[0].key, gallery.entries[BUILTIN_SKINS.len() + session.draft.skins.len() - 1].key);
        assert!(gallery.entries[0].builtin.is_some());
        assert!(gallery.entries.last().unwrap().builtin.is_none());
        gallery.choose(&session, gallery.entries.len() - 1).unwrap();
        assert_eq!(gallery.proposal(&session).unwrap().skin, second.id);
        let menu = gallery.destination.clone().unwrap();
        let candidate = appearance::simple_candidate(&session.draft, &menu, &appearance::SimpleEdit::Bold(true)).unwrap();
        let reset = appearance::simple_candidate(&candidate, &menu, &appearance::SimpleEdit::Reset {
            control: appearance::SimpleControl::Bold, descendants: false }).unwrap();
        let before = candidate.menus.iter().find(|m| m.id == menu).unwrap();
        let after = reset.menus.iter().find(|m| m.id == menu).unwrap();
        assert_eq!(before.rings, after.rings);
        assert_eq!(candidate.assets, reset.assets);
        assert_eq!(before.skin_id, after.skin_id);
    }

    #[::core::prelude::v1::test]
    fn admission_blocks_each_owner_and_missing_destination_is_retired() {
        assert!(AppearanceAdmission::default().allowed());
        for blocked in [
            AppearanceAdmission { closed_or_retired: true, ..Default::default() },
            AppearanceAdmission { prompt_or_delete: true, ..Default::default() },
            AppearanceAdmission { conflict_or_pending: true, ..Default::default() },
            AppearanceAdmission { package_or_picker: true, ..Default::default() },
            AppearanceAdmission { native_or_owner: true, ..Default::default() },
            AppearanceAdmission { fenced: true, ..Default::default() },
        ] { assert!(!blocked.allowed()); }
        let mut session = session();
        let menu = session.draft.menus[0].id.clone();
        session.select(Some(StableSelection::Menu(menu)));
        let mut gallery = Gallery::default();
        gallery.sync(&session, 1.0);
        gallery.choose(&session, 0).unwrap();
        session.select(Some(StableSelection::Skin(session.draft.skins[0].id.clone())));
        let mut doc = (*session.draft).clone();
        doc.menus.clear();
        session.draft = Arc::new(doc);
        gallery.sync(&session, 1.0);
        assert!(gallery.destination.is_none());
        assert!(gallery.proposal(&session).is_none());
        assert!(gallery.choose(&session, 0).is_err());
    }

    #[::core::prelude::v1::test]
    fn resource_refresh_rejects_previously_rendered_apply() {
        let mut session = session();
        session.select(Some(StableSelection::Menu(session.draft.menus[0].id.clone())));
        let mut gallery = Gallery::default();
        gallery.sync(&session, 1.0);
        gallery.choose(&session, 0).unwrap();
        gallery.prepared = gallery.proposal(&session).map(|c| c.token);
        let before = Arc::clone(&session.draft);
        let live = Arc::clone(&gallery.live);
        gallery.refresh_resources();
        assert!(!live.load(Ordering::Acquire));
        assert!(gallery.apply(&mut session).is_err());
        assert_eq!(&*session.draft, &*before);
    }

    #[::core::prelude::v1::test]
    fn staged_asset_versions_and_descendant_masks_are_preserved() {
        use multi_launcher::radial::model::{AssetId, AssetRecord, MediaKind, MediaReference, Override};
        let mut session = session();
        let mut doc = (*session.draft).clone();
        doc.menus[0].rings[0].style.text.bold = Override::Value(true);
        session.replace_document_atomic(doc).unwrap();
        let menu = session.draft.menus[0].id.clone();
        let state = appearance::simple_state(&session.draft, &menu).unwrap();
        assert!(!state.masks[&multi_launcher::radial::skin::StyleField::Bold].is_empty());
        let reset = |descendants| appearance::simple_candidate(&session.draft, &menu, &appearance::SimpleEdit::Reset {
            control: appearance::SimpleControl::Bold, descendants }).unwrap();
        assert_eq!(reset(false).menus[0].rings[0].style.text.bold, Override::Value(true));
        assert_eq!(reset(true).menus[0].rings[0].style.text.bold, Override::Inherit);

        let id = AssetId::new("staged-image");
        let mut skin = BUILTIN_SKINS[0].definition();
        let plain = content_key(&skin, &session.draft, &session.pending_assets, 1000, 0);
        skin.style.values.images.center_image = Override::Value(MediaReference::Managed { asset_id: id.clone() });
        let referenced = content_key(&skin, &session.draft, &session.pending_assets, 1000, 0);
        assert_ne!(plain, referenced);
        session.pending_assets.additions.push(authoring::ManagedAssetAddition {
            record: AssetRecord { id, kind: MediaKind::Image, relative_path: "staged.png".into(),
                content_sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(), byte_len: 3 },
            bytes: Arc::from(&b"abc"[..]),
        });
        assert_ne!(content_key(&skin, &session.draft, &session.pending_assets, 1000, 0), referenced);
    }
}
