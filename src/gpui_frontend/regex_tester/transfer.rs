use super::*;
use utility_mount::{MountOwner, MountReceipt};

pub(super) struct RegexTransfer {
    receipt: MountReceipt,
    source: Option<(RegexMount, MountOwner)>,
}

impl RegexTransfer {
    pub(super) fn keep_source(&mut self, mount: RegexMount, owner: MountOwner) {
        self.source = Some((mount, owner));
    }
}

impl RegexWorkspace {
    pub(in crate::gpui_frontend) fn begin_transfer(
        &mut self,
        source: &MountReceipt,
        cx: &App,
    ) -> Result<Option<u64>, String> {
        if !self.transfer_idle()
            || self.transfer.is_some()
            || !source.is_current()
            || !source.matches(&self.mount.receipt)
        {
            return Err("Regex Tester changed before it could move.".into());
        }
        if self.text.read(cx).has_active_composition()
            || self.replacement.read(cx).has_active_composition()
            || self
                .cases
                .values()
                .any(|case| case.input.read(cx).has_active_composition())
        {
            return Err("Finish composing text before moving Regex Tester.".into());
        }
        self.transfer = Some(RegexTransfer {
            receipt: source.clone(),
            source: None,
        });
        Ok(Some(source.owner_identity()))
    }

    fn transfer_idle(&self) -> bool {
        self.open
            && self.rehosting
            && !self.admission.is_fenced()
            && !self.clipboard_pending
            && !self.presets.blocks_host()
    }

    pub(super) fn restore_source_mount(&mut self, host: AnyWindowHandle) -> bool {
        let original = self.transfer.as_mut().and_then(|transfer| {
            if transfer
                .source
                .as_ref()
                .is_some_and(|(source, _)| source.window.window_id() == host.window_id())
            {
                transfer.source.take()
            } else {
                None
            }
        });
        let Some((mount, owner)) = original else {
            return false;
        };
        self.mount_owner.retire();
        self.mount_owner = owner;
        self.mount = mount;
        true
    }

    fn transfer_source(
        &self,
        ticket: Option<u64>,
        source: &MountReceipt,
    ) -> Result<&RegexMount, String> {
        self.transfer
            .as_ref()
            .filter(|transfer| {
                source.is_current()
                    && source.matches(&transfer.receipt)
                    && ticket == Some(source.owner_identity())
            })
            .and_then(|transfer| transfer.source.as_ref().map(|(mount, _)| mount))
            .ok_or_else(|| "The original Regex Tester mount expired.".into())
    }

    pub(in crate::gpui_frontend) fn prepare_transfer(
        &self,
        ticket: Option<u64>,
        source: &MountReceipt,
        cx: &App,
    ) -> Result<(), String> {
        if !self.transfer_idle() {
            return Err("Regex Tester changed before it could move.".into());
        }
        let source = self.transfer_source(ticket, source)?;
        let _ = prepare_editors(source, &self.mount, cx)?;
        Ok(())
    }

    pub(in crate::gpui_frontend) fn commit_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.transfer_idle()
            || !destination.matches(&self.mount.receipt)
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
        {
            return Err("The Regex Tester destination changed before transfer.".into());
        }
        let source = self.transfer_source(ticket, source)?;
        adopt_editors(source, &self.mount, cx)?;
        self.mount
            .outer_scroll
            .set_offset(source.outer_scroll.offset());
        // GPUI clamps transferred offsets to the destination bounds during layout.
        self.mount
            .information_scroll
            .set_offset(source.information_scroll.offset());
        let source_rows = source.scroll.0.borrow();
        self.mount
            .scroll
            .0
            .borrow()
            .base_handle
            .set_offset(source_rows.base_handle.offset());
        drop(source_rows);
        self.abandon_transfer();
        cx.notify();
        Ok(())
    }

    pub(in crate::gpui_frontend) fn restore_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        restored: &MountReceipt,
    ) -> Result<(), String> {
        if !source.matches(restored)
            || !restored.matches(&self.mount.receipt)
            || !restored.is_current()
        {
            return Err("Could not restore the original Regex Tester mount.".into());
        }
        self.cancel_transfer(ticket, source);
        Ok(())
    }

    pub(in crate::gpui_frontend) fn cancel_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
    ) {
        if self.transfer.as_ref().is_some_and(|transfer| {
            source.matches(&transfer.receipt) && ticket == Some(source.owner_identity())
        }) {
            self.abandon_transfer();
        }
    }

    pub(super) fn abandon_transfer(&mut self) {
        if let Some((_, owner)) = self.transfer.take().and_then(|transfer| transfer.source) {
            owner.retire();
        }
    }
}

