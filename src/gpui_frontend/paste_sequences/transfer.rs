//! Exact editing-state transfer between checked Paste Sequences mounts.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, TextareaTransferReceipt};

type FieldPair<T, Receipt> = (Entity<T>, Entity<T>, Receipt);
type InputPair = FieldPair<InputState, InputTransferReceipt>;
type TextPair = FieldPair<TextareaState, TextareaTransferReceipt>;

pub(super) struct Transfer {
    source: utility_mount::MountReceipt,
    from: WindowId,
    prepared: Option<Prepared>,
}

struct Prepared {
    destination: utility_mount::MountReceipt,
    host: WindowId,
    name: InputPair,
    start_chord: InputPair,
    delay: InputPair,
    picker: Option<InputPair>,
    steps: Vec<(u64, TextPair)>,
}

macro_rules! prepare_pair {
    ($state:ty, $source:expr, $config:expr, $window:expr, $cx:expr) => {{
        let source = $source.clone();
        let value = source.read($cx).value();
        let destination = $cx.new(|cx| ($config)(<$state>::new($window, cx)).default_value(value));
        let receipt = source
            .read($cx)
            .preflight_transfer_to(destination.read($cx))
            .map_err(|_| "Could not prepare the editor inputs for transfer.".to_owned())?;
        (source, destination, receipt)
    }};
}

macro_rules! validate_pair {
    ($pair:expr, $cx:expr) => {{
        let (source, destination, receipt) = $pair;
        let validated = source
            .read($cx)
            .validate_transfer_to(destination.read($cx), receipt)
            .map_err(|_| "The editor inputs changed before transfer.".to_owned())?;
        (source, destination, validated)
    }};
}

macro_rules! move_pair {
    ($pair:expr, $cx:expr) => {{
        let (source, destination, receipt) = $pair;
        source
            .update($cx, |source, cx| {
                destination.update(cx, |target, cx| {
                    target.apply_prevalidated_transfer_from(source, receipt, cx)
                })
            })
            .map_err(|_| "Could not transfer the editor inputs.".to_owned())?;
        destination
    }};
}

