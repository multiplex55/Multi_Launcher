use super::*;
use crate::gpui_frontend::utility_host::{ShellGeometry, default_popup_geometry};

const GEOMETRY_KEY: &str = "gesture-binding-editor";

#[derive(Clone, Copy)]
pub(super) enum Retirement {
    Dock,
    Close,
    ParentLost,
}

pub(super) struct NativeHost {
    pub(super) window: AnyWindowHandle,
    pub(super) native: NativeWindow,
    pub(super) lease: Arc<AtomicBool>,
    pub(super) geometry: Option<ShellGeometry>,
    _closed: Subscription,
}

pub(super) struct PendingHost {
    source: NativeWindow,
    revision: u64,
}

#[derive(Clone, Copy)]
enum FieldFocus {
    Label,
    Action,
    Category,
    SavedCategory,
    ExecuteArgs,
    Filter,
    Args,
    Window,
}

struct Transfer {
    label: Entity<InputState>,
    action: Entity<InputState>,
    execute_args: Entity<InputState>,
    picker: query_picker::QueryPicker,
    focus: FieldFocus,
}

impl BindAction {
    fn geometry_root(&self, _cx: &App) -> Option<Entity<RootWindow>> {
        self.root.upgrade()
    }

    fn place_native(&self, native: NativeWindow, cx: &App) -> Result<(), String> {
        let root = self.geometry_root(cx).ok_or("Mouse Gestures closed before placement.")?;
        let key = UtilityToolKey::parse(GEOMETRY_KEY).map_err(|error| error.to_string())?;
        let stored = {
            let mut store = root.read(cx).utility_size_store.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        };
        let target = checked_geometry_target(native).ok_or("Bind action HWND could not be checked.")?;
        let geometry = match stored {
            Some(saved) => saved,
            None => native_window_metrics(target, 1.0)?
                .and_then(|metrics| default_popup_geometry(metrics, (DEFAULT_WIDTH, DEFAULT_HEIGHT)))
                .ok_or("Could not measure Bind action window chrome.")?,
        };
        restore_native_window_geometry(target, Some(geometry), (MIN_WIDTH as i32, MIN_HEIGHT as i32), 1.0)?;
        Ok(())
    }

    fn observe_native_geometry(&self, native: NativeWindow, cx: &App) -> Option<ShellGeometry> {
        let root = self.geometry_root(cx)?;
        let root = root.read(cx);
        let key = UtilityToolKey::parse(GEOMETRY_KEY).ok()?;
        match ShellGeometry::attach(native, key, self.mount.clone(), root.hash_geometry_sequence.clone(), root.hash_wake_signal.clone()) {
            Ok(observer) => Some(observer),
            Err(error) => {
                tracing::warn!(%error, "could not observe Bind action window geometry");
                None
            }
        }
    }

    fn save_native_geometry(&self, host: &NativeHost, cx: &mut Context<Self>) {
        if !self.mount.is_current() || !host.lease.load(Ordering::Acquire) || !native_window_is_valid(host.native) {
            return;
        }
        let Some((sample, factory)) = host.geometry.as_ref().and_then(ShellGeometry::take) else { return; };
        let root = self.root.clone();
        let native = host.native;
        let Ok(key) = UtilityToolKey::parse(GEOMETRY_KEY) else { return; };
        cx.spawn(async move |_, cx| {
          let _ = root.update(cx, |root, cx| {
            let mut store = root.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(key) {
                crate::gpui_frontend::utility_host::reset_factory_outer_size(native, (DEFAULT_WIDTH, DEFAULT_HEIGHT))
            } else {
                store.effective_native_geometry(key).is_none().then_some(factory).flatten()
            };
            let result = store.observe_native_geometry(key, sample, factory);
            drop(store);
            match result {
                Ok(Some(_)) => root.start_utility_size_ack_poll(cx),
                Err(error) => tracing::warn!(%error, "could not save Bind action window geometry"),
                Ok(None) => {}
            }
          });
        }).detach();
    }

    fn parent_native(&self, cx: &Context<Self>) -> Option<NativeWindow> {
        let manager = self.manager.upgrade()?;
        let manager = manager.read(cx);
        manager.binding_parent_current(cx.entity_id(), &self.mount, cx).then_some(manager.host_native).flatten()
    }

