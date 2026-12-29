//! One retained InputState moves between the four stock rows. Inactive chord
//! buttons activate the checked editor without making an edit.
use super::*;

const ROWS: [Option<StockShortcut>; 4] = [
    None,
    Some(StockShortcut::Quit),
    Some(StockShortcut::QuickHelp),
    Some(StockShortcut::RecordingStop),
];

pub(super) fn row_index(shortcut: Option<StockShortcut>) -> usize {
    match shortcut {
        None => 0,
        Some(StockShortcut::Quit) => 1,
        Some(StockShortcut::QuickHelp) => 2,
        Some(StockShortcut::RecordingStop) => 3,
    }
}

pub(super) fn shortcut_of(snapshot: &ShortcutEditSnapshot) -> Option<StockShortcut> {
    match snapshot {
        ShortcutEditSnapshot::Launcher(_) => None,
        ShortcutEditSnapshot::Stock(stock) => Some(stock.shortcut),
    }
}

pub(super) fn chord_label(shortcut: Option<StockShortcut>) -> &'static str {
    match shortcut {
        None => "Launcher hotkey",
        Some(StockShortcut::Quit) => "Quit hotkey",
        Some(StockShortcut::QuickHelp) => "Help hotkey",
        Some(StockShortcut::RecordingStop) => "Stop & Save hotkey",
    }
}

fn toggle_label(shortcut: StockShortcut) -> &'static str {
    match shortcut {
        StockShortcut::Quit => "Enable quit hotkey",
        StockShortcut::QuickHelp => "Enable help hotkey",
        StockShortcut::RecordingStop => "Enable Stop & Save hotkey",
    }
}

pub(super) fn checked_chord(
    shortcut: Option<StockShortcut>,
    text: &str,
) -> Result<&str, &'static str> {
    let text = text.trim();
    let parsed = parse_hotkey(text).ok_or("Enter a valid shortcut.")?;
    if shortcut == Some(StockShortcut::RecordingStop)
        && parsed.key == multi_launcher::hotkey::Key::Escape
    {
        return Err("Escape is reserved by the launcher and cannot stop a recording.");
    }
    if legacy_virtual_key(parsed.key).is_none() {
        return Err("That key is not supported by the shortcut listener.");
    }
    Ok(text)
}

#[derive(Clone, Copy)]
pub(super) enum HotkeyButton {
    Enable(StockShortcut),
    Chord(Option<StockShortcut>),
    Directory,
    Save,
    Cancel,
    Reconcile,
    Retry,
}

impl HotkeyButton {
    pub(super) const COUNT: usize = 12;

    pub(super) fn slot(self) -> usize {
        match self {
            Self::Chord(shortcut) => 2 * row_index(shortcut),
            Self::Enable(shortcut) => 2 * row_index(Some(shortcut)) - 1,
            Self::Directory => 7,
            Self::Save => 8,
            Self::Cancel => 9,
            Self::Reconcile => 10,
            Self::Retry => 11,
        }
    }

    pub(super) fn order(self) -> u16 {
        self.slot() as u16 + 1
    }
}

impl SettingsHotkey {
    fn toggle_row(
        &mut self,
        shortcut: StockShortcut,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.reconciliation
            || self.baseline.is_none()
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !window.is_window_active()
        {
            return;
        }
        if self.shortcut != Some(shortcut) {
            let Some(saved) = &self.saved else { return };
            let observed = saved[row_index(Some(shortcut))].clone();
            let toggle = ToggleIntent { observed, enabled };
            if self.select_row(Some(shortcut), true, Some(toggle), cx) {
                self.queue_focus(HotkeyFocus::Chord, window, cx);
            }
            return;
        }
        // Hiding an optional input must not erase its draft on re-enable.
        self.enabled = enabled;
        self.input
            .update(cx, |input, cx| input.set_readonly(!enabled, cx));
        self.focus_requested = true;
        self.queue_focus(HotkeyFocus::Chord, window, cx);
        self.status = None;
        cx.notify();
    }