impl PasteSequencesView {
    pub(in crate::gpui_frontend) fn begin_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
    ) -> Result<Option<u64>, String> {
        if self.transfer.is_some()
            || !self.mount.matches(source)
            || !source.is_current()
            || self.busy()
            || self.rehost_blocked()
        {
            return Err("The Paste Sequences editor changed before it could move.".into());
        }
        self.transfer = Some(Transfer {
            source: source.clone(),
            from: self.host.window_id(),
            prepared: None,
        });
        Ok(Some(source.generation()))
    }

    pub(in crate::gpui_frontend) fn prepare_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.transfer.as_ref().is_some_and(|transfer| {
            transfer.source.matches(source)
                && ticket == Some(source.generation())
                && transfer.from != window.window_handle().window_id()
        }) || !self.mount.matches(destination)
            || !destination.is_current()
            || self.host.window_id() != window.window_handle().window_id()
        {
            return Err("The Paste Sequences editor changed before it could move.".into());
        }
        let prepared = self.prepare_fields(destination, window, cx)?;
        if let Some(transfer) = self.transfer.as_mut() {
            transfer.prepared = Some(prepared);
        }
        Ok(())
    }

    fn prepare_fields(
        &self,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Prepared, String> {
        let name = prepare_pair!(
            InputState,
            self.draft.name,
            std::convert::identity,
            window,
            cx
        );
        let start_chord = prepare_pair!(
            InputState,
            self.draft.start_chord,
            std::convert::identity,
            window,
            cx
        );
        let delay = prepare_pair!(
            InputState,
            self.draft.delay,
            std::convert::identity,
            window,
            cx
        );
        let mut steps = Vec::new();
        let picker = if let Some(picker) = self.picker.as_ref() {
            Some(prepare_pair!(
                InputState,
                picker.query,
                |input: InputState| input.placeholder(picker.placeholder()),
                window,
                cx
            ))
        } else {
            None
        };
        for (id, step) in &self.draft.steps {
            if let StepEditor::Literal(field) = step {
                steps.push((
                    *id,
                    prepare_pair!(
                        TextareaState,
                        field,
                        |input: TextareaState| input.auto_grow(2, 5),
                        window,
                        cx
                    ),
                ));
            }
        }
        Ok(Prepared {
            name,
            start_chord,
            delay,
            picker,
            steps,
            destination: destination.clone(),
            host: window.window_handle().window_id(),
        })
    }

    pub(in crate::gpui_frontend) fn commit_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let host = window.window_handle().window_id();
        let prepared = self
            .transfer
            .as_mut()
            .filter(|t| t.source.matches(source) && ticket == Some(source.generation()))
            .and_then(|t| t.prepared.take())
            .filter(|p| {
                p.destination.matches(destination) && destination.is_current() && p.host == host
            })
            .filter(|_| self.host.window_id() == host && self.mount.matches(destination))
            .ok_or_else(|| "The Paste Sequences destination changed during the move.".to_owned())?;
        self.move_fields(prepared, cx)?;
        self.transfer = None;
        Ok(())
    }

    fn move_fields(&mut self, prepared: Prepared, cx: &mut Context<Self>) -> Result<(), String> {
        // Validate every endpoint before moving any window-local history.
        let name = validate_pair!(prepared.name, cx);
        let start_chord = validate_pair!(prepared.start_chord, cx);
        let delay = validate_pair!(prepared.delay, cx);
        let picker = match (prepared.picker, &self.picker) {
            (Some(pair), Some(picker)) if pair.0.entity_id() == picker.query.entity_id() => {
                Some(validate_pair!(pair, cx))
            }
            (None, None) => None,
            _ => return Err("The source picker changed during the move.".into()),
        };
        let mut steps = Vec::new();
        for (id, pair) in prepared.steps {
            let pair = validate_pair!(pair, cx);
            if !self.draft.steps.iter().any(|(key, step)| *key == id
                && matches!(step, StepEditor::Literal(field) if field.entity_id() == pair.0.entity_id()))
            { return Err("The Paste Sequences steps changed during the move.".into()); }
            steps.push((id, pair));
        }
        let prior_focus = self
            .restore_focus
            .as_ref()
            .or(self.last_editor_focus.as_ref());
        let mut next_focus = None;
        for pair in [&name, &start_chord, &delay].into_iter().chain(picker.as_ref()) {
            if prior_focus == Some(&pair.0.focus_handle(cx)) {
                next_focus = Some(pair.1.focus_handle(cx).clone());
            }
        }
        for (_, pair) in &steps {
            if prior_focus == Some(&pair.0.focus_handle(cx)) {
                next_focus = Some(pair.1.focus_handle(cx).clone());
            }
        }
        self.draft.name = move_pair!(name, cx);
        self.draft.start_chord = move_pair!(start_chord, cx);
        self.draft.delay = move_pair!(delay, cx);
        if let (Some(pair), Some(picker)) = (picker, &mut self.picker) {
            let query = move_pair!(pair, cx);
            picker.replace_query(query, cx);
        }
        for (id, pair) in steps {
            let field = move_pair!(pair, cx);
            if let Some(index) = self.draft.index(id) {
                self.draft.steps[index].1 = StepEditor::Literal(field);
            }
        }
        self.restore_focus = next_focus.clone();
        self.last_editor_focus = next_focus;
        self.editor_host = prepared.host;
        self.watch_draft_inputs(cx);
        self.reconcile_preview(cx);
        Ok(())
    }

    pub(in crate::gpui_frontend) fn restore_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if ticket != Some(source.generation())
            || !restored.is_current()
            || !self.mount.matches(restored)
        {
            return Err("The Paste Sequences editor changed before it could return.".into());
        }
        if self.editor_host != window.window_handle().window_id() {
            let prepared = self.prepare_fields(restored, window, cx)?;
            self.move_fields(prepared, cx)?;
        }
        self.transfer = None;
        Ok(())
    }

    pub(in crate::gpui_frontend) fn cancel_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if ticket == Some(source.generation())
            && self
                .transfer
                .as_ref()
                .is_some_and(|transfer| transfer.source.matches(source))
        {
            self.transfer = None;
        }
    }
}
