//! Retained Calculation Pad result-format settings.
use super::*;
use multi_launcher::settings::{
    CalculationPadDisplayPreferences, CalculationPadDocumentUsage,
    CalculationPadDocumentUsageError, CalculationPadDocumentUsageSnapshot,
    CalculationPadFormatError, CalculationPadFormatSnapshot, CalculationPadResultFormat,
    CalculationPadCompletion, CalculationPadCompletionError,
    CalculationPadCompletionSnapshot,
    CalculationPadAutoCloseDelimiters, CalculationPadAutoCloseDelimitersError,
    CalculationPadAutoCloseDelimitersSnapshot,
    CalculationPadParameterHints, CalculationPadParameterHintsError,
    CalculationPadParameterHintsSnapshot,
    CalculationPadSourceDisplay,
    CalculationPadSourceDisplayError, CalculationPadSourceDisplaySnapshot,
};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};

pub(super) struct FormatOwner {
    pub baseline: Option<CalculationPadFormatSnapshot>,
    pub draft: Option<CalculationPadResultFormat>,
    pub busy: bool,
    pub uncertain: bool,
    pub conflicted: bool,
    pub revision: u64,
    pub status: Option<String>,
    pub lease: Option<Arc<AtomicBool>>,
    pub blur: Option<Subscription>,
    pub activation: Option<Subscription>,
    pub focus: [FocusHandle; 11],
    pub precision_slider: Entity<SliderState>,
    _precision_slider_subscription: Subscription,
    pub source_display: SourceDisplayOwner,
    pub document_usage: DocumentUsageOwner,
    pub parameter_hints: ParameterHintsOwner,
    pub completion: CompletionOwner,
    pub auto_close_delimiters: AutoCloseDelimitersOwner,
}

pub(super) struct SourceDisplayOwner {
    pub baseline: Option<CalculationPadSourceDisplaySnapshot>,
    pub pending: Option<CalculationPadSourceDisplay>,
    pub loading: bool,
    pub busy: bool,
    pub uncertain: bool,
    pub conflicted: bool,
    pub revision: u64,
    pub status: Option<String>,
    pub lease: Option<Arc<AtomicBool>>,
    pub blur: Option<Subscription>,
    pub activation: Option<Subscription>,
}

pub(super) struct DocumentUsageOwner {
    pub baseline: Option<CalculationPadDocumentUsageSnapshot>,
    pub pending: Option<CalculationPadDocumentUsage>,
    pub loading: bool,
    pub busy: bool,
    pub uncertain: bool,
    pub conflicted: bool,
    pub revision: u64,
    pub status: Option<String>,
    pub lease: Option<Arc<AtomicBool>>,
    pub blur: Option<Subscription>,
    pub activation: Option<Subscription>,
}

pub(super) struct ParameterHintsOwner {
    pub baseline: Option<CalculationPadParameterHintsSnapshot>,
    pub pending: Option<CalculationPadParameterHints>,
    pub loading: bool,
    pub busy: bool,
    pub uncertain: bool,
    pub conflicted: bool,
    pub revision: u64,
    pub status: Option<String>,
    pub lease: Option<Arc<AtomicBool>>,
    pub blur: Option<Subscription>,
    pub activation: Option<Subscription>,
}

pub(super) struct CompletionOwner {
    pub baseline: Option<CalculationPadCompletionSnapshot>,
    pub pending: Option<CalculationPadCompletion>,
    pub loading: bool,
    pub busy: bool,
    pub uncertain: bool,
    pub conflicted: bool,
    pub revision: u64,
    pub status: Option<String>,
    pub lease: Option<Arc<AtomicBool>>,
    pub blur: Option<Subscription>,
    pub activation: Option<Subscription>,
}

pub(super) struct AutoCloseDelimitersOwner {
    pub baseline: Option<CalculationPadAutoCloseDelimitersSnapshot>,
    pub pending: Option<CalculationPadAutoCloseDelimiters>,
    pub loading: bool,
    pub busy: bool,
    pub uncertain: bool,
    pub conflicted: bool,
    pub revision: u64,
    pub status: Option<String>,
    pub lease: Option<Arc<AtomicBool>>,
    pub blur: Option<Subscription>,
    pub activation: Option<Subscription>,
}
impl FormatOwner {
    pub fn new(cx: &mut Context<CalculationPadView>) -> Self {
        let precision_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(15.0)
                .step(1.0)
                .default_value(2.0)
        });
        let precision_slider_subscription = cx.subscribe(
            &precision_slider,
            |view, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(SliderValue::Single(value)) => {
                    view.preview_format_precision(*value, cx);
                }
                SliderEvent::Release(SliderValue::Single(_)) => {
                    view.schedule_format_precision_release(cx);
                }
                SliderEvent::Change(SliderValue::Range(_, _))
                | SliderEvent::Release(SliderValue::Range(_, _)) => {}
            },
        );
        Self {
            baseline: None,
            draft: None,
            busy: false,
            uncertain: false,
            conflicted: false,
            revision: 1,
            status: None,
            lease: None,
            blur: None,
            activation: None,
            focus: std::array::from_fn(|index| {
                let focus = cx.focus_handle();
                if index == 10 {
                    focus.tab_stop(true)
                } else {
                    focus
                }
            }),
            precision_slider,
            _precision_slider_subscription: precision_slider_subscription,
            source_display: SourceDisplayOwner {
                baseline: None,
                pending: None,
                loading: false,
                busy: false,
                uncertain: false,
                conflicted: false,
                revision: 0,
                status: None,
                lease: None,
                blur: None,
                activation: None,
            },
            document_usage: DocumentUsageOwner {
                baseline: None,
                pending: None,
                loading: false,
                busy: false,
                uncertain: false,
                conflicted: false,
                revision: 0,
                status: None,
                lease: None,
                blur: None,
                activation: None,
            },
            parameter_hints: ParameterHintsOwner {
                baseline: None,
                pending: None,
                loading: false,
                busy: false,
                uncertain: false,
                conflicted: false,
                revision: 0,
                status: None,
                lease: None,
                blur: None,
                activation: None,
            },
            completion: CompletionOwner {
                baseline: None,
                pending: None,
                loading: false,
                busy: false,
                uncertain: false,
                conflicted: false,
                revision: 0,
                status: None,
                lease: None,
                blur: None,
                activation: None,
            },
            auto_close_delimiters: AutoCloseDelimitersOwner {
                baseline: None,
                pending: None,
                loading: false,
                busy: false,
                uncertain: false,
                conflicted: false,
                revision: 0,
                status: None,
                lease: None,
                blur: None,
                activation: None,
            },
        }
    }
}
impl FormatOwner {
    pub fn dirty(&self) -> bool {
        self.baseline
            .as_ref()
            .zip(self.draft)
            .is_some_and(|(snapshot, draft)| {
                CalculationPadResultFormat::from(snapshot.display) != draft
            })
    }
    pub fn display(&self) -> CalculationPadDisplayPreferences {
        let mut display = self.baseline
            .as_ref()
            .map_or_else(CalculationPadDisplayPreferences::default, |snapshot| {
                snapshot.display
            });
        if let Some(draft) = self.draft {
            display.number_mode = draft.number_mode;
            display.exact_mode = draft.exact_mode;
            display.decimal_places = draft.decimal_places;
            display.group_digits = draft.group_digits;
            display.percent = draft.percent;
        }
        if let Some(source) = self.source_display.display() {
            display.line_numbers = source.line_numbers;
            display.word_wrap = source.word_wrap;
        }
        if let Some(hints) = self.parameter_hints.display() {
            display.parameter_hints = hints.enabled;
        }
        if let Some(completion) = self.completion.display() {
            display.completion = completion.enabled;
        }
        if let Some(auto_close) = self.auto_close_delimiters.display() {
            display.auto_close_delimiters = auto_close.enabled;
        }
        display
    }
    pub fn source_display(&self) -> Option<CalculationPadSourceDisplay> {
        self.source_display.display()
    }
    pub fn document_usage_display(&self) -> Option<CalculationPadDocumentUsage> {
        self.document_usage.display().or_else(|| {
            self.baseline
                .as_ref()
                .map(|snapshot| CalculationPadDocumentUsage::from(snapshot.display))
        })
    }
    pub fn parameter_hints_display(&self) -> Option<CalculationPadParameterHints> {
        self.parameter_hints.display().or_else(|| {
            self.baseline
                .as_ref()
                .map(|snapshot| CalculationPadParameterHints::from(snapshot.display))
        })
    }
    pub fn completion_display(&self) -> Option<CalculationPadCompletion> {
        self.completion.display().or_else(|| {
            self.baseline
                .as_ref()
                .map(|snapshot| CalculationPadCompletion::from(snapshot.display))
        })
    }
    pub fn revoke(&self) {
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(lease) = &self.source_display.lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(lease) = &self.document_usage.lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(lease) = &self.parameter_hints.lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(lease) = &self.completion.lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(lease) = &self.auto_close_delimiters.lease {
            lease.store(false, Ordering::Release);
        }
    }
    fn settle(&mut self) {
        self.busy = false;
        self.lease = None;
        self.blur = None;
        self.activation = None;
    }