    fn source_ready(&self, pending: &PendingHost, cx: &Context<Self>) -> bool {
        self.parent_native(cx).is_some()
            && self.pending.as_ref().is_some_and(|live| live.source == pending.source && live.revision == pending.revision)
            && self.manager.upgrade().and_then(|manager| manager.read(cx).root.upgrade()).is_some_and(|root|
                root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) == pending.revision)
    }

    fn focus_field(&self, focus: FieldFocus, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match focus {
            FieldFocus::Label => self.label.focus_handle(cx),
            FieldFocus::Action => self.action.focus_handle(cx),
            FieldFocus::Category => self.picker.category.focus_handle(cx),
            FieldFocus::SavedCategory => self.picker.saved_category.focus_handle(cx),
            FieldFocus::ExecuteArgs => self.execute_args.focus_handle(cx),
            FieldFocus::Filter => self.picker.filter.focus_handle(cx),
            FieldFocus::Args => self.picker.args.focus_handle(cx),
            FieldFocus::Window => self.focus.clone(),
        };
        focus.focus(window, cx);
    }

    fn focused_field(&self, window: &Window, cx: &App) -> FieldFocus {
        if self.label.focus_handle(cx).is_focused(window) { FieldFocus::Label }
        else if self.action.focus_handle(cx).is_focused(window) { FieldFocus::Action }
        else if self.execute_args.focus_handle(cx).is_focused(window) { FieldFocus::ExecuteArgs }
        else if self.picker.category.focus_handle(cx).contains_focused(window, cx) { FieldFocus::Category }
        else if self.picker.saved_category.focus_handle(cx).contains_focused(window, cx) { FieldFocus::SavedCategory }
        else if self.picker.filter.focus_handle(cx).is_focused(window) { FieldFocus::Filter }
        else if self.picker.args.focus_handle(cx).is_focused(window) { FieldFocus::Args }
        else { FieldFocus::Window }
    }

    pub(super) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || window.has_active_dialog(cx) || !self.authority(cx).window_current(window, cx) { return; }
        let Some(manager) = self.manager.upgrade() else { return; };
        let manager = manager.read(cx);
        if manager.busy || self.parent_native(cx).is_none() { return; }
        let Some(root) = manager.root.upgrade() else { return; };
        let Some(permit) = root.read(cx).restart_admission.admit() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let Some(source) = checked_native_window(window).ok().flatten() else { return; };
        if current_foreground_identity() != Some(source.identity) { return; }
        let inputs = [&self.label, &self.action, &self.execute_args, &self.picker.filter, &self.picker.args];
        if inputs.iter().any(|field| field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())) {
            self.host_error = Some("Finish the active field composition before changing windows.".into());
            cx.notify();
            return;
        }
        let focus = self.focused_field(window, cx);
        let to_native = self.native.is_none();
        let parent = self.parent;
        let source_window = window.window_handle();
        self.drag = None;
        self.pending = Some(PendingHost { source, revision });
        self.host_error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let Some(child) = weak.upgrade() else { return; };
            let pending = PendingHost { source, revision };
            let destination = if to_native {
                let content = child.clone();
                cx.update(|app| {
                    let options = WindowOptions {
                        window_bounds: Some(WindowBounds::centered(size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)), app)),
                        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
                        titlebar: Some(TitlebarOptions { title: Some("Bind action".into()), ..Default::default() }),
                        show: false,
                        focus: false,
                        ..Default::default()
                    };
                    crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
                        let weak = content.downgrade();
                        window.on_window_should_close(app, move |window, app| {
                            weak.update(app, |child, cx| child.close(window, cx)).ok();
                            false
                        });
                        content
                    }).map(|(handle, _)| handle)
                })
            } else { Ok(parent) };
            let destination = match destination {
                Ok(destination) => destination,
                Err(error) => {
                    child.update(cx, |child, cx| child.fail_transfer(&pending, source_window, focus, error.to_string(), cx));
                    return;
                }
            };
            let prepared = update_kit_window_content(destination, &child, cx, |child, window, cx| {
                let target = checked_native_window(window).ok().flatten()?;
                if !child.source_ready(&pending, cx) || current_foreground_identity() != Some(source.identity)
                    || (!to_native && child.parent_native(cx) != Some(target))
                { return None; }
                let fields = Transfer::prepare(child, focus, window, cx).map_err(|error| {
                    child.host_error = Some(error);
                }).ok()?;
                // The checked native show path bypasses GPUI's deferred hidden-window placement.
                if to_native && let Err(error) = child.place_native(target, cx) {
                    child.host_error = Some(format!("Could not place Bind action: {error}"));
                    return None;
                }
                Some((target, fields))
            }).ok().flatten();
            if let Some((target, fields)) = prepared {
                let accepted = (!to_native || set_native_window_visible(target, true).is_ok())
                    && current_foreground_identity() == Some(source.identity)
                    && activate_native_window(target).is_ok();
                if accepted {
                    for _ in 0..15 {
                        if checked_hash_popup_visible(target) && current_foreground_identity() == Some(target.identity) {
                            let committed = update_kit_window_content(destination, &child, cx, |child, window, cx| {
                                if !child.source_ready(&pending, cx) || !window.is_window_active()
                                    || checked_native_window(window).ok().flatten() != Some(target)
                                { return false; }
                                if let Err(error) = fields.apply(child, cx) {
                                    child.host_error = Some(error);
                                    return false;
                                }
                                if to_native {
                                    let geometry = child.observe_native_geometry(target, cx);
                                    child.native = Some(NativeHost::new(destination, target, geometry, cx));
                                } else {
                                    child.retire_native(Retirement::Dock, cx);
                                }
                                child.label = fields.label.clone();
                                child.action = fields.action.clone();
                                child.execute_args = fields.execute_args.clone();
                                child.picker = fields.picker.clone();
                                child.observe_fields(cx);
                                child.pending = None;
                                child.rebind_jump(window, cx);
                                child.focus_field(fields.focus, window, cx);
                                cx.notify();
                                if let Some(manager) = child.manager.upgrade() { manager.update(cx, |_, cx| cx.notify()); }
                                true
                            }).unwrap_or(false);
                            if committed { return; }
                        }
                        let still_current = child.update(cx, |child, cx| child.source_ready(&pending, cx));
                        let foreground = current_foreground_identity();
                        if !still_current || (foreground != Some(source.identity) && foreground != Some(target.identity)) { break; }
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                }
                if child.update(cx, |child, cx| child.source_ready(&pending, cx))
                    && current_foreground_identity() == Some(target.identity) && native_window_is_valid(source)
                {
                    let _ = activate_native_window(source);
                }
            }
            if to_native { let _ = destination.update(cx, |_, window, _| window.remove_window()); }
            child.update(cx, |child, cx| child.fail_transfer(&pending, source_window, focus, "Could not activate the Bind action destination.".into(), cx));
        }).detach();
    }

    fn fail_transfer(&mut self, pending: &PendingHost, source: AnyWindowHandle, focus: FieldFocus, error: String, cx: &mut Context<Self>) {
        if self.pending.as_ref().is_none_or(|live| live.source != pending.source || live.revision != pending.revision) { return; }
        self.pending = None;
        self.host_error.get_or_insert(error);
        let child = cx.entity();
        cx.defer(move |app| {
            let _ = update_kit_window_content(source, &child, app, |child, window, cx| {
                if window.is_window_active() { child.focus_field(focus, window, cx); }
            });
        });
        cx.notify();
    }

    pub(super) fn retire_native(&mut self, reason: Retirement, cx: &mut Context<Self>) {
        let Some(host) = self.native.take() else { return; };
        if !matches!(reason, Retirement::ParentLost) {
            self.save_native_geometry(&host, cx);
        }
        host.lease.store(false, Ordering::Release);
        if matches!(reason, Retirement::Close) && current_foreground_identity() == Some(host.native.identity)
            && let Some(parent) = self.parent_native(cx)
        {
            let _ = activate_native_window(parent);
        }
        cx.defer(move |app| { let _ = host.window.update(app, |_, window, _| window.remove_window()); });
    }
}