use gpui_kit::base::input::{InputTransferReceipt, TextareaTransferReceipt};

type Field<'a, State, Receipt> = (&'a Entity<State>, &'a Entity<State>, Receipt);
type InputField<'a> = Field<'a, InputState, InputTransferReceipt>;
type TextareaField<'a> = Field<'a, TextareaState, TextareaTransferReceipt>;

fn prepare_editors<'a>(
    source: &'a RegexMount,
    target: &'a RegexMount,
    cx: &App,
) -> Result<(Vec<InputField<'a>>, Vec<TextareaField<'a>>), String> {
    if source.cases.len() != target.cases.len()
        || !source.cases.keys().all(|id| target.cases.contains_key(id))
    {
        return Err("Regex Test Cases changed before transfer.".into());
    }
    let cases = source
        .cases
        .iter()
        .map(|(id, case)| (case, &target.cases[id]));
    let fields = [
        (&source.pattern, &target.pattern),
        (&source.preset_name, &target.preset_name),
        (&source.reference_filter, &target.reference_filter),
        (&source.examples_filter, &target.examples_filter),
    ]
    .into_iter()
    .chain(
        cases
            .clone()
            .map(|(source, target)| (&source.label, &target.label)),
    );
    let textareas = [
        (&source.text, &target.text),
        (&source.replacement, &target.replacement),
    ]
    .into_iter()
    .chain(cases.map(|(source, target)| (&source.input, &target.input)));
    macro_rules! preflight {
        ($pairs:expr) => {
            $pairs
                .map(|(source, target)| {
                    source
                        .read(cx)
                        .preflight_transfer_to(target.read(cx))
                        .map(|receipt| (source, target, receipt))
                        .map_err(|error| format!("Could not move a Regex Tester editor: {error:?}"))
                })
                .collect::<Result<Vec<_>, _>>()?
        };
    }
    Ok((preflight!(fields), preflight!(textareas)))
}

fn adopt_editors(
    source: &RegexMount,
    target: &RegexMount,
    cx: &mut Context<RegexWorkspace>,
) -> Result<(), String> {
    let (fields, textareas) = prepare_editors(source, target, cx)?;
    macro_rules! validate {
        ($pairs:expr) => {
            $pairs
                .into_iter()
                .map(|(source, target, receipt)| {
                    source
                        .read(cx)
                        .validate_transfer_to(target.read(cx), receipt)
                        .map(|validated| (source, target, validated))
                        .map_err(|error| {
                            format!("A Regex Tester editor changed before transfer: {error:?}")
                        })
                })
                .collect::<Result<Vec<_>, _>>()?
        };
    }
    // Confirm every disjoint pair before any source history is consumed.
    let fields = validate!(fields);
    let textareas = validate!(textareas);
    macro_rules! adopt {
        ($pairs:expr) => {
            for (source, target, validated) in $pairs {
                source
                    .update(cx, |source, cx| {
                        target.update(cx, |target, cx| {
                            target.apply_prevalidated_transfer_from(source, validated, cx)
                        })
                    })
                    .map_err(|error| format!("Could not adopt a Regex Tester editor: {error:?}"))?;
            }
        };
    }
    adopt!(fields);
    adopt!(textareas);
    Ok(())
}