    fn settle_source_display(&mut self) {
        self.source_display.busy = false;
        self.source_display.lease = None;
        self.source_display.blur = None;
        self.source_display.activation = None;
    }

    fn settle_document_usage(&mut self) {
        self.document_usage.busy = false;
        self.document_usage.lease = None;
        self.document_usage.blur = None;
        self.document_usage.activation = None;
    }

    fn settle_parameter_hints(&mut self) {
        self.parameter_hints.busy = false;
        self.parameter_hints.lease = None;
        self.parameter_hints.blur = None;
        self.parameter_hints.activation = None;
    }

    fn settle_completion(&mut self) {
        self.completion.busy = false;
        self.completion.lease = None;
        self.completion.blur = None;
        self.completion.activation = None;
    }

    fn settle_auto_close_delimiters(&mut self) {
        self.auto_close_delimiters.busy = false;
        self.auto_close_delimiters.lease = None;
        self.auto_close_delimiters.blur = None;
        self.auto_close_delimiters.activation = None;
    }
}

impl SourceDisplayOwner {
    pub fn display(&self) -> Option<CalculationPadSourceDisplay> {
        self.pending.or_else(|| self.baseline.as_ref().map(|snapshot| snapshot.display))
    }
}

impl DocumentUsageOwner {
    pub fn display(&self) -> Option<CalculationPadDocumentUsage> {
        self.pending
            .or_else(|| self.baseline.as_ref().map(|snapshot| snapshot.display))
    }
}

impl ParameterHintsOwner {
    pub fn display(&self) -> Option<CalculationPadParameterHints> {
        self.pending
            .or_else(|| self.baseline.as_ref().map(|snapshot| snapshot.display))
    }
}

impl CompletionOwner {
    pub fn display(&self) -> Option<CalculationPadCompletion> {
        self.pending
            .or_else(|| self.baseline.as_ref().map(|snapshot| snapshot.display))
    }
}