impl NativeHost {
    fn new(window: AnyWindowHandle, native: NativeWindow, geometry: Option<ShellGeometry>, cx: &mut Context<BindAction>) -> Self {
        let weak = cx.weak_entity();
        let lease = Arc::new(AtomicBool::new(true));
        let closed = cx.on_window_closed(move |app, id| {
            if id == window.window_id() {
                let _ = weak.update(app, |child, cx| {
                    if child.native.as_ref().is_some_and(|host| host.window.window_id() == id && host.native == native) {
                        child.native.take();
                        child.pending = None;
                        child.dismiss_parent(cx);
                        cx.notify();
                    }
                });
            }
        });
        Self { window, native, lease, geometry, _closed: closed }
    }
}

impl Transfer {
    fn prepare(child: &BindAction, focus: FieldFocus, window: &mut Window, cx: &mut App) -> Result<Self, String> {
        let label = copy_input(&child.label, "Binding name", window, cx);
        let action = copy_input(&child.action, action_placeholder(child.kind.read(cx).kind), window, cx);
        let execute_args = copy_input(&child.execute_args, "Arguments", window, cx);
        let picker = child.picker.prepare_for_window(window, cx);
        Ok(Self { label, action, execute_args, picker, focus })
    }

    fn apply(&self, child: &BindAction, cx: &mut App) -> Result<(), String> {
        let sources = [&child.label, &child.action, &child.execute_args, &child.picker.filter, &child.picker.args];
        let destinations = [&self.label, &self.action, &self.execute_args, &self.picker.filter, &self.picker.args];
        let pairs = sources.into_iter().zip(destinations).map(|(source, destination)| {
            let old = source.read(cx);
            let new = destination.read(cx);
            let receipt = old.preflight_transfer_to(new).map_err(host::input_error)?;
            let validated = old.validate_transfer_to(new, receipt).map_err(host::input_error)?;
            Ok::<_, String>((source, destination, validated))
        }).collect::<Result<Vec<_>, _>>()?;
        let mut applied = Vec::new();
        for (source, destination, receipt) in pairs {
            if let Err(error) = host::apply_pair(source, destination, receipt, cx) {
                for (source, destination) in applied.into_iter().rev() {
                    let old: &Entity<InputState> = destination;
                    let new: &Entity<InputState> = source;
                    let receipt = old.read(cx).preflight_transfer_to(new.read(cx)).map_err(host::input_error)?;
                    let receipt = old.read(cx).validate_transfer_to(new.read(cx), receipt).map_err(host::input_error)?;
                    host::apply_pair(old, new, receipt, cx)?;
                }
                return Err(error);
            }
            applied.push((source, destination));
        }
        Ok(())
    }
}
