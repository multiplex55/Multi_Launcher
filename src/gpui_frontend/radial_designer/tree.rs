//! Stable tree filtering and cell selection for the Designer.
use super::*;
use multi_launcher::radial::model::{CellDefinition, MenuDefinition, RingDefinition};

pub(super) fn cell_marker(selection: Option<&StableSelection>, target: &authoring::AuthoredCellTarget) -> &'static str {
    match selection {
        Some(StableSelection::CellSet(cells)) if &cells.primary == target => "▶ ",
        Some(selection @ StableSelection::Cell { .. }) if selection.is_authored_cell_selected(target) => "▶ ",
        Some(selection) if selection.is_authored_cell_selected(target) => "✓ ",
        _ => "",
    }
}

pub(super) fn cell_matches(menu: &MenuDefinition, ring: &RingDefinition, cell: &CellDefinition, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    if filter.is_empty() { return true; }
    let context = format!("{} {} {} {} {} {} {:?}", menu.name, menu.id, ring.id, cell.label, cell.id, ring.radius, cell.content);
    context.to_lowercase().contains(&filter)
}

pub(super) fn menu_matches(menu: &MenuDefinition, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    filter.is_empty() || format!("{} {}", menu.name, menu.id).to_lowercase().contains(&filter)
        || menu.rings.iter().any(|ring| ring.id.as_str().to_lowercase().contains(&filter)
            || ring.cells.iter().any(|cell| cell_matches(menu, ring, cell, &filter)))
}

pub(super) fn search_hits(document: &RadialDocument, filter: &str) -> Vec<(StableSelection, String)> {
    let filter = filter.trim().to_lowercase();
    if filter.is_empty() { return Vec::new(); }
    let mut hits = Vec::new();
    for menu in &document.menus {
        if format!("{} {}", menu.name, menu.id).to_lowercase().contains(&filter) {
            hits.push((StableSelection::Menu(menu.id.clone()), format!("{} · Menu {}", menu.name, menu.id)));
        }
        for ring in &menu.rings {
            for cell in &ring.cells {
                if cell_matches(menu, ring, cell, &filter) {
                    hits.push((StableSelection::Cell { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: cell.id.clone() },
                        format!("{} · {} · Ring {} · Cell {}", cell.label, menu.name, ring.id, cell.id)));
                }
            }
        }
    }
    hits
}

impl Designer {
    pub(super) fn select_cell(
        &mut self,
        menu_id: multi_launcher::radial::model::MenuId,
        ring_id: multi_launcher::radial::model::RingId,
        cell_id: multi_launcher::radial::model::CellId,
        _name: String,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.apply_name(cx) { return; }
        self.retire_test_authority();
        let modifiers = event.modifiers();
        self.session.select_authored_cell(
            authoring::AuthoredCellTarget { menu_id, ring_id, cell_id },
            modifiers.control || modifiers.platform,
            modifiers.shift,
        );
        self.bulk_field = None;
        self.bulk_input_scope = None;
        self.skins = false;
        let label = self.session.selection.as_ref().and_then(|selection| match selection {
            StableSelection::CellSet(cells) => Some(cells.primary.clone()),
            _ => selection.selected_cells().first().cloned(),
        })
            .and_then(|target| self.session.draft.menus.iter().find(|menu| menu.id == target.menu_id)
                .and_then(|menu| menu.rings.iter().find(|ring| ring.id == target.ring_id))
                .and_then(|ring| ring.cells.iter().find(|cell| cell.id == target.cell_id))
                .map(|cell| cell.label.clone())).unwrap_or_default();
        self.name_receipt = self.session.selection.clone().map(|selection| (selection, self.session.generation));
        self.name.update(cx, |input, cx| input.set_value(label, window, cx));
        self.refresh_property_fields(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn filter_trims_and_ignores_case() {
        let mut document = multi_launcher::radial::model::RadialDocument::default();
        let menu = &mut document.menus[0];
        menu.name = "Daily Menu".into();
        assert!(menu_matches(&menu, " DAILY "));
        assert!(!menu_matches(&menu, "unrelated"));
    }

    #[::core::prelude::v1::test]
    fn search_results_preserve_stable_cell_identity_and_context() {
        let mut document = RadialDocument::starter();
        let menu = &mut document.menus[0];
        let ring = &mut menu.rings[0];
        ring.cells[0].label = "Unique search label".into();
        let expected = StableSelection::Cell { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: ring.cells[0].id.clone() };
        let hits = search_hits(&document, " UNIQUE SEARCH LABEL ");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, expected);
        assert!(hits[0].1.contains("Ring"));
        assert!(search_hits(&document, " ").is_empty());
    }

    #[::core::prelude::v1::test]
    fn selection_ranges_cross_rings_but_do_not_mix_menus() {
        let document = RadialDocument::starter();
        let menu_id = document.menus[0].id.clone();
        let mut session = RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(document), "test"));
        let second_ring = authoring::menu::add_ring(&mut session, &menu_id).unwrap();
        let first = &session.draft.menus[0].rings[0];
        let anchor = authoring::AuthoredCellTarget { menu_id: menu_id.clone(), ring_id: first.id.clone(), cell_id: first.cells[0].id.clone() };
        let second = session.draft.menus[0].rings.iter().find(|ring| ring.id == second_ring).unwrap();
        let end = authoring::AuthoredCellTarget { menu_id, ring_id: second.id.clone(), cell_id: second.cells[0].id.clone() };
        session.select_authored_cell(anchor.clone(), false, false);
        session.select_authored_cell(end.clone(), false, true);
        let selected = session.selection.as_ref().unwrap().selected_cells();
        assert!(selected.contains(&anchor) && selected.contains(&end));
        let other_menu = authoring::menu::create_menu(&mut session, "other", "Other").unwrap();
        let other = session.draft.menus.iter().find(|menu| menu.id == other_menu).unwrap();
        let ring = &other.rings[0];
        let target = authoring::AuthoredCellTarget { menu_id: other_menu, ring_id: ring.id.clone(), cell_id: ring.cells[0].id.clone() };
        session.select_authored_cell(target.clone(), true, false);
        assert_eq!(session.selection.as_ref().unwrap().selected_cells(), vec![target]);
    }

    #[::core::prelude::v1::test]
    fn markers_distinguish_primary_members_and_unselected_cells() {
        let document = RadialDocument::starter();
        let menu = &document.menus[0];
        let ring = &menu.rings[0];
        let target = |index: usize| authoring::AuthoredCellTarget { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: ring.cells[index].id.clone() };
        let mut session = RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(document.clone()), "test"));
        session.select_authored_cell(target(0), false, false);
        session.select_authored_cell(target(1), true, false);
        assert_eq!(cell_marker(session.selection.as_ref(), &target(0)), "▶ ");
        assert_eq!(cell_marker(session.selection.as_ref(), &target(1)), "✓ ");
        assert_eq!(cell_marker(session.selection.as_ref(), &target(2)), "");
    }
}
