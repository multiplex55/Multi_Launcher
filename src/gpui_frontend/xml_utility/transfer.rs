use super::*;
use gpui_kit::base::input::{InputTransferReceipt, TextareaTransferReceipt};
use utility_mount::{MountOwner, MountReceipt};

/// Keep the source mount intact until the checked destination adopts its editors.
pub(super) struct XmlTransfer {
    source_host: XmlMount,
    source_owner: MountOwner,
    source_receipt: MountReceipt,
    source_popout: bool,
}

struct FieldTransfer {
    source: Entity<InputState>,
    destination: Entity<InputState>,
    receipt: InputTransferReceipt,
}

impl XmlWorkspace {
    pub(super) fn abandon_staged_source(&mut self) {
        if let Some(transfer) = self.transfer.take() {
            transfer.source_owner.retire();
        }
    }

    pub(in crate::gpui_frontend) fn stage_rehost(
        &mut self,
        source: &MountReceipt,
        destination: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<MountReceipt, String> {
        if self.transfer.is_some()
            || !source.is_current()
            || !source.matches(&self.mount)
            || !self.open
            || !self.rehosting
            || !self.transfer_effects_idle()
        {
            return Err("XML Toolkit changed before it could move.".into());
        }

        let owner = MountOwner::default();
        let receipt = owner.attach();
        // Build window-local inputs as usual, while preserving the original mount
        // and subscriptions until every destination input passes preflight.
        let mut host = XmlMount::new(
            window,
            cx,
            &receipt,
            destination,
            native,
            self.host.jump.core.controller.fresh(),
        );
        host.return_focus = self.host.return_focus.clone();
        host.input.update(cx, |input, cx| {
            input.set_value(self.source.clone(), window, cx)
        });
        let previous = std::mem::replace(&mut self.host, host);
        let previous_receipt = std::mem::replace(&mut self.mount, receipt.clone());
        self.mount_xpath_editors(window, cx);
        let prepared = prepare_editors(&previous, &self.host, cx);
        match prepared {
            Ok(_) => {
                if let Some(open) = self.provisional_open.as_mut() { open.mount = receipt.clone(); }
                self.transfer = Some(XmlTransfer {
                    source_host: previous,
                    source_owner: std::mem::replace(&mut self.owner, owner),
                    source_receipt: previous_receipt,
                    source_popout: self.popout,
                });
                self.popout = !self.popout;
                cx.notify();
                Ok(receipt)
            }
            Err(error) => {
                owner.retire();
                self.host = previous;
                self.mount = previous_receipt;
                Err(error)
            }
        }
    }

    pub(in crate::gpui_frontend) fn commit_rehost(
        &mut self,
        destination: &MountReceipt,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !destination.matches(&self.mount)
            || !self.rehosting
            || !self.transfer_effects_idle()
        {
            return Err("The XML Toolkit destination changed before transfer.".into());
        }
        let transfer = self
            .transfer
            .as_ref()
            .ok_or("The XML Toolkit source disappeared.")?;
        if !transfer.source_receipt.is_current() {
            return Err("The original XML Toolkit mount expired.".into());
        }
        adopt_editors(&transfer.source_host, &self.host, cx)?;
        transfer.source_owner.retire();
        self.transfer = None;
        Ok(())
    }

    pub(in crate::gpui_frontend) fn rollback_rehost(&mut self, destination: &MountReceipt) -> bool {
        if !destination.is_current() || !destination.matches(&self.mount) {
            return false;
        }
        let Some(transfer) = self.transfer.take() else {
            return false;
        };
        self.owner.retire();
        self.owner = transfer.source_owner;
        self.mount = transfer.source_receipt;
        if let Some(open) = self.provisional_open.as_mut() { open.mount = self.mount.clone(); }
        self.host = transfer.source_host;
        self.popout = transfer.source_popout;
        true
    }
}

fn prepare_editors(
    source: &XmlMount,
    destination: &XmlMount,
    cx: &App,
) -> Result<(TextareaTransferReceipt, Vec<FieldTransfer>), String> {
    let text = source
        .input
        .read(cx)
        .preflight_transfer_to(destination.input.read(cx))
        .map_err(|error| format!("Could not move XML Source: {error:?}"))?;
    if !source
        .xpath_bindings
        .iter()
        .map(|binding| binding.id)
        .eq(destination.xpath_bindings.iter().map(|binding| binding.id))
    {
        return Err("The XML XPath namespace rows changed before transfer.".into());
    }
    let fields = std::iter::once((&source.xpath_expression, &destination.xpath_expression))
        .chain(
            source
                .xpath_bindings
                .iter()
                .zip(&destination.xpath_bindings)
                .flat_map(|(source, destination)| {
                    [
                        (&source.prefix, &destination.prefix),
                        (&source.uri, &destination.uri),
                    ]
                }),
        )
        .map(|(source, destination)| {
            let receipt = source
                .read(cx)
                .preflight_transfer_to(destination.read(cx))
                .map_err(|error| format!("Could not move an XML XPath field: {error:?}"))?;
            Ok(FieldTransfer {
                source: source.clone(),
                destination: destination.clone(),
                receipt,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok((text, fields))
}

fn adopt_editors(
    source: &XmlMount,
    destination: &XmlMount,
    cx: &mut Context<XmlWorkspace>,
) -> Result<(), String> {
    // Refresh the preflight after the destination has laid out its controls.
    // Neither source nor destination can receive another event between the
    // validation of all disjoint pairs and their synchronous adoption.
    let (text, fields) = prepare_editors(source, destination, cx)?;
    let text = source
        .input
        .read(cx)
        .validate_transfer_to(destination.input.read(cx), text)
        .map_err(|error| format!("XML Source changed before transfer: {error:?}"))?;
    let fields = fields
        .into_iter()
        .map(|field| {
            let validated = field
                .source
                .read(cx)
                .validate_transfer_to(field.destination.read(cx), field.receipt)
                .map_err(|error| {
                    format!("An XML XPath field changed before transfer: {error:?}")
                })?;
            Ok((field.source, field.destination, validated))
        })
        .collect::<Result<Vec<_>, String>>()?;
    source
        .input
        .update(cx, |source, cx| {
            destination.input.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, text, cx)
            })
        })
        .map_err(|error| format!("Could not adopt XML Source: {error:?}"))?;
    for (source, destination, validated) in fields {
        source
            .update(cx, |source, cx| {
                destination.update(cx, |destination, cx| {
                    destination.apply_prevalidated_transfer_from(source, validated, cx)
                })
            })
            .map_err(|error| format!("Could not adopt an XML XPath field: {error:?}"))?;
    }
    Ok(())
}