    pub(super) fn render_rows(
        &self,
        jump: Option<&settings_editor::jump::PanelJump>,
        editable: bool,
        can_switch: bool,
        reveal: Option<&FocusHandle>,
        cx: &Context<Self>,
    ) -> Div {
        let mut rows = div().flex().flex_col().gap_2();
        let section = settings_editor::MainSection::Hotkeys;
        let ring = appearance::to_hsla(appearance::current(cx).palette.focus);
        for shortcut in ROWS {
            let index = row_index(shortcut);
            let active = self.shortcut == shortcut && self.baseline.is_some();
            let saved = self
                .saved
                .as_ref()
                .and_then(|rows| rows[index].value().as_deref());
            let enabled = if active {
                self.enabled
            } else {
                shortcut.is_none() || saved.is_some()
            };
            let available = editable && (active || can_switch);
            if let Some(key) = shortcut {
                let role = HotkeyButton::Enable(key);
                let focus = &self.button_focus[role.slot()];
                let label = toggle_label(key);
                let owner = cx.weak_entity();
                let attempt = self.attempt;
                let toggle = Checkbox::new(("settings-enable-hotkey", index))
                    .accessibility_label(label)
                    .checked(enabled)
                    .disabled(!available)
                    .track_focus(focus)
                    .border_1()
                    .rounded(px(3.))
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |style| style.border_color(ring))
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if view.attempt == attempt {
                                view.toggle_row(key, state == CheckboxState::Checked, window, cx);
                            }
                        });
                    })
                    .child(settings_editor::checkbox_content(label, enabled, cx));
                let control = settings_editor::jump::field(
                    jump.filter(|_| available),
                    section,
                    role.order(),
                    TargetKind::Checkbox,
                    focus.clone(),
                    toggle,
                    cx,
                );
                rows = rows.child(self.reveal_field(div().child(control), focus, reveal, cx));
            }
            if !enabled {
                continue;
            }
            let role = HotkeyButton::Chord(shortcut);
            let label = chord_label(shortcut);
            let (focus, control, valid) = if active {
                let focus = self.input.focus_handle(cx);
                let editor = Input::new(&self.input)
                    .readonly(!available)
                    .aria_label(label);
                let control = settings_editor::jump::field(
                    jump.filter(|_| available),
                    section,
                    role.order(),
                    TargetKind::TextEntry,
                    focus.clone(),
                    editor,
                    cx,
                );
                (
                    focus,
                    control,
                    checked_chord(shortcut, self.input.read(cx).value().as_str()).is_ok(),
                )
            } else {
                let focus = self.button_focus[role.slot()].clone();
                let chord = saved.unwrap_or(if self.saved.is_some() { "Unset" } else { "…" });
                let attempt = self.attempt;
                let button = Button::new(("settings-edit-hotkey", index))
                    .track_focus(&focus)
                    .disabled(!available)
                    .label(chord.to_owned())
                    .accessibility_label(format!("Edit {label}: {chord}"))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.attempt == attempt
                            && view.current(window, cx)
                            && window.is_window_active()
                            && !window.has_active_dialog(cx)
                            && !window.has_active_prompt()
                        {
                            if view.select_stock(shortcut, true, cx) {
                                view.focus_control(window, cx);
                            }
                        }
                    }));
                let control = settings_editor::jump::field(
                    jump.filter(|_| available),
                    section,
                    role.order(),
                    TargetKind::Button,
                    focus.clone(),
                    button,
                    cx,
                );
                (focus, control, checked_chord(shortcut, chord).is_ok())
            };
            let row = div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(146.))
                        .child(Label::new(label).id(("settings-chord-label", index))),
                )
                .child(div().flex_1().min_w_0().child(control))
                .when(self.saved.is_some(), |row| {
                    row.child(
                        Label::new(if valid { "Valid" } else { "Invalid" })
                            .id(("settings-chord-valid", index)),
                    )
                });
            rows = rows.child(self.reveal_field(row, &focus, reveal, cx));
        }
        rows
    }

    // On a short host the last optional chord can be below the section header.
    // Scroll only on a focus change, never while the user scrolls manually.
    pub(super) fn reveal_field(
        &self,
        row: Div,
        focus: &FocusHandle,
        reveal: Option<&FocusHandle>,
        cx: &Context<Self>,
    ) -> Div {
        if reveal != Some(focus) {
            return row;
        }
        let weak = cx.weak_entity();
        let focus = focus.clone();
        row.on_children_prepainted(move |bounds, window, _| {
            let Some(row) = bounds.into_iter().reduce(|a, b| a.union(&b)) else {
                return;
            };
            let weak = weak.clone();
            let focus = focus.clone();
            window.on_next_frame(move |window, app| {
                if !focus.is_focused(window)
                    || !window.is_window_active()
                    || window.has_active_dialog(app)
                    || window.has_active_prompt()
                {
                    return;
                }
                let Some(view) = weak.upgrade() else {
                    return;
                };
                let view = view.read(app);
                if !view.current(window, app) {
                    return;
                }
                let Some(root) = view.root.upgrade() else {
                    return;
                };
                let scroll = &root.read(app).settings_panel_scroll;
                let offset = scroll.offset();
                let y = settings_navigation::reveal_control_offset(
                    scroll.bounds(),
                    row,
                    offset.y,
                    scroll.max_offset().y,
                );
                if y != offset.y {
                    scroll.set_offset(point(offset.x, y));
                    window.refresh();
                }
            });
        })
    }
}