impl AutoCloseDelimitersOwner {
    pub fn display(&self) -> Option<CalculationPadAutoCloseDelimiters> {
        self.pending.or_else(|| self.baseline.as_ref().map(|snapshot| snapshot.display))
    }
}
impl CalculationPadView {
    pub(super) fn load_format(&mut self, cx: &mut Context<Self>) {
        if self.format.busy
            || self.format.dirty()
            || self.format.uncertain
            || self.pending_copy
            || self.transition_pending
            || !self.open
            || self
                .session
                .as_ref()
                .is_none_or(|session| session.pending_transition().is_some())
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_calculation_pad_format_read(root.settings_path.clone())
            {
                Ok(rx) => (rx, permit),
                Err(error) => {
                    self.format.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        };
        self.format.busy = true;
        self.format.status = Some("Reading result format…".into());
        let mount = self.mount.clone();
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let source_display_change = weak.update(cx, |view, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) || !view.format.busy {
                    return None;
                }
                let previous_display = view.format.display();
                view.format.settle();
                let source_display_changed = match result {
                    Ok(Ok(snapshot)) => {
                        let display = snapshot.display;
                        view.format.draft = Some(snapshot.display.into());
                        view.format.baseline = Some(snapshot);
                        view.format.conflicted = false;
                        view.format.revision = view.format.revision.wrapping_add(1).max(1);
                        view.format.status = None;
                        previous_display.line_numbers != display.line_numbers
                            || previous_display.word_wrap != display.word_wrap
                    }
                    Ok(Err(error)) => { view.format.status = Some(error.to_string()); false }
                    Err(error) => { view.format.status = Some(error.to_string()); false }
                };
                view.settle_format_wait(cx);
                cx.notify();
                source_display_changed.then_some((view.host, previous_display))
            });
            if let Ok(Some((host, previous_display))) = source_display_change
                && let Some(view_entity) = weak.upgrade()
            {
                let current_mount = mount.clone();
                let _ = update_kit_window_content(host, &view_entity, cx, |view, window, cx| {
                    if current_mount.is_current()
                        && current_mount.matches(&view.mount)
                        && view.open
                        && !view.transition_pending
                        && view.host.window_id() == window.window_handle().window_id()
                    {
                        view.apply_source_display_change(previous_display, window, cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_document_usage_if_missing(&mut self, cx: &mut Context<Self>) {
        if self.format.document_usage.baseline.is_none()
            || self.format.document_usage.conflicted
            || self.format.document_usage.uncertain
        {
            self.load_document_usage(cx);
        }
    }

    pub(super) fn load_document_usage(&mut self, cx: &mut Context<Self>) {
        let usage = &self.format.document_usage;
        if usage.loading
            || usage.busy
            || self.pending_copy
            || self.transition_pending
            || !self.open
            || self
                .session
                .as_ref()
                .is_none_or(|session| session.pending_transition().is_some())
        {
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.document_usage.status = Some(
                "Calculation Pad's native window could not be verified for Document usage.".into(),
            );
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_calculation_pad_document_usage_read(root.settings_path.clone())
            {
                Ok(receiver) => (receiver, permit),
                Err(error) => {
                    self.format.document_usage.status = Some(error.clone());
                    cx.notify();
                    return;
                }
            }
        };
        self.format.document_usage.loading = true;
        self.format.document_usage.status = Some("Reading Document usage…".into());
        let mount = self.mount.clone();
        let revision = self.format.document_usage.revision;
        let presentation_epoch = self.presentation_epoch;
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                let mount_is_current = mount.is_current() && mount.matches(&view.mount);
                let operation_is_current = view.format.document_usage.loading
                    && view.format.document_usage.revision == revision;
                if !mount_is_current || !operation_is_current {
                    return;
                }
                let presentation_is_current = view.open
                    && !view.transition_pending
                    && view.presentation_epoch == presentation_epoch;
                let host_is_current = host_authority.matches_view(view)
                    && host_authority.worker_current(&view.visibility, &view.admission)
                    && view.host.window_id() == host_authority.host;
                let owner = &mut view.format.document_usage;
                owner.loading = false;
                if !presentation_is_current || !host_is_current {
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                    owner.status = Some(
                        "Document usage read was superseded; retry from Config Menu.".into(),
                    );
                    view.settle_format_wait(cx);
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(snapshot)) => {
                        owner.baseline = Some(snapshot);
                        owner.pending = None;
                        owner.uncertain = false;
                        owner.conflicted = false;
                        owner.status = None;
                    }
                    Ok(Err(error)) => {
                        owner.status = Some(error.to_string());
                    }
                    Err(error) => {
                        owner.status = Some(error.to_string());
                    }
                }
                owner.revision = owner.revision.wrapping_add(1).max(1);
                view.settle_format_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_document_usage(
        &mut self,
        receipt: &super::ConfigMenuReceipt,
        desired: CalculationPadDocumentUsage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = &self.format.document_usage;
        if !self.config_menu_action_is_current(receipt, window, cx)
            || owner.revision != receipt.document_usage_revision
            || owner.display() != receipt.document_usage
            || owner.loading
            || owner.busy
            || owner.uncertain
            || owner.conflicted
        {
            return;
        }
        let Some(baseline) = owner.baseline.clone() else {
            self.load_document_usage(cx);
            return;
        };
        if baseline.display == desired {
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.document_usage.status = Some(
                "Calculation Pad's native window could not be verified for Document usage.".into(),
            );
            cx.notify();
            return;
        };
        if !host_authority.matches_view(self)
            || !self.host_authority_is_current(&host_authority, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };

        self.format.document_usage.pending = Some(desired);
        self.format.document_usage.revision =
            self.format.document_usage.revision.wrapping_add(1).max(1);
        let revision = self.format.document_usage.revision;
        self.format.document_usage.busy = true;
        self.format.document_usage.status = Some("Saving Document usage…".into());
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.format.document_usage.blur = Some(cx.on_focus_out(
            &self.config_focus,
            window,
            move |_, _, _, _| blur.store(false, Ordering::Release),
        ));
        let active = lease.clone();
        self.format.document_usage.activation = Some(cx.observe_window_activation(
            window,
            move |_, window, _| {
                if !window.is_window_active() {
                    active.store(false, Ordering::Release);
                }
            },
        ));
        self.format.document_usage.lease = Some(lease.clone());

        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_host_authority = host_authority.clone();
        let worker_lease = lease.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_mount.is_current()
                && worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && worker_host_authority.worker_current(&visibility, &admission)
        });
        let (receiver, token) = match workers.begin_calculation_pad_document_usage_save(
            path,
            baseline.clone(),
            desired,
            current,
        ) {
            Ok(value) => value,
            Err(error) => {
                self.format.document_usage.pending = None;
                self.format.settle_document_usage();
                self.format.document_usage.status = Some(error.clone());
                self.settle_format_wait(cx);
                cx.notify();
                return;
            }
        };
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        let presentation_epoch = receipt.presentation_epoch;
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let settled = weak.update(cx, |view, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) {
                    return None;
                }
                let owns_operation = {
                    let owner = &view.format.document_usage;
                    owner.busy
                        && owner.revision == revision
                        && owner.baseline.as_ref() == Some(&baseline)
                        && owner
                            .lease
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &lease))
                };
                if !owns_operation {
                    return None;
                }
                view.format.settle_document_usage();
                let mut reload = false;
                match result {
                    Ok(Ok(ack)) if ack.snapshot.display == desired => {
                        view.format.document_usage.baseline = Some(ack.snapshot);
                        view.format.document_usage.pending = None;
                        view.format.document_usage.uncertain = false;
                        view.format.document_usage.conflicted = false;
                        view.format.document_usage.status = None;
                    }
                    Ok(Ok(_)) => {
                        view.format.document_usage.pending = None;
                        view.format.document_usage.uncertain = true;
                        view.format.document_usage.status = Some(
                            "Document usage visibility was saved but could not be verified; reloading the checked value.".into(),
                        );
                        reload = true;
                    }
                    Ok(Err(CalculationPadDocumentUsageError::CommittedUnverified(error))) => {
                        view.format.document_usage.pending = None;
                        view.format.document_usage.uncertain = true;
                        view.format.document_usage.status = Some(format!(
                            "Document usage visibility may have been saved: {error}. Reloading the checked value."
                        ));
                        reload = true;
                    }
                    Ok(Err(CalculationPadDocumentUsageError::Conflict)) => {
                        view.format.document_usage.pending = None;
                        view.format.document_usage.conflicted = true;
                        view.format.document_usage.status = Some(
                            "Document usage visibility changed elsewhere; refreshing the checked value.".into(),
                        );
                        reload = true;
                    }
                    Ok(Err(CalculationPadDocumentUsageError::Canceled)) => {
                        view.format.document_usage.pending = None;
                        view.format.document_usage.status = None;
                    }
                    Ok(Err(error)) => {
                        view.format.document_usage.pending = None;
                        view.format.document_usage.status = Some(error.to_string());
                    }
                    Err(error) => {
                        view.format.document_usage.pending = None;
                        view.format.document_usage.uncertain = true;
                        view.format.document_usage.status = Some(format!(
                            "Document usage save acknowledgement is uncertain: {error}. Reloading the checked value."
                        ));
                        reload = true;
                    }
                }
                view.format.document_usage.revision =
                    view.format.document_usage.revision.wrapping_add(1).max(1);
                let current_mount = view.mount.clone();
                let current_host = view.host;
                let current_authority = host_authority.clone();
                view.settle_format_wait(cx);
                cx.notify();
                Some((
                    current_mount,
                    current_host,
                    current_authority,
                    presentation_epoch,
                    view.format.document_usage.revision,
                    reload,
                ))
            });
            if let Ok(Some((
                current_mount,
                current_host,
                current_authority,
                presentation_epoch,
                current_revision,
                reload,
            ))) = settled
                && reload
            {
                let Some(view_entity) = weak.upgrade() else {
                    return;
                };
                let _ = update_kit_window_content(
                    current_host,
                    &view_entity,
                    cx,
                    |view, window, cx| {
                        if current_mount.is_current()
                            && current_mount.matches(&view.mount)
                            && view.open
                            && !view.transition_pending
                            && view.presentation_epoch == presentation_epoch
                            && view.format.document_usage.revision == current_revision
                            && current_authority.matches_view(view)
                            && window.window_handle().window_id() == current_authority.host
                        {
                            view.load_document_usage(cx);
                        }
                    },
                );
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_parameter_hints(
        &mut self,
        receipt: &super::ConfigMenuReceipt,
        desired: CalculationPadParameterHints,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = &self.format.parameter_hints;
        if !self.config_menu_action_is_current(receipt, window, cx)
            || owner.revision != receipt.parameter_hints_revision
            || owner.display() != receipt.parameter_hints
            || owner.loading
            || owner.busy
            || owner.uncertain
            || owner.conflicted
        {
            return;
        }
        let Some(baseline) = owner.baseline.clone() else {
            self.load_parameter_hints(cx);
            return;
        };
        if baseline.display == desired {
            self.editor.focus_handle(cx).focus(window, cx);
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.parameter_hints.status = Some(
                "Calculation Pad's native window could not be verified for Parameter hints.".into(),
            );
            cx.notify();
            return;
        };
        if !host_authority.matches_view(self)
            || !self.host_authority_is_current(&host_authority, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };

        self.format.parameter_hints.pending = Some(desired);
        self.format.parameter_hints.revision =
            self.format.parameter_hints.revision.wrapping_add(1).max(1);
        let revision = self.format.parameter_hints.revision;
        self.format.parameter_hints.busy = true;
        self.format.parameter_hints.status = Some("Saving Parameter hints…".into());
        self.editor.focus_handle(cx).focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.format.parameter_hints.blur = Some(cx.on_focus_out(
            &self.focus,
            window,
            move |_, _, _, _| blur.store(false, Ordering::Release),
        ));
        let active = lease.clone();
        self.format.parameter_hints.activation = Some(cx.observe_window_activation(
            window,
            move |_, window, _| {
                if !window.is_window_active() {
                    active.store(false, Ordering::Release);
                }
            },
        ));
        self.format.parameter_hints.lease = Some(lease.clone());
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_host_authority = host_authority.clone();
        let worker_lease = lease.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_mount.is_current()
                && worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && worker_host_authority.worker_current(&visibility, &admission)
        });
        let (receiver, token) = match workers.begin_calculation_pad_parameter_hints_save(
            path,
            baseline.clone(),
            desired,
            current,
        ) {
            Ok(value) => value,
            Err(error) => {
                self.format.parameter_hints.pending = None;
                self.format.settle_parameter_hints();
                self.format.parameter_hints.status = Some(error.clone());
                self.settle_format_wait(cx);
                cx.notify();
                return;
            }
        };
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let _ = weak.update(cx, |view, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) {
                    return;
                }
                let owns_operation = {
                    let owner = &view.format.parameter_hints;
                    owner.busy
                        && owner.revision == revision
                        && owner.baseline.as_ref() == Some(&baseline)
                        && owner
                            .lease
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &lease))
                };
                if !owns_operation {
                    return;
                }
                view.format.settle_parameter_hints();
                let mut reload = false;
                {
                    let owner = &mut view.format.parameter_hints;
                    match result {
                        Ok(Ok(ack)) if ack.snapshot.display == desired => {
                            owner.baseline = Some(ack.snapshot);
                            owner.pending = None;
                            owner.uncertain = false;
                            owner.conflicted = false;
                            owner.status = None;
                        }
                        Ok(Ok(_)) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(
                                "Parameter hints were saved but could not be verified; reloading the checked value.".into(),
                            );
                            reload = true;
                        }
                        Ok(Err(CalculationPadParameterHintsError::CommittedUnverified(error))) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(format!(
                                "Parameter hints may have been saved: {error}. Reloading the checked value."
                            ));
                            reload = true;
                        }
                        Ok(Err(CalculationPadParameterHintsError::Conflict)) => {
                            owner.pending = None;
                            owner.conflicted = true;
                            owner.status = Some(
                                "Parameter hints changed elsewhere; refreshing the checked value.".into(),
                            );
                            reload = true;
                        }
                        Ok(Err(CalculationPadParameterHintsError::Canceled)) => {
                            owner.pending = None;
                            owner.status = None;
                        }
                        Ok(Err(error)) => {
                            owner.pending = None;
                            owner.status = Some(error.to_string());
                        }
                        Err(error) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(format!(
                                "Parameter hints save acknowledgement is uncertain: {error}. Reloading the checked value."
                            ));
                            reload = true;
                        }
                    }
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                }
                view.settle_format_wait(cx);
                cx.notify();
                if reload && view.open && !view.transition_pending {
                    view.load_parameter_hints(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_parameter_hints_if_missing(&mut self, cx: &mut Context<Self>) {
        if self.format.parameter_hints.baseline.is_none()
            || self.format.parameter_hints.conflicted
            || self.format.parameter_hints.uncertain
        {
            self.load_parameter_hints(cx);
        }
    }

    pub(super) fn load_parameter_hints(&mut self, cx: &mut Context<Self>) {
        if self.format.parameter_hints.loading
            || self.format.parameter_hints.busy
            || self.pending_copy
            || self.transition_pending
            || !self.open
            || self
                .session
                .as_ref()
                .is_none_or(|session| session.pending_transition().is_some())
        {
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.parameter_hints.status = Some(
                "Calculation Pad's native window could not be verified for Parameter hints.".into(),
            );
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_calculation_pad_parameter_hints_read(root.settings_path.clone())
            {
                Ok(receiver) => (receiver, permit),
                Err(error) => {
                    self.format.parameter_hints.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        };
        self.format.parameter_hints.loading = true;
        self.format.parameter_hints.status = Some("Reading Parameter hints…".into());
        let mount = self.mount.clone();
        let revision = self.format.parameter_hints.revision;
        let presentation_epoch = self.presentation_epoch;
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !view.format.parameter_hints.loading
                    || view.format.parameter_hints.revision != revision
                {
                    return;
                }
                let presentation_is_current = view.open
                    && !view.transition_pending
                    && view.presentation_epoch == presentation_epoch;
                let host_is_current = host_authority.matches_view(view)
                    && host_authority.worker_current(&visibility, &admission)
                    && view.host.window_id() == host_authority.host;
                let owner = &mut view.format.parameter_hints;
                owner.loading = false;
                if !presentation_is_current || !host_is_current {
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                    owner.status = Some(
                        "Parameter hints read was superseded; retry from Config Menu.".into(),
                    );
                    view.settle_format_wait(cx);
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(snapshot)) => {
                        owner.baseline = Some(snapshot);
                        owner.pending = None;
                        owner.uncertain = false;
                        owner.conflicted = false;
                        owner.status = None;
                    }
                    Ok(Err(error)) => owner.status = Some(error.to_string()),
                    Err(error) => {
                        owner.status = Some(format!("Parameter hints read failed: {error}"));
                    }
                }
                owner.revision = owner.revision.wrapping_add(1).max(1);
                view.settle_format_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_completion(
        &mut self,
        receipt: &super::ConfigMenuReceipt,
        desired: CalculationPadCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = &self.format.completion;
        if !self.config_menu_action_is_current(receipt, window, cx)
            || owner.revision != receipt.completion_revision
            || owner.display() != receipt.completion
            || owner.loading
            || owner.busy
            || owner.uncertain
            || owner.conflicted
        {
            return;
        }
        let Some(baseline) = owner.baseline.clone() else {
            self.load_completion(cx);
            return;
        };
        if baseline.display == desired {
            self.editor.focus_handle(cx).focus(window, cx);
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.completion.status = Some(
                "Calculation Pad's native window could not be verified for Completions.".into(),
            );
            cx.notify();
            return;
        };
        if !host_authority.matches_view(self)
            || !self.host_authority_is_current(&host_authority, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };

        self.format.completion.pending = Some(desired);
        self.format.completion.revision = self.format.completion.revision.wrapping_add(1).max(1);
        let revision = self.format.completion.revision;
        self.format.completion.busy = true;
        self.format.completion.status = Some("Saving Completions…".into());
        self.editor.focus_handle(cx).focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.format.completion.blur = Some(cx.on_focus_out(
            &self.focus,
            window,
            move |_, _, _, _| blur.store(false, Ordering::Release),
        ));
        let active = lease.clone();
        self.format.completion.activation = Some(cx.observe_window_activation(
            window,
            move |_, window, _| {
                if !window.is_window_active() {
                    active.store(false, Ordering::Release);
                }
            },
        ));
        self.format.completion.lease = Some(lease.clone());
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_host_authority = host_authority.clone();
        let worker_lease = lease.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_mount.is_current()
                && worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && worker_host_authority.worker_current(&visibility, &admission)
        });
        let (receiver, token) = match workers.begin_calculation_pad_completion_save(
            path,
            baseline.clone(),
            desired,
            current,
        ) {
            Ok(value) => value,
            Err(error) => {
                self.format.completion.pending = None;
                self.format.settle_completion();
                self.format.completion.status = Some(error);
                self.settle_format_wait(cx);
                cx.notify();
                return;
            }
        };
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let _ = weak.update(cx, |view, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) {
                    return;
                }
                let owns_operation = {
                    let owner = &view.format.completion;
                    owner.busy
                        && owner.revision == revision
                        && owner.baseline.as_ref() == Some(&baseline)
                        && owner
                            .lease
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &lease))
                };
                if !owns_operation {
                    return;
                }
                view.format.settle_completion();
                let mut reload = false;
                {
                    let owner = &mut view.format.completion;
                    match result {
                        Ok(Ok(ack)) if ack.snapshot.display == desired => {
                            owner.baseline = Some(ack.snapshot);
                            owner.pending = None;
                            owner.uncertain = false;
                            owner.conflicted = false;
                            owner.status = None;
                        }
                        Ok(Ok(_)) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(
                                "Completions were saved but could not be verified; reloading the checked value.".into(),
                            );
                            reload = true;
                        }
                        Ok(Err(CalculationPadCompletionError::CommittedUnverified(error))) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(format!(
                                "Completions may have been saved: {error}. Reloading the checked value."
                            ));
                            reload = true;
                        }
                        Ok(Err(CalculationPadCompletionError::Conflict)) => {
                            owner.pending = None;
                            owner.conflicted = true;
                            owner.status = Some(
                                "Completions changed elsewhere; refreshing the checked value.".into(),
                            );
                            reload = true;
                        }
                        Ok(Err(CalculationPadCompletionError::Canceled)) => {
                            owner.pending = None;
                            owner.status = None;
                        }
                        Ok(Err(error)) => {
                            owner.pending = None;
                            owner.status = Some(error.to_string());
                        }
                        Err(error) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(format!(
                                "Completions save acknowledgement is uncertain: {error}. Reloading the checked value."
                            ));
                            reload = true;
                        }
                    }
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                }
                view.settle_format_wait(cx);
                cx.notify();
                if reload && view.open && !view.transition_pending {
                    view.load_completion(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_auto_close_delimiters(
        &mut self,
        receipt: &super::ConfigMenuReceipt,
        desired: CalculationPadAutoCloseDelimiters,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = &self.format.auto_close_delimiters;
        if !self.config_menu_action_is_current(receipt, window, cx)
            || owner.revision != receipt.auto_close_delimiters_revision
            || owner.display() != receipt.auto_close_delimiters
            || owner.loading
            || owner.busy
            || owner.uncertain
            || owner.conflicted
        {
            return;
        }
        let Some(baseline) = owner.baseline.clone() else {
            self.load_auto_close_delimiters(cx);
            return;
        };
        if baseline.display == desired {
            self.editor.focus_handle(cx).focus(window, cx);
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.auto_close_delimiters.status = Some(
                "Calculation Pad's native window could not be verified for Auto-close delimiters.".into(),
            );
            cx.notify();
            return;
        };
        if !host_authority.matches_view(self)
            || !self.host_authority_is_current(&host_authority, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };

        self.format.auto_close_delimiters.pending = Some(desired);
        self.format.auto_close_delimiters.revision =
            self.format.auto_close_delimiters.revision.wrapping_add(1).max(1);
        let revision = self.format.auto_close_delimiters.revision;
        self.format.auto_close_delimiters.busy = true;
        self.format.auto_close_delimiters.status = Some("Saving Auto-close delimiters…".into());
        self.editor.focus_handle(cx).focus(window, cx);
        self.auto_close_delimiter_gate.set(false);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.format.auto_close_delimiters.blur = Some(cx.on_focus_out(
            &self.focus,
            window,
            move |_, _, _, _| blur.store(false, Ordering::Release),
        ));
        let active = lease.clone();
        self.format.auto_close_delimiters.activation = Some(cx.observe_window_activation(
            window,
            move |_, window, _| {
                if !window.is_window_active() {
                    active.store(false, Ordering::Release);
                }
            },
        ));
        self.format.auto_close_delimiters.lease = Some(lease.clone());
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_host_authority = host_authority.clone();
        let worker_lease = lease.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_mount.is_current()
                && worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && worker_host_authority.worker_current(&visibility, &admission)
        });
        let (receiver, token) = match workers.begin_calculation_pad_auto_close_delimiters_save(
            path,
            baseline.clone(),
            desired,
            current,
        ) {
            Ok(value) => value,
            Err(error) => {
                self.format.auto_close_delimiters.pending = None;
                self.format.settle_auto_close_delimiters();
                self.format.auto_close_delimiters.status = Some(error);
                self.settle_format_wait(cx);
                cx.notify();
                return;
            }
        };
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let _ = weak.update(cx, |view, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) {
                    return;
                }
                let owns_operation = {
                    let owner = &view.format.auto_close_delimiters;
                    owner.busy
                        && owner.revision == revision
                        && owner.baseline.as_ref() == Some(&baseline)
                        && owner
                            .lease
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &lease))
                };
                if !owns_operation {
                    return;
                }
                view.format.settle_auto_close_delimiters();
                let mut reload = false;
                {
                    let owner = &mut view.format.auto_close_delimiters;
                    match result {
                        Ok(Ok(ack)) if ack.snapshot.display == desired => {
                            owner.baseline = Some(ack.snapshot);
                            owner.pending = None;
                            owner.uncertain = false;
                            owner.conflicted = false;
                            owner.status = None;
                        }
                        Ok(Ok(_)) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(
                                "Auto-close delimiters were saved but could not be verified; reloading the checked value.".into(),
                            );
                            reload = true;
                        }
                        Ok(Err(CalculationPadAutoCloseDelimitersError::CommittedUnverified(error))) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(format!(
                                "Auto-close delimiters may have been saved: {error}. Reloading the checked value."
                            ));
                            reload = true;
                        }
                        Ok(Err(CalculationPadAutoCloseDelimitersError::Conflict)) => {
                            owner.pending = None;
                            owner.conflicted = true;
                            owner.status = Some(
                                "Auto-close delimiters changed elsewhere; refreshing the checked value.".into(),
                            );
                            reload = true;
                        }
                        Ok(Err(CalculationPadAutoCloseDelimitersError::Canceled)) => {
                            owner.pending = None;
                            owner.status = None;
                        }
                        Ok(Err(error)) => {
                            owner.pending = None;
                            owner.status = Some(error.to_string());
                        }
                        Err(error) => {
                            owner.pending = None;
                            owner.uncertain = true;
                            owner.status = Some(format!(
                                "Auto-close delimiters save acknowledgement is uncertain: {error}. Reloading the checked value."
                            ));
                            reload = true;
                        }
                    }
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                }
                view.settle_format_wait(cx);
                cx.notify();
                if reload && view.open && !view.transition_pending {
                    view.load_auto_close_delimiters(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_auto_close_delimiters_if_missing(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.format.auto_close_delimiters.baseline.is_none()
            || self.format.auto_close_delimiters.conflicted
            || self.format.auto_close_delimiters.uncertain
        {
            self.load_auto_close_delimiters(cx);
        }
    }

    pub(super) fn load_auto_close_delimiters(&mut self, cx: &mut Context<Self>) {
        if self.format.auto_close_delimiters.loading
            || self.format.auto_close_delimiters.busy
            || self.pending_copy
            || self.transition_pending
            || !self.open
            || self.session.as_ref().is_none_or(|session| session.pending_transition().is_some())
        {
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.auto_close_delimiters.status = Some(
                "Calculation Pad's native window could not be verified for Auto-close delimiters.".into(),
            );
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root.settings_save_workers.begin_calculation_pad_auto_close_delimiters_read(
                root.settings_path.clone(),
            ) {
                Ok(receiver) => (receiver, permit),
                Err(error) => {
                    self.format.auto_close_delimiters.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        };
        self.format.auto_close_delimiters.loading = true;
        self.format.auto_close_delimiters.status = Some("Reading Auto-close delimiters…".into());
        let mount = self.mount.clone();
        let revision = self.format.auto_close_delimiters.revision;
        let presentation_epoch = self.presentation_epoch;
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !view.format.auto_close_delimiters.loading
                    || view.format.auto_close_delimiters.revision != revision
                {
                    return;
                }
                let presentation_is_current = view.open
                    && !view.transition_pending
                    && view.presentation_epoch == presentation_epoch;
                let host_is_current = host_authority.matches_view(view)
                    && host_authority.worker_current(&visibility, &admission)
                    && view.host.window_id() == host_authority.host;
                let owner = &mut view.format.auto_close_delimiters;
                owner.loading = false;
                if !presentation_is_current || !host_is_current {
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                    owner.status = Some(
                        "Auto-close delimiters read was superseded; retry from Config Menu.".into(),
                    );
                    view.settle_format_wait(cx);
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(snapshot)) => {
                        owner.baseline = Some(snapshot);
                        owner.pending = None;
                        owner.uncertain = false;
                        owner.conflicted = false;
                        owner.status = None;
                    }
                    Ok(Err(error)) => owner.status = Some(error.to_string()),
                    Err(error) => {
                        owner.status = Some(format!("Auto-close delimiters read failed: {error}"));
                    }
                }
                owner.revision = owner.revision.wrapping_add(1).max(1);
                view.settle_format_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_completion_if_missing(&mut self, cx: &mut Context<Self>) {
        if self.format.completion.baseline.is_none()
            || self.format.completion.conflicted
            || self.format.completion.uncertain
        {
            self.load_completion(cx);
        }
    }

    pub(super) fn load_completion(&mut self, cx: &mut Context<Self>) {
        if self.format.completion.loading
            || self.format.completion.busy
            || self.pending_copy
            || self.transition_pending
            || !self.open
            || self
                .session
                .as_ref()
                .is_none_or(|session| session.pending_transition().is_some())
        {
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.completion.status = Some(
                "Calculation Pad's native window could not be verified for Completions.".into(),
            );
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_calculation_pad_completion_read(root.settings_path.clone())
            {
                Ok(receiver) => (receiver, permit),
                Err(error) => {
                    self.format.completion.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        };
        self.format.completion.loading = true;
        self.format.completion.status = Some("Reading Completions…".into());
        let mount = self.mount.clone();
        let revision = self.format.completion.revision;
        let presentation_epoch = self.presentation_epoch;
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !view.format.completion.loading
                    || view.format.completion.revision != revision
                {
                    return;
                }
                let presentation_is_current = view.open
                    && !view.transition_pending
                    && view.presentation_epoch == presentation_epoch;
                let host_is_current = host_authority.matches_view(view)
                    && host_authority.worker_current(&visibility, &admission)
                    && view.host.window_id() == host_authority.host;
                let owner = &mut view.format.completion;
                owner.loading = false;
                if !presentation_is_current || !host_is_current {
                    owner.revision = owner.revision.wrapping_add(1).max(1);
                    owner.status = Some(
                        "Completions read was superseded; retry from Config Menu.".into(),
                    );
                    view.settle_format_wait(cx);
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(snapshot)) => {
                        owner.baseline = Some(snapshot);
                        owner.pending = None;
                        owner.uncertain = false;
                        owner.conflicted = false;
                        owner.status = None;
                    }
                    Ok(Err(error)) => owner.status = Some(error.to_string()),
                    Err(error) => {
                        owner.status = Some(format!("Completions read failed: {error}"));
                    }
                }
                owner.revision = owner.revision.wrapping_add(1).max(1);
                view.settle_format_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_source_display_if_missing(&mut self, cx: &mut Context<Self>) {
        if self.format.source_display.baseline.is_none()
            || self.format.source_display.conflicted
        {
            self.load_source_display(cx);
        }
    }

    pub(super) fn load_source_display(&mut self, cx: &mut Context<Self>) {
        if self.format.source_display.loading
            || self.format.source_display.busy
            || self.format.source_display.uncertain
            || self.pending_copy
            || self.transition_pending
            || !self.open
            || self.session.as_ref().is_none_or(|session| session.pending_transition().is_some())
        {
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.source_display.status = Some(
                "Calculation Pad's native window could not be verified for Source display.".into(),
            );
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_calculation_pad_source_display_read(root.settings_path.clone())
            {
                Ok(receiver) => (receiver, permit),
                Err(error) => {
                    self.format.source_display.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        };
        self.format.source_display.loading = true;
        self.format.source_display.status = Some("Reading Source display…".into());
        let mount = self.mount.clone();
        let revision = self.format.source_display.revision;
        let presentation_epoch = self.presentation_epoch;
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let applied = weak.update(cx, |view, cx| {
                if !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !view.format.source_display.loading
                    || view.format.source_display.revision != revision
                {
                    return None;
                }
                view.format.source_display.loading = false;
                if !view.open
                    || view.transition_pending
                    || view.presentation_epoch != presentation_epoch
                    || !host_authority.matches_view(view)
                    || view.host.window_id() != host_authority.host
                {
                    view.format.source_display.revision =
                        view.format.source_display.revision.wrapping_add(1).max(1);
                    view.format.source_display.status = Some(
                        "Source display read was superseded; retry from Config Menu.".into(),
                    );
                    view.settle_format_wait(cx);
                    cx.notify();
                    return None;
                }
                let previous_display = view.format.display();
                let changed = match result {
                    Ok(Ok(snapshot)) => {
                        view.format.source_display.baseline = Some(snapshot);
                        view.format.source_display.pending = None;
                        view.format.source_display.uncertain = false;
                        view.format.source_display.conflicted = false;
                        view.format.source_display.status = None;
                        let current = view.format.display();
                        previous_display.line_numbers != current.line_numbers
                            || previous_display.word_wrap != current.word_wrap
                    }
                    Ok(Err(error)) => {
                        view.format.source_display.status = Some(error.to_string());
                        view.format.source_display.conflicted =
                            view.format.source_display.baseline.is_some();
                        false
                    }
                    Err(error) => {
                        view.format.source_display.status =
                            Some(format!("Source display read failed: {error}"));
                        view.format.source_display.conflicted =
                            view.format.source_display.baseline.is_some();
                        false
                    }
                };
                view.format.source_display.revision =
                    view.format.source_display.revision.wrapping_add(1).max(1);
                let source_revision = view.format.source_display.revision;
                view.settle_format_wait(cx);
                cx.notify();
                changed.then_some((view.host, previous_display, source_revision))
            });
            if let Ok(Some((host, previous_display, revision))) = applied
                && let Some(view_entity) = weak.upgrade()
            {
                let current_mount = mount.clone();
                let current_host_authority = host_authority.clone();
                let _ = update_kit_window_content(host, &view_entity, cx, |view, window, cx| {
                    if current_mount.is_current()
                        && current_mount.matches(&view.mount)
                        && view.open
                        && !view.transition_pending
                        && view.presentation_epoch == presentation_epoch
                        && view.format.source_display.revision == revision
                        && current_host_authority.matches_view(view)
                        && window.window_handle().window_id() == current_host_authority.host
                    {
                        view.apply_source_display_change(previous_display, window, cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_source_display(
        &mut self,
        receipt: &super::ConfigMenuReceipt,
        desired: CalculationPadSourceDisplay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.config_menu_action_is_current(receipt, window, cx)
            || self.format.source_display.revision != receipt.source_display_revision
            || self.format.source_display.loading
            || self.format.source_display.busy
            || self.format.source_display.uncertain
            || self.format.source_display.conflicted
        {
            return;
        }
        let Some(baseline) = self.format.source_display.baseline.clone() else {
            self.load_source_display(cx);
            return;
        };
        if baseline.display == desired {
            self.editor.focus_handle(cx).focus(window, cx);
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.source_display.status = Some(
                "Calculation Pad's native window could not be verified for Source display.".into(),
            );
            cx.notify();
            return;
        };
        if !host_authority.matches_view(self)
            || !self.host_authority_is_current(&host_authority, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };

        let previous_display = self.format.display();
        self.format.source_display.pending = Some(desired);
        self.format.source_display.revision =
            self.format.source_display.revision.wrapping_add(1).max(1);
        let revision = self.format.source_display.revision;
        self.format.source_display.busy = true;
        self.format.source_display.status = Some("Saving Source display…".into());
        self.editor.focus_handle(cx).focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.format.source_display.blur = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let active = lease.clone();
        self.format.source_display.activation = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        self.format.source_display.lease = Some(lease.clone());
        self.apply_source_display_change(previous_display, window, cx);

        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_host_authority = host_authority.clone();
        let worker_lease = lease.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_mount.is_current()
                && worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && worker_host_authority.worker_current(&visibility, &admission)
        });
        let (receiver, token) = match workers.begin_calculation_pad_source_display_save(
            path,
            baseline.clone(),
            desired,
            current,
        ) {
            Ok(value) => value,
            Err(error) => {
                let current_display = self.format.display();
                self.format.source_display.pending = None;
                self.format.settle_source_display();
                self.format.source_display.status = Some(error.clone());
                self.message = Some(error);
                self.apply_source_display_change(current_display, window, cx);
                self.settle_format_wait(cx);
                cx.notify();
                return;
            }
        };
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        let presentation_epoch = receipt.presentation_epoch;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            workers.acknowledge_boolean_preference_save(token.id());
            let settled = weak.update(cx, |view, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) {
                    return None;
                }
                let source = &view.format.source_display;
                let owns_operation = source.busy
                    && source.revision == revision
                    && source.baseline.as_ref() == Some(&baseline)
                    && source.lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, &lease));
                if !owns_operation {
                    return None;
                }
                let previous = view.format.display();
                view.format.settle_source_display();
                let mut reload = false;
                match result {
                    Ok(Ok(ack)) if ack.snapshot.display == desired => {
                        view.format.source_display.baseline = Some(ack.snapshot);
                        view.format.source_display.pending = None;
                        view.format.source_display.uncertain = false;
                        view.format.source_display.conflicted = false;
                        view.format.source_display.status = None;
                    }
                    Ok(Ok(_)) => {
                        view.format.source_display.pending = None;
                        view.format.source_display.uncertain = true;
                        view.format.source_display.status = Some(
                            "Source display was saved but its acknowledgement did not match. Close Multi Launcher and manually relaunch.".into(),
                        );
                        view.message = view.format.source_display.status.clone();
                    }
                    Ok(Err(CalculationPadSourceDisplayError::CommittedUnverified(error))) => {
                        view.format.source_display.uncertain = true;
                        view.format.source_display.status = Some(format!(
                            "Source display may have been saved: {error}. Close Multi Launcher and manually relaunch."
                        ));
                        view.message = view.format.source_display.status.clone();
                    }
                    Ok(Err(CalculationPadSourceDisplayError::Conflict)) => {
                        view.format.source_display.pending = None;
                        view.format.source_display.conflicted = true;
                        view.format.source_display.status = Some(
                            "Source display settings changed; refreshing the checked values.".into(),
                        );
                        view.message = view.format.source_display.status.clone();
                        reload = true;
                    }
                    Ok(Err(CalculationPadSourceDisplayError::Canceled)) => {
                        view.format.source_display.pending = None;
                        view.format.source_display.status = None;
                    }
                    Ok(Err(error)) => {
                        view.format.source_display.pending = None;
                        view.format.source_display.status = Some(error.to_string());
                        view.message = view.format.source_display.status.clone();
                    }
                    Err(error) => {
                        view.format.source_display.pending = None;
                        view.format.source_display.status = Some(format!(
                            "Source display save failed: {error}"
                        ));
                        view.message = view.format.source_display.status.clone();
                    }
                }
                view.format.source_display.revision =
                    view.format.source_display.revision.wrapping_add(1).max(1);
                let current = view.format.display();
                let display_changed = previous.line_numbers != current.line_numbers
                    || previous.word_wrap != current.word_wrap;
                let host = view.host;
                let current_mount = view.mount.clone();
                let source_revision = view.format.source_display.revision;
                view.settle_format_wait(cx);
                cx.notify();
                Some((
                    host,
                    previous,
                    current_mount,
                    source_revision,
                    display_changed,
                    reload,
                ))
            });
            if let Ok(Some((host, previous, current_mount, source_revision, display_changed, reload))) = settled
                && let Some(view_entity) = weak.upgrade()
            {
                let current_host_authority = host_authority.clone();
                let _ = update_kit_window_content(host, &view_entity, cx, |view, window, cx| {
                    if !current_mount.is_current()
                        || !current_mount.matches(&view.mount)
                        || !view.open
                        || view.transition_pending
                        || view.presentation_epoch != presentation_epoch
                        || view.format.source_display.revision != source_revision
                        || !current_host_authority.matches_view(view)
                        || window.window_handle().window_id() != current_host_authority.host
                    {
                        return;
                    }
                    if display_changed {
                        view.apply_source_display_change(previous, window, cx);
                    }
                    if reload {
                        view.load_source_display(cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn settle_format_wait(&self, cx: &mut Context<Self>) {
        if self.blocks_close() {
            return;
        }
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.restart_status.as_deref() == Some(WAIT) {
                    root.restart_status = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn save_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.save_format_with_focus(self.focus.clone(), None, window, cx);
    }

    pub(super) fn save_format_with_focus(
        &mut self,
        focus: FocusHandle,
        menu_receipt: Option<ConfigMenuReceipt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let authority_is_current = if let Some(receipt) = menu_receipt.as_ref() {
            self.format_menu_popup_is_current(receipt, window, cx)
        } else {
            self.current(window, cx)
        };
        if self.document_panel != DocumentPanel::Closed
            || self.format.busy
            || self.format.uncertain
            || self.format.conflicted
            || self.pending_copy
            || self.transition_pending
            || self
                .session
                .as_ref()
                .is_none_or(|s| s.pending_transition().is_some())
            || !authority_is_current
            || !focus.is_focused(window)
            || menu_receipt
                .as_ref()
                .is_some_and(|receipt| !self.format_menu_receipt_matches(receipt, window))
        {
            return;
        }
        let Some(baseline) = self.format.baseline.clone() else {
            return;
        };
        let Some(draft) = self.format.draft else {
            return;
        };
        let Some(host_authority) = self.host_authority_receipt() else {
            self.format.status = Some("Calculation Pad's native window could not be verified for Format Save.".into());
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (permit, workers, path) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
            )
        };
        let lease = Arc::new(AtomicBool::new(true));
        let flag = lease.clone();
        self.format.blur = Some(cx.on_focus_out(&focus, window, move |_, _, _, _| {
            flag.store(false, Ordering::Release)
        }));
        let flag = lease.clone();
        self.format.activation = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                flag.store(false, Ordering::Release);
            }
        }));
        self.format.lease = Some(lease.clone());
        self.format.busy = true;
        let mount = self.mount.clone();
        let revision = self.format.revision;
        let visibility = self.visibility.clone();
        let worker_host_authority = host_authority.clone();
        let admission = self.admission.clone();
        let menu_receipt = menu_receipt.clone();
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                let authority_is_current = if let Some(receipt) = menu_receipt.as_ref() {
                    host_authority.matches_view(view)
                        && view.format_menu_popup_is_current(receipt, window, cx)
                } else {
                    view.current(window, cx)
                        && host_authority.matches_view(view)
                        && view.host_authority_is_current(&host_authority, window, cx)
                };
                if !mount.is_current() || !mount.matches(&view.mount) {
                    return;
                }
                if !view.format.busy
                    || view.format.revision != revision
                    || view.format.baseline.as_ref() != Some(&baseline)
                    || view.format.draft != Some(draft)
                    || !lease.load(Ordering::Acquire)
                    || !focus.is_focused(window)
                    || !authority_is_current
                    || menu_receipt
                        .as_ref()
                        .is_some_and(|receipt| !view.format_menu_receipt_matches(receipt, window))
                {
                    view.format.settle();
                    view.format.status = Some("Format save was superseded; try again.".into());
                    if let Some(receipt) = menu_receipt.as_ref() {
                        receipt.format_revision_guard
                            .set(view.format.revision.wrapping_add(1).max(1));
                    }
                    view.settle_format_wait(cx);
                    cx.notify();
                    return;
                }
                let worker_mount = mount.clone();
                let worker_lease = lease.clone();
                let worker_visibility = visibility.clone();
                let worker_host_authority = worker_host_authority.clone();
                let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                    worker_mount.is_current()
                        && worker_lease.load(Ordering::Acquire)
                        && !admission.is_fenced()
                        && worker_host_authority.worker_current(&worker_visibility, &admission)
                });
                let (receiver, token) = match workers.begin_calculation_pad_format_save(
                    path,
                    baseline.clone(),
                    draft,
                    current,
                ) {
                    Ok(v) => v,
                    Err(error) => {
                        view.format.settle();
                        view.format.status = Some(error);
                        if let Some(receipt) = menu_receipt.as_ref() {
                            receipt.format_revision_guard
                                .set(view.format.revision.wrapping_add(1).max(1));
                        }
                        view.settle_format_wait(cx);
                        cx.notify();
                        return;
                    }
                };
                let task = cx
                    .background_executor()
                    .spawn(async move { receiver.recv() });
                cx.spawn(async move |weak, cx| {
                    let _permit = permit;
                    let result = task.await;
                    workers.acknowledge_boolean_preference_save(token.id());
                    let source_display_change = weak.update(cx, |view, cx| {
                        if !mount.is_current() || !mount.matches(&view.mount) || !view.format.busy {
                            return None;
                        }
                        if view.format.revision != revision {
                            view.format.settle(); view.format.uncertain = true;
                            view.format.revision = view.format.revision.wrapping_add(1).max(1);
                            view.format.status = Some("Format acknowledgement is uncertain. Close Multi Launcher and manually relaunch; reopening this Pad does not reconcile it.".into());
                            view.settle_format_wait(cx); cx.notify(); return None;
                        }
                        let previous_display = view.format.display();
                        let mut source_display_changed = false;
                        let mut menu_commit_succeeded = false;
                        view.format.settle();
                        match result {
                            Ok(Ok(ack))
                                if CalculationPadResultFormat::from(ack.snapshot.display)
                                    == draft =>
                            {
                                let display = ack.snapshot.display;
                                source_display_changed = previous_display.line_numbers != display.line_numbers
                                    || previous_display.word_wrap != display.word_wrap;
                                view.format.baseline = Some(ack.snapshot);
                                view.format.draft = Some(draft);
                                view.format.revision = view.format.revision.wrapping_add(1).max(1);
                                view.format.status = None;
                                menu_commit_succeeded = true;
                            }
                            Ok(Err(CalculationPadFormatError::CommittedUnverified(error))) => {
                                view.format.uncertain = true;
                                view.format.revision = view.format.revision.wrapping_add(1).max(1);
                                view.format.status = Some(format!(
                                    "Format may have been saved: {error}. Close Multi Launcher and manually relaunch; reopening this Pad does not reconcile it."
                                ));
                            }
                            Ok(Err(CalculationPadFormatError::Conflict)) => { view.format.conflicted = true; view.format.status = Some("Format settings changed. Discard the draft, then reload before applying.".into()); }
                            Ok(Err(error)) => view.format.status = Some(error.to_string()),
                            _ => {
                                view.format.uncertain = true;
                                view.format.revision = view.format.revision.wrapping_add(1).max(1);
                                view.format.status = Some(
                                    "Format acknowledgement is uncertain. Close Multi Launcher and manually relaunch; reopening this Pad does not reconcile it."
                                        .into(),
                                );
                            }
                        }
                        if let Some(receipt) = menu_receipt.as_ref() {
                            let revision = view.format.revision;
                            let next_revision = if menu_commit_succeeded {
                                revision
                            } else {
                                revision.wrapping_add(1).max(1)
                            };
                            receipt.format_revision_guard.set(next_revision);
                        }
                        view.settle_format_wait(cx);
                        cx.notify();
                        source_display_changed.then_some((view.host, previous_display))
                    });
                    if let Ok(Some((host, previous_display))) = source_display_change
                        && let Some(view_entity) = weak.upgrade()
                    {
                        let current_mount = mount.clone();
                        let _ = update_kit_window_content(host, &view_entity, cx, |view, window, cx| {
                            if current_mount.is_current()
                                && current_mount.matches(&view.mount)
                                && view.open
                                && !view.transition_pending
                                && view.host.window_id() == window.window_handle().window_id()
                            {
                                view.apply_source_display_change(previous_display, window, cx);
                            }
                        });
                    }
                })
                .detach();
            });
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{format_action_current, format_receipt_current};
    use multi_launcher::calculation_pad::CalculationPadSession;

    #[test]
    fn formatting_receipt_rejects_changed_basis_and_format_revision() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        let basis = session.evaluation_basis();
        assert!(format_receipt_current(3, 3, basis, basis));
        assert!(!format_receipt_current(3, 4, basis, basis));
        session.replace_source("x = 1").unwrap();
        assert!(!format_receipt_current(
            3,
            3,
            basis,
            session.evaluation_basis()
        ));
    }

    #[test]
    fn stale_discard_and_reload_are_rejected_during_apply_or_transition() {
        assert!(format_action_current(4, 4, false, false, false, true));
        assert!(!format_action_current(4, 4, true, false, false, true));
        assert!(!format_action_current(4, 4, false, false, false, false));
        assert!(!format_action_current(4, 5, false, false, false, true));
        assert!(!format_action_current(4, 4, false, true, false, true));
    }
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Number(multi_launcher::settings::CalculationPadNumberMode),
    Exact(multi_launcher::settings::CalculationPadExactMode),
    Group(bool),
    Percent(bool),
}
fn format_receipt_current(
    issued: u64,
    current: u64,
    issued_basis: Option<EvaluationBasis>,
    current_basis: Option<EvaluationBasis>,
) -> bool {
    issued == current && issued_basis == current_basis
}
fn format_action_current(
    issued: u64,
    current: u64,
    busy: bool,
    uncertain: bool,
    pending_copy: bool,
    session_ready: bool,
) -> bool {
    issued == current && !busy && !uncertain && !pending_copy && session_ready
}
impl CalculationPadView {
    fn format_menu_preview_is_current(&self, receipt: &ConfigMenuReceipt) -> bool {
        self.open
            && !self.transition_pending
            && !self.admission.is_fenced()
            && !self.pending_copy
            && self.document_panel == DocumentPanel::Closed
            && self.config_menu_serial == receipt.serial
            && self.config_menu.as_ref().is_some_and(|menu| {
                menu.receipt.serial == receipt.serial
                    && Rc::ptr_eq(&menu.receipt.format_revision_guard, &receipt.format_revision_guard)
            })
            && self.mount.is_current()
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && receipt.host.matches_view(self)
            && receipt.presentation_epoch == self.presentation_epoch
            && receipt.document_revision == self.document_revision
            && self.session.as_ref().and_then(|session| session.evaluation_basis()) == receipt.basis
            && self.session.as_ref().and_then(|session| session.pending_transition()) == receipt.pending
            && self.session.as_ref().and_then(|session| session.document_options()) == receipt.options
            && receipt.format_revision_guard.get() == self.format.revision
            && !self.format.busy
            && !self.format.uncertain
            && !self.format.conflicted
    }

    fn format_menu_interaction_is_current(
        &self,
        receipt: &ConfigMenuReceipt,
        window: &Window,
    ) -> bool {
        self.config_menu_receipt_matches(receipt, window)
            && self.config_menu.as_ref().is_some_and(|menu| {
                menu.receipt.serial == receipt.serial
                    && Rc::ptr_eq(&menu.receipt.format_revision_guard, &receipt.format_revision_guard)
            })
    }

    fn format_menu_receipt_matches(
        &self,
        receipt: &ConfigMenuReceipt,
        window: &Window,
    ) -> bool {
        self.format_menu_interaction_is_current(receipt, window)
    }

    fn format_menu_popup_is_current(
        &self,
        receipt: &ConfigMenuReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.format_menu_receipt_matches(receipt, window)
            || window.has_active_dialog(cx)
            || !receipt.host.worker_current(&self.visibility, &self.admission)
        {
            return false;
        }
        let Some(menu) = self.config_menu.as_ref() else {
            return false;
        };
        let number_format_focus = menu
            .number_format_focus
            .try_borrow()
            .ok()
            .and_then(|focus| focus.as_ref().cloned());
        window.focused(cx).is_some_and(|focus| {
            focus == menu.focus
                || menu.focus.contains(&focus, window)
                || number_format_focus
                    .as_ref()
                    .is_some_and(|focus| focus.is_focused(window))
                || self.format.focus[10].is_focused(window)
        })
    }

    pub(super) fn handle_precision_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.handle_precision_menu_keystroke(
            event.keystroke.key.as_str(),
            event.keystroke.modifiers,
            event.is_held,
            window,
            cx,
        )
    }

    pub(super) fn handle_precision_menu_keystroke(
        &mut self,
        key: &str,
        modifiers: Modifiers,
        is_held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if modifiers != Modifiers::default() {
            return false;
        }
        let Some(menu) = self.config_menu.as_ref() else {
            return false;
        };
        let receipt = menu.receipt.clone();
        let precision_enabled = menu.precision_enabled;
        let number_format_focus = menu
            .number_format_focus
            .try_borrow()
            .ok()
            .and_then(|focus| focus.as_ref().cloned());
        let Some(number_format_focus) = number_format_focus else {
            return false;
        };
        if !self.format_menu_popup_is_current(&receipt, window, cx) {
            return false;
        }

        match key {
            "tab"
                if !is_held
                    && precision_enabled
                    && !self.format.focus[10].is_focused(window)
                    && number_format_focus.contains(&self.format.focus[10], window)
                    && self.format_menu_preview_is_current(&receipt) =>
            {
                self.format.focus[10].focus(window, cx);
                true
            }
            "left" | "right" if self.format.focus[10].is_focused(window) => {
                if precision_enabled && self.format_menu_preview_is_current(&receipt) {
                    let delta = if key == "right" {
                        1.0
                    } else {
                        -1.0
                    };
                    self.format.precision_slider.update(cx, |slider, cx| {
                        slider.step_thumb(false, delta, window, cx);
                    });
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn preview_format_precision(&mut self, value: f32, cx: &mut Context<Self>) {
        let Some(receipt) = self.config_menu.as_ref().map(|menu| menu.receipt.clone()) else {
            return;
        };
        if !self.format_menu_preview_is_current(&receipt) {
            return;
        }
        if let Some(menu) = &self.config_menu {
            if let Ok(mut gesture) = menu.precision_gesture.try_borrow_mut()
                && gesture.pressed_at.is_some()
            {
                gesture.changed = true;
            }
        }
        let Some(mut draft) = self.format.draft else {
            return;
        };
        let decimal_places = value.round().clamp(0.0, 15.0) as u8;
        if draft.decimal_places == decimal_places {
            return;
        }
        draft.decimal_places = decimal_places;
        self.format.draft = Some(draft);
        self.format.revision = self.format.revision.wrapping_add(1).max(1);
        receipt.format_revision_guard.set(self.format.revision);
        self.format.status = None;
        cx.notify();
    }

    pub(super) fn schedule_format_precision_release(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.config_menu.as_ref() else {
            return;
        };
        let receipt = menu.receipt.clone();
        let pointer_release = menu
            .precision_gesture
            .try_borrow_mut()
            .ok()
            .and_then(|mut gesture| gesture.release.take());
        let close_after_release = pointer_release.is_some_and(|release| !release.dragged);
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let _ = host.update(cx, |_, window, app| {
                let _ = weak.update(app, |view, cx| {
                    view.finish_format_precision_release(
                        &receipt,
                        close_after_release,
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    pub(super) fn close_format_menu_after_slider_click(
        &mut self,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(receipt) = self
            .config_menu
            .as_ref()
            .filter(|menu| menu.receipt.serial == serial)
            .map(|menu| menu.receipt.clone())
        else {
            return;
        };
        if !self.format_menu_popup_is_current(&receipt, window, cx) {
            return;
        }
        self.defer_format_menu_close(receipt, window, cx);
    }

    fn finish_format_precision_release(
        &mut self,
        receipt: &ConfigMenuReceipt,
        close_after_release: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.format_menu_popup_is_current(receipt, window, cx) {
            return;
        }
        if close_after_release {
            self.defer_format_menu_close(receipt.clone(), window, cx);
            return;
        }
        if !self.format.dirty() {
            return;
        }
        let focus = self.format.focus[10].clone();
        focus.focus(window, cx);
        if focus.is_focused(window) {
            self.save_format_with_focus(focus, Some(receipt.clone()), window, cx);
        }
    }

    fn defer_format_menu_close(
        &mut self,
        receipt: ConfigMenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.config_menu.as_ref() else {
            return;
        };
        let selection = menu.selection.clone();
        let focus = menu.focus.clone();
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let should_close = weak.update(app, |view, cx| {
                if !view.format_menu_popup_is_current(&receipt, window, cx) {
                    return false;
                }
                selection.set(view.format.dirty().then_some(ConfigMenuAction::CommitFormat));
                true
            }).unwrap_or(false);
            if should_close {
                focus.focus(window, app);
                focus.dispatch_action(&gpui_kit::base::actions::Cancel, window, app);
            }
        });
    }

    fn change_format(
        &mut self,
        change: Change,
        revision: u64,
        basis: Option<EvaluationBasis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.format.conflicted
            || !format_action_current(
                revision,
                self.format.revision,
                self.format.busy,
                self.format.uncertain,
                self.pending_copy,
                self.session
                    .as_ref()
                    .is_some_and(|session| session.pending_transition().is_none()),
            )
            || !self.current(window, cx)
            || !format_receipt_current(
                revision,
                self.format.revision,
                basis,
                self.session.as_ref().and_then(|s| s.evaluation_basis()),
            )
        {
            return;
        }
        let evaluation = self.session.as_mut().and_then(|s| s.shared_evaluation());
        let values = || {
            evaluation
                .iter()
                .flat_map(|evaluation| evaluation.lines.iter())
                .filter_map(|row| {
                    if let LineOutcome::Value(value) = &row.outcome {
                        Some(value)
                    } else {
                        None
                    }
                })
        };
        let precision = values().any(calculation_pad::result_format::supports_precision);
        let percent = values().any(calculation_pad::result_format::supports_percent);
        let Some(mut draft) = self.format.draft else {
            return;
        };
        use multi_launcher::settings::CalculationPadNumberMode as Number;
        match change {
            Change::Number(value) if value == Number::Auto || precision => {
                draft.number_mode = value
            }
            Change::Exact(value) => draft.exact_mode = value,
            Change::Group(value) => draft.group_digits = value,
            Change::Percent(value) if percent => draft.percent = value,
            _ => return,
        }
        if self.format.draft != Some(draft) {
            self.format.draft = Some(draft);
            self.format.revision = self.format.revision.wrapping_add(1).max(1);
            self.format.status = None;
            cx.notify();
        }
    }

    pub(super) fn apply_format_menu_change(
        &mut self,
        change: Change,
        receipt: &ConfigMenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.config_menu_action_is_current(receipt, window, cx) {
            return;
        }
        let revision = receipt.format_revision_guard.get();
        self.change_format(change, revision, receipt.basis, window, cx);
        if self.format.dirty() {
            self.save_format(window, cx);
        }
    }

    pub(super) fn commit_pending_format(
        &mut self,
        receipt: &ConfigMenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.config_menu_action_is_current(receipt, window, cx) && self.format.dirty() {
            self.save_format(window, cx);
        }
    }
    pub(super) fn format_panel(
        &self,
        basis: Option<EvaluationBasis>,
        document_pending: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Number format"));
        if let Some(status) = &self.format.status {
            panel = panel.child(Label::new(status.clone()));
        }
        if self.format.dirty() {
            let revision = self.format.revision;
            let mount = self.mount.clone();
            let discard_mount = self.mount.clone();
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("pad-format-retry-{revision}")))
                            .label("Retry format save")
                            .disabled(
                                self.format.busy
                                    || self.format.uncertain
                                    || self.format.conflicted
                                    || document_pending
                                    || self.pending_copy,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if mount.is_current()
                                    && mount.matches(&view.mount)
                                    && format_action_current(
                                        revision,
                                        view.format.revision,
                                        view.format.busy,
                                        view.format.uncertain,
                                        view.pending_copy,
                                        view.session.as_ref().is_some_and(|session| {
                                            session.pending_transition().is_none()
                                        }),
                                    )
                                    && !view.format.conflicted
                                    && view.session.as_ref().and_then(|session| session.evaluation_basis()) == basis
                                    && view.current(window, cx)
                                {
                                    view.save_format(window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("pad-format-discard-{revision}")))
                            .label("Discard pending format")
                            .disabled(
                                self.format.busy
                                    || self.format.uncertain
                                    || document_pending
                                    || self.pending_copy,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if discard_mount.is_current()
                                    && discard_mount.matches(&view.mount)
                                    && format_action_current(
                                        revision,
                                        view.format.revision,
                                        view.format.busy,
                                        view.format.uncertain,
                                        view.pending_copy,
                                        view.session.as_ref().is_some_and(|session| {
                                            session.pending_transition().is_none()
                                        }),
                                    )
                                    && view.session.as_ref().and_then(|session| session.evaluation_basis()) == basis
                                    && view.current(window, cx)
                                {
                                    if let Some(snapshot) = &view.format.baseline {
                                        view.format.draft = Some(snapshot.display.into());
                                        if !view.format.conflicted {
                                            view.format.status = None;
                                        }
                                        view.format.revision = view.format.revision.wrapping_add(1).max(1);
                                        view.settle_format_wait(cx);
                                        cx.notify();
                                    }
                                }
                            })),
                    ),
            );
        } else if !self.format.uncertain {
            let revision = self.format.revision;
            let mount = self.mount.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!("pad-format-reload-{revision}")))
                    .label("Reload result format")
                    .disabled(
                        self.format.busy
                            || self.format.dirty()
                            || document_pending
                            || self.pending_copy,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if mount.is_current()
                            && mount.matches(&view.mount)
                            && format_action_current(
                                revision,
                                view.format.revision,
                                view.format.busy,
                                view.format.uncertain,
                                view.pending_copy,
                                view.session
                                    .as_ref()
                                    .is_some_and(|session| session.pending_transition().is_none()),
                            )
                            && !view.format.dirty()
                            && view.current(window, cx)
                        {
                            view.load_format(cx);
                        }
                    })),
            );
        }
        panel.into_any_element()
    }
}
