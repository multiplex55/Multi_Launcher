use super::*;
use multi_launcher::mkmacro::{
    MkCompareOp, MkCondition, MkCoordinateTarget, MkImageSearchCondition, MkOcrSearchCondition,
    MkPoint, MkWindowMatcher,
};

struct Host {
    manager: Entity<Manager>,
    pane: Option<Entity<Pane>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.pane.clone())
    }
}

fn conditions() -> Vec<MkCondition> {
    let variable = MkCondition::Variable {
        name: "value".into(), op: MkCompareOp::Eq, value: MkValue::String("sample".into()),
    };
    let rectangle = multi_launcher::mkmacro::SearchRegion::Rectangle {
        rect: multi_launcher::mkmacro::ScreenRect::new(0, 0, 10, 10),
    };
    vec![
        variable.clone(),
        MkCondition::WindowExists { matcher: MkWindowMatcher { title: Some("Sample".into()), ..Default::default() } },
        MkCondition::WindowActive { matcher: MkWindowMatcher { title: Some("Sample".into()), ..Default::default() } },
        MkCondition::ImageSearch { search: MkImageSearchCondition { region: rectangle.clone(), ..image_condition() }, found: true },
        MkCondition::PreviousImageResult { image: None, found: false },
        MkCondition::OcrTextSearch { search: MkOcrSearchCondition {
            search: multi_launcher::mkmacro::MkOcrSearchSpec { text: "sample".into(), region: rectangle, ..Default::default() },
        }, found: true },
        MkCondition::PixelResult { target: MkCoordinateTarget::Screen { point: MkPoint::default() }, color: "#000000".into(), tolerance: 0 },
        MkCondition::All { conditions: vec![variable.clone(), MkCondition::Any { conditions: vec![
            variable.clone(), MkCondition::Not { condition: Box::new(variable.clone()) },
        ] }] },
        MkCondition::Any { conditions: vec![variable.clone(), MkCondition::Not { condition: Box::new(variable.clone()) }] },
        MkCondition::Not { condition: Box::new(variable) },
    ]
}

fn image_condition() -> MkImageSearchCondition {
    MkImageSearchCondition {
        image: Default::default(), region: Default::default(), tolerance: 0,
        alpha: Default::default(), return_point: Default::default(),
    }
}

fn synthetic_region(action: &mut MkAction) {
    use multi_launcher::mkmacro::{ScreenRect, SearchRegion};
    let rect = SearchRegion::Rectangle { rect: ScreenRect::new(0, 0, 10, 10) };
    match action {
        MkAction::CaptureScreenshot(payload) => payload.region = rect,
        MkAction::WaitForVisualChange(payload) => payload.region = rect,
        MkAction::OcrFindText(payload) => payload.search.region = rect,
        MkAction::OcrClickText(payload) => payload.search.region = rect,
        MkAction::OcrReadText(payload) => payload.region = rect,
        MkAction::FindPixel(payload) => payload.region = rect,
        _ => (),
    }
}

#[::core::prelude::v1::test]
fn mounted_action_catalog_and_condition_editors_cancel_without_mutating_the_draft() {
    let directory = tempfile::tempdir().unwrap();
    let mut document = MkMacroDocument::default();
    let id = add_macro(&mut document).unwrap();
    let mut app = gpui_test::TestAppContext::single();
    app.update(gpui_kit::init);
    app.update(|cx| crate::gpui_frontend::appearance::apply_saved_theme(
        &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
    ));
    let (host, visual) = app.add_window_view(|window, cx| Host {
        manager: cx.new(|cx| Manager::new(
            WeakEntity::new_invalid(), playback::Lifetime::default(), Arc::new(RestartAdmission::default()), None,
            properties_presentation::Presentation::load(directory.path().join("settings.json").display().to_string()),
            window, cx,
        )),
        pane: None,
    });
    let mut actions: Vec<_> = action_draft::Kind::ALL.into_iter()
        .filter(|kind| !matches!(kind, action_draft::Kind::ImageFind | action_draft::Kind::ImageClick))
        .map(|kind| kind.default_action()).collect();
    for action in &mut actions { synthetic_region(action); }
    for condition in conditions() {
        actions.extend([
            MkAction::If(condition.clone()),
            MkAction::WhileStart { condition: condition.clone() },
            MkAction::WaitUntil { condition, wait: Default::default() },
        ]);
    }
    for action in actions {
        let pane = visual.update(|window, cx| {
            let manager = host.read(cx).manager.clone();
            let pane = manager.update(cx, |manager, cx| {
                manager.draft.replace(document.clone());
                manager.selected = Some(id);
                // Restoring the empty fixture also retires the previous applied row.
                manager.step_selection.clear();
                manager.step_selection_epoch = Arc::new(());
                manager.begin_action_payload(None, action.clone(), step_fields::Common { repeat: 1, delay: 0 },
                    Default::default(), None, None, window, cx);
                manager.action_editor.clone().expect("catalog action must create an editor")
            });
            host.update(cx, |host, cx| { host.pane = Some(pane.clone()); cx.notify(); });
            pane
        });
        visual.run_until_parked();
        if matches!(&action, MkAction::CallMacro(_)) {
            visual.update(|window, cx| {
                pane.update(cx, |pane, cx| {
                    pane.focus_trigger(window, cx);
                    assert!(pane.filter.as_ref().unwrap().focus_handle(cx).is_focused(window));
                });
            });
        }
        if matches!(&action, MkAction::Delay(_)) {
            visual.update(|window, cx| {
                pane.update(cx, |pane, cx| {
                    let editor = pane.editor.as_ref().unwrap();
                    let label = editor.fields[editor.payload_field_count].clone();
                    label.update(cx, |label, cx| label.set_value("Edited label", window, cx));
                    pane.apply(None, window, cx);
                });
            });
            visual.run_until_parked();
            visual.update(|_, cx| {
                let manager = host.read(cx).manager.clone();
                let manager = manager.read(cx);
                assert!(manager.action_editor.is_none());
                let steps = &manager.selected().unwrap().steps;
                assert_eq!(steps.len(), 1);
                assert_eq!(manager.step_selection.ids.len(), 1);
                assert!(manager.step_selection.ids.contains(&steps[0].id));
                assert_eq!(steps[0].metadata.label, "Edited label");
                assert!(matches!(steps[0].action, MkAction::Delay(_)));
            });
            continue;
        }
        visual.update(|window, cx| {
            pane.update(cx, |pane, cx| pane.deliver(Action::Close, window, cx));
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            let manager = host.read(cx).manager.clone();
            assert!(manager.read(cx).action_editor.is_none(), "cancel failed for {action:?}");
            assert_eq!(&*manager.read(cx).draft, &document, "cancel changed the draft for {action:?}");
            host.update(cx, |host, cx| { host.pane = None; cx.notify(); });
        });
    }
}
