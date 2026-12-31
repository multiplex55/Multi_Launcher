use super::*;
use multi_launcher::mkmacro::{MkCondition, MkImageSearchCondition, MKMACROS_FILE};

struct Host {
    manager: Entity<Manager>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[::core::prelude::v1::test]
fn image_editors_initialize_after_manager_update_and_again_on_new_mount() {
    let directory = tempfile::tempdir().unwrap();
    let mut document = MkMacroDocument::default();
    let id = add_macro(&mut document).unwrap();
    std::fs::write(
        directory.path().join(MKMACROS_FILE),
        serde_json::to_vec(&document).unwrap(),
    ).unwrap();
    let lifetime = playback::Lifetime::default();
    let store = lifetime.source.open(directory.path().to_owned()).unwrap();
    let mut app = gpui_test::TestAppContext::single();
    app.update(gpui_kit::init);
    let (host, visual) = app.add_window_view(|window, cx| {
        let manager = cx.new(|cx| Manager::new(
            WeakEntity::new_invalid(), lifetime, Arc::new(RestartAdmission::default()), None,
            properties_presentation::Presentation::load(directory.path().join("settings.json").display().to_string()),
            window, cx,
        ));
        Host { manager }
    });
    let condition = MkCondition::All { conditions: vec![MkCondition::ImageSearch {
        search: MkImageSearchCondition {
            image: Default::default(), region: Default::default(), tolerance: 0,
            alpha: Default::default(), return_point: Default::default(),
        }, found: true,
    }, MkCondition::PreviousImageResult { image: None, found: true }] };
    let mut actions = [
        action_draft::Kind::ImageFind.default_action(),
        action_draft::Kind::ImageClick.default_action(),
        MkAction::If(condition.clone()),
        MkAction::WhileStart { condition: condition.clone() },
        MkAction::WaitUntil { condition, wait: Default::default() },
    ];
    for action in &mut actions {
        if let MkAction::ImageFind(payload) | MkAction::ImageClick(payload) = action {
            payload.region = multi_launcher::mkmacro::SearchRegion::Rectangle {
                rect: multi_launcher::mkmacro::ScreenRect { x: 0, y: 0, width: 10, height: 10 },
            };
        }
    }
    for action in actions {
        for step in [None, Some(1)] {
            let (pane, generation) = visual.update(|window, cx| {
                let manager = host.read(cx).manager.clone();
                manager.update(cx, |manager, cx| {
                    manager.store = Some(store.clone());
                    let mut draft = document.clone();
                    if let Some(id) = step {
                        draft.macros[0].steps.push(MkStep {
                            id, action: action.clone(), enabled: true, repeat: 1,
                            delay_after_ms: 0, breakpoint: false, metadata: Default::default(),
                            on_error: Default::default(),
                        });
                    }
                    manager.draft.replace(draft);
                    manager.selected = Some(id);
                    manager.begin_action_payload(
                        step, action.clone(), step_fields::Common { repeat: 1, delay: 0 },
                        Default::default(), None, None, window, cx,
                    );
                    let pane = manager.action_editor.clone().unwrap();
                    (pane.clone(), pane.read(cx).image_refresh.clone())
                })
            });
            visual.run_until_parked();
            let generation = visual.update(|window, cx| {
                assert!(!Rc::ptr_eq(&generation, &pane.read(cx).image_refresh));
                pane.update(cx, |pane, cx| {
                    pane.replace_mount(window.window_handle(), None);
                    pane.defer_image_initialization(window, cx);
                    pane.image_refresh.clone()
                })
            });
            visual.run_until_parked();
            visual.update(|_, cx| assert!(!Rc::ptr_eq(&generation, &pane.read(cx).image_refresh)));
        }
    }
}
