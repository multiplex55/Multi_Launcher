use super::*;
use gpui_kit::base::input::{InputTransferReceipt, TextareaTransferReceipt};
use utility_mount::MountReceipt;

struct Prepared {
    destination: MountReceipt,
    source_text: TextareaTransferReceipt,
    tree_search: InputTransferReceipt,
}

pub(super) struct JsonTransfer {
    source: MountReceipt,
    text: Entity<TextareaState>,
    tree_search: Entity<InputState>,
    prepared: Option<Prepared>,
}

fn exact_transfer(ticket: Option<u64>, source: &MountReceipt, current: &MountReceipt) -> bool {
    ticket == Some(source.generation()) && source.matches(current)
}

impl JsonWorkspace {
    pub(in crate::gpui_frontend) fn begin_transfer(
        &mut self,
        source: &MountReceipt,
    ) -> Result<Option<u64>, String> {
        if !self.open
            || !self.rehosting
            || self.transfer.is_some()
            || !source.is_current()
            || !source.matches(&self.mount_receipt())
            || self.admission.is_fenced()
        {
            return Err("The JSON editor changed before its move began.".into());
        }
        self.transfer = Some(JsonTransfer {
            source: source.clone(),
            text: self.mount.input.clone(),
            tree_search: self.mount.tree_search.clone(),
            prepared: None,
        });
        Ok(Some(source.generation()))
    }

    pub(in crate::gpui_frontend) fn prepare_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !destination.is_current()
            || !destination.matches(&self.mount_receipt())
            || self.mount.root_window.window_id() != window.window_handle().window_id()
            || self.admission.is_fenced()
            || !self.rehosting
        {
            return Err("The JSON destination changed before transfer.".into());
        }
        let transfer = self
            .transfer
            .as_mut()
            .filter(|move_| exact_transfer(ticket, source, &move_.source))
            .ok_or("The original JSON editor is no longer retained.")?;
        let source_text = transfer
            .text
            .read(cx)
            .preflight_transfer_to(self.mount.input.read(cx))
            .map_err(|_| "Could not prepare JSON text for transfer.")?;
        let tree_search = transfer
            .tree_search
            .read(cx)
            .preflight_transfer_to(self.mount.tree_search.read(cx))
            .map_err(|_| "Could not prepare JSON tree search for transfer.")?;
        transfer.prepared = Some(Prepared {
            destination: destination.clone(),
            source_text,
            tree_search,
        });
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
        if !destination.is_current()
            || !destination.matches(&self.mount_receipt())
            || self.mount.root_window.window_id() != window.window_handle().window_id()
            || self.admission.is_fenced()
            || !self.rehosting
        {
            return Err("The JSON destination changed before adoption.".into());
        }
        let transfer = self
            .transfer
            .as_mut()
            .filter(|move_| exact_transfer(ticket, source, &move_.source))
            .ok_or("The original JSON editor is no longer retained.")?;
        let prepared = transfer
            .prepared
            .take()
            .filter(|move_| move_.destination.matches(destination))
            .ok_or("The JSON move was not prepared for the current destination.")?;
        let source_text = transfer
            .text
            .read(cx)
            .validate_transfer_to(self.mount.input.read(cx), prepared.source_text)
            .map_err(|_| "The JSON text changed before transfer.")?;
        let tree_search = transfer
            .tree_search
            .read(cx)
            .validate_transfer_to(self.mount.tree_search.read(cx), prepared.tree_search)
            .map_err(|_| "The JSON tree search changed before transfer.")?;
        let text_destination = self.mount.input.clone();
        transfer
            .text
            .update(cx, |input, cx| {
                text_destination.update(cx, |target, cx| {
                    target.apply_prevalidated_transfer_from(input, source_text, cx)
                })
            })
            .map_err(|_| "Could not transfer JSON text.")?;
        let tree_destination = self.mount.tree_search.clone();
        transfer
            .tree_search
            .update(cx, |input, cx| {
                tree_destination.update(cx, |target, cx| {
                    target.apply_prevalidated_transfer_from(input, tree_search, cx)
                })
            })
            .map_err(|_| "Could not transfer JSON tree search.")?;
        self.transfer = None;
        Ok(())
    }

    pub(in crate::gpui_frontend) fn restore_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
        destination: &MountReceipt,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.prepare_transfer(ticket, source, destination, window, cx)?;
        self.commit_transfer(ticket, source, destination, window, cx)
    }

    pub(in crate::gpui_frontend) fn cancel_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &MountReceipt,
    ) {
        if self
            .transfer
            .as_ref()
            .is_some_and(|move_| exact_transfer(ticket, source, &move_.source))
        {
            self.transfer = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{exact_transfer, utility_mount::MountOwner};

    #[test]
    fn json_editor_transfer_ticket_retains_exact_source_across_rehost() {
        let owner = MountOwner::default();
        let source = owner.attach();
        let issued = Some(source.generation());
        let destination = owner.attach();
        assert!(exact_transfer(issued, &source, &source));
        assert!(!exact_transfer(issued, &source, &destination));
        assert!(!exact_transfer(
            Some(destination.generation()),
            &source,
            &source
        ));
        assert!(!exact_transfer(None, &source, &source));
    }
}
