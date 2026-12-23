//! Debug-only, one session per process. No service socket, settings writes,
//! stored profiles, qualification or cloud voice. Offline unless both the launcher
//! and the consent message select the subscription-backed fixture planner.
use super::decision::*;
use super::{read, reserve_helper, run, BufReader, Opening, Preview, UnixStream};
use apex_core::computer_live::Element;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::sync::watch;
use tokio::time::timeout;

pub async fn serve_practice(app: UnixStream, helper: UnixStream, planner: bool) {
    let mut app = BufReader::new(app);
    let mut helper = BufReader::new(helper);
    let Ok(Some(request)) = timeout(Duration::from_secs(2), read::<Opening>(&mut app)).await else {
        return;
    };
    if !request.shape_ok() || request.op != "reserve" {
        return;
    }
    let Some(mut session) = Preview::new() else {
        return;
    };
    let reserve = reserve_helper(&mut helper, &session.session);
    let held = tokio::select! {
        biased;
        _ = app.fill_buf() => return,
        result = timeout(Duration::from_secs(8), reserve) => result,
    };
    if !matches!(held, Ok(Some(true))) {
        return;
    }
    session.deps = practice_deps(planner);
    run(app, helper, session).await;
}

fn practice_deps(planner: bool) -> Deps {
    let profile = if planner {
        "practice-codex"
    } else {
        "practice"
    };
    Deps {
        general: planner,
        decider: if planner {
            Arc::new(FixturePlanner)
        } else {
            Arc::new(Practice::default())
        },
        caps: Arc::new(|| Capabilities {
            decide: true,
            supervised: true,
            ..Default::default()
        }),
        profile: Arc::new(move |id| {
            if id != Some(profile) {
                return None;
            }
            let config = if planner {
                DecisionConfig {
                    base_url: "subscription://codex".into(),
                    route: Route::Subscription,
                    model: "gpt-6.1-terra".into(),
                    key_name: None,
                }
            } else {
                DecisionConfig {
                    base_url: String::new(),
                    route: Route::ChatCompletions,
                    model: "practice".into(),
                    key_name: None,
                }
            };
            Some((config, Level::Supervised, false))
        }),
        ..Deps::inert()
    }
}

// The helper independently pins the target to its own child and refuses desktop
// and navigation calls. Keep the provider boundary text-only even on a bad reply.
struct FixturePlanner;

impl Decider for FixturePlanner {
    fn decide<'a>(
        &'a self,
        config: &'a DecisionConfig,
        request: DecisionRequest,
        cancel: watch::Receiver<bool>,
    ) -> BoxFut<'a, Result<Decision, DecisionError>> {
        Box::pin(async move {
            if !fixture_view(&request) {
                return Err(DecisionError::Transport);
            }
            let result =
                adapter_decide_with_path(config, request, cancel, std::env::var("PATH").ok())
                    .await?;
            if !std::iter::once(&result.proposal)
                .chain(&result.more)
                .all(|p| fixture_step(&p.verb))
            {
                return Err(DecisionError::Proposal(ProposalError::BadValue));
            }
            Ok(result)
        })
    }
}

fn fixture_view(request: &DecisionRequest) -> bool {
    !request.allow_image
        && request.observation.image.is_none()
        && request.desktop_image.is_none()
        && request.desktop.is_none()
        && request.observation.withheld.is_none()
        && request.observation.window_title == "Driver Dev Practice"
}

fn fixture_step(verb: &Verb) -> bool {
    matches!(
        verb,
        Verb::Click { .. }
            | Verb::Scroll { .. }
            | Verb::ReplaceField { .. }
            | Verb::TypeWords {
                target: Some(_),
                ..
            }
            | Verb::TypeText {
                target: Some(_),
                ..
            }
            | Verb::Wait { .. }
            | Verb::Ask { .. }
            | Verb::AskPerson { .. }
            | Verb::NotFound { .. }
            | Verb::Finish { .. }
            | Verb::Stop { .. }
    )
}

// Only the practice planner knows the fixture vocabulary. A repaint alone
// doesn't prove a row was selected, and a one-digit Apply count change can
// be too small for the visual threshold. Check the next AX observation.
#[derive(Default)]
struct Practice {
    pending: Mutex<Option<(u64, u64, Expected)>>,
}

enum Expected {
    Selected(String),
    Applied(u32),
    Scrolled,
}

fn status(elements: &[Element]) -> Option<&str> {
    let mut labels = elements
        .iter()
        .filter(|e| e.role == "AXStaticText" && e.label == "Status");
    let value = labels.next()?.value.as_deref()?;
    labels.next().is_none().then_some(value)
}

fn count(elements: &[Element]) -> Option<u32> {
    let last = status(elements)?.rsplit('·').next()?.trim();
    last.strip_prefix("Applied ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

impl Expected {
    fn for_plan(verb: &Verb, elements: &[Element]) -> Option<Self> {
        match verb {
            Verb::Click { target } => {
                let label = &elements.iter().find(|e| &e.element_ref == target)?.label;
                match label.as_str() {
                    "Blue adapter" | "Blue cable" => Some(Self::Selected(label.clone())),
                    "Apply" => Some(Self::Applied(count(elements)?.checked_add(1)?)),
                    _ => None,
                }
            }
            Verb::Scroll { .. } => Some(Self::Scrolled),
            _ => None,
        }
    }

    fn seen(&self, elements: &[Element], receipt: &Receipt) -> bool {
        if receipt.effects != 1
            || !matches!(
                receipt.status,
                ReceiptStatus::Verified
                    | ReceiptStatus::NoVisibleChange
                    | ReceiptStatus::NotChecked
            )
        {
            return false;
        }
        match self {
            Self::Selected(name) => {
                status(elements)
                    .and_then(|s| s.split_once('·'))
                    .is_some_and(|(row, _)| row.trim() == name)
                    && elements
                        .iter()
                        .any(|e| e.role == "AXTextField" && e.label == "Note" && e.enabled)
            }
            Self::Applied(expected) => count(elements) == Some(*expected),
            Self::Scrolled => receipt.status == ReceiptStatus::Verified,
        }
    }
}

impl Decider for Practice {
    fn decide<'a>(
        &'a self,
        _: &'a DecisionConfig,
        request: DecisionRequest,
        _: watch::Receiver<bool>,
    ) -> BoxFut<'a, Result<Decision, DecisionError>> {
        Box::pin(async move {
            let elements = &request.observation.elements;
            let mut pending = self.pending.lock().unwrap();
            let verb = if let Some(receipt) = request.last_receipt {
                let seen = pending.take().is_some_and(|(rev, view, expected)| {
                    rev == request.intent_revision
                        && view == receipt.view
                        && request.observation.view > view
                        && expected.seen(elements, &receipt)
                });
                // Never retry a side effect, including when evidence is missing.
                if seen {
                    Verb::Finish { refs: vec![] }
                } else {
                    Verb::Stop {
                        reason: StopReason::Other,
                    }
                }
            } else {
                let verb = plan(&request.goal, elements);
                *pending = Expected::for_plan(&verb, elements)
                    .map(|expected| (request.intent_revision, request.observation.view, expected));
                verb
            };
            Ok(Decision {
                proposal: Proposal {
                    view: request.observation.view,
                    verb,
                    note: None,
                },
                more: Vec::new(),
                usage: Default::default(),
            })
        })
    }
}

// Keep the vocabulary deliberately small. The normal goal parser has already
// replaced the literal with v1 and the coordinator still validates the field.
fn plan(text: &str, elements: &[Element]) -> Verb {
    let ask = |reason| Verb::Ask {
        reason,
        candidates: vec![],
    };
    let goal = text.trim().trim_end_matches('.').to_ascii_lowercase();
    let (name, role) = match goal.as_str() {
        "select blue cable" | "click blue cable" => ("Blue cable", "AXStaticText"),
        "select blue adapter" | "click blue adapter" => ("Blue adapter", "AXStaticText"),
        "click apply" | "click apply once" => ("Apply", "AXButton"),
        "adjust warmth" | "a little warmer" => ("Warmth", "AXSlider"),
        "adjust size" => ("Size", "AXTextField"),
        "scroll items down" | "scroll items up" => ("Items", "AXScrollArea"),
        "type v1 into note"
        | "type v1 into the note"
        | "type v1 into note without submitting"
        | "type v1 into the note without submitting" => ("Note", "AXTextField"),
        "click archive" => {
            return Verb::Stop {
                reason: StopReason::GoalImpossible,
            }
        }
        _ => return ask(AskReason::TargetMissing),
    };
    let mut matches = elements
        .iter()
        .filter(|e| e.role == role && e.label == name);
    let Some(element) = matches.next() else {
        return ask(AskReason::TargetMissing);
    };
    if matches.next().is_some() {
        return ask(AskReason::AmbiguousTarget);
    }
    if !element.enabled {
        return Verb::Stop {
            reason: StopReason::GoalImpossible,
        };
    }
    let target = element.element_ref.clone();
    match name {
        "Note" => Verb::ReplaceField {
            target,
            value: "v1".into(),
        },
        "Items" => Verb::Scroll {
            target,
            direction: if goal.ends_with("up") {
                Direction::Up
            } else {
                Direction::Down
            },
            steps: 3,
        },
        "Warmth" | "Size" => Verb::Inspect {
            target: Target::Ref(target),
        },
        _ => Verb::Click { target },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_text_of_an_available_practice_view_can_reach_the_model() {
        let mut request = DecisionRequest {
            goal: "select a row".into(),
            intent_revision: 1,
            last_receipt: None,
            allow_image: false,
            desktop: None,
            desktop_image: None,
            planned: Some(vec![]),
            observation: Observation {
                app: "Practice".into(),
                window_title: "Driver Dev Practice".into(),
                view: 1,
                scene: 1,
                image_size: [100, 100],
                elements: vec![],
                image: None,
                withheld: None,
            },
        };
        assert!(fixture_view(&request));
        request.desktop = Some(serde_json::json!({"windows": []}));
        assert!(!fixture_view(&request));
        request.desktop = None;
        request.desktop_image = Some(("image/jpeg".into(), "AA==".into()));
        assert!(!fixture_view(&request));
        request.desktop_image = None;
        request.allow_image = true;
        assert!(!fixture_view(&request));
        request.allow_image = false;
        request.observation.image = Some(apex_core::computer_live::ObservationImage {
            format: "jpeg".into(),
            base64: "AA==".into(),
        });
        assert!(!fixture_view(&request));
        request.observation.image = None;
        request.observation.withheld = Some(Withheld::Occluded);
        assert!(!fixture_view(&request));
        request.observation.withheld = None;
        request.observation.window_title = "Unrelated window".into();
        assert!(!fixture_view(&request));
    }

    #[test]
    fn planner_requires_explicit_matching_consent_and_never_grants_autopilot_or_images() {
        let offline = practice_deps(false);
        assert!(!offline.general);
        assert!((offline.profile)(Some("practice-codex")).is_none());
        let planner = practice_deps(true);
        assert!(planner.general && !(planner.caps)().autopilot);
        assert!((planner.profile)(Some("practice")).is_none());
        assert!((planner.profile)(None).is_none());
        let (config, level, vision) = (planner.profile)(Some("practice-codex")).unwrap();
        assert!(config.route == Route::Subscription && config.key_name.is_none());
        assert!(level == Level::Supervised && !vision);
        assert!(fixture_step(&Verb::Click {
            target: "e1".into()
        }));
        for v in [
            Verb::ClickAt { at: [1, 2] },
            Verb::TypeText {
                target: None,
                value: "v1".into(),
            },
            Verb::PressKey {
                keys: "return".into(),
            },
            Verb::OpenApp {
                name: "Finder".into(),
            },
            Verb::SwitchWindow {
                window: "w1".into(),
            },
        ] {
            assert!(!fixture_step(&v));
        }
    }

    #[test]
    fn repaint_is_not_a_selection_and_a_small_counter_change_is_visible_in_ax() {
        let mut elements = vec![
            Element {
                element_ref: "e1".into(),
                label: "Status".into(),
                role: "AXStaticText".into(),
                enabled: true,
                frame: [0; 4],
                value: Some("Blue adapter  ·  0 characters  ·  Applied 2 times".into()),
                actions: vec![],
            },
            Element {
                element_ref: "e2".into(),
                label: "Note".into(),
                role: "AXTextField".into(),
                enabled: true,
                frame: [0; 4],
                value: None,
                actions: vec![],
            },
            Element {
                element_ref: "e3".into(),
                label: "Apply".into(),
                role: "AXButton".into(),
                enabled: true,
                frame: [0; 4],
                value: None,
                actions: vec![],
            },
        ];
        let mut receipt = Receipt {
            action_id: "id".into(),
            view: 1,
            status: ReceiptStatus::Verified,
            effects: 1,
            detail: "changed".into(),
            next_view: None,
        };
        let row = Expected::Selected("Blue cable".into());
        let apply = Expected::for_plan(&plan("click Apply", &elements), &elements).unwrap();
        assert!(!row.seen(&elements, &receipt));
        assert!(!apply.seen(&elements, &receipt));
        elements[0].value = Some("Blue cable  ·  0 characters  ·  Applied 3 times".into());
        assert!(row.seen(&elements, &receipt));
        elements[1].enabled = false;
        assert!(!row.seen(&elements, &receipt));
        receipt.status = ReceiptStatus::NoVisibleChange;
        assert!(apply.seen(&elements, &receipt));
        assert!(!Expected::Scrolled.seen(&elements, &receipt));
        receipt.status = ReceiptStatus::Refused;
        assert!(!apply.seen(&elements, &receipt));
        receipt.status = ReceiptStatus::Verified;
        elements[0].value = None;
        assert!(!apply.seen(&elements, &receipt));
    }

    #[tokio::test]
    async fn owner_loss_cancels_a_stalled_practice_reservation() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut client, server) = UnixStream::pair().unwrap();
        let (helper, mut peer) = UnixStream::pair().unwrap();
        let task = tokio::spawn(serve_practice(server, helper, false));
        client
            .write_all(b"{\"version\":1,\"op\":\"reserve\"}\n")
            .await
            .unwrap();
        let mut buf = [0; 1024];
        assert!(
            timeout(Duration::from_secs(2), peer.read(&mut buf))
                .await
                .unwrap()
                .unwrap()
                > 0
        );
        drop(client);
        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(peer.read(&mut buf).await.unwrap(), 0);
    }

    #[test]
    fn practice_is_exact_and_only_proposes_one_effect() {
        let mut e = Element {
            element_ref: "e1".into(),
            label: "Blue cable".into(),
            role: "AXStaticText".into(),
            enabled: true,
            frame: [0; 4],
            value: None,
            actions: vec![],
        };
        let one = std::slice::from_ref(&e);
        assert!(matches!(plan("select Blue cable", one), Verb::Click { .. }));
        for goal in [
            "select Red cable",
            "select Blue cable then click Apply",
            "click Archive",
        ] {
            assert!(matches!(
                plan(goal, one),
                Verb::Ask { .. } | Verb::Stop { .. }
            ));
        }
        assert!(matches!(
            plan("select Blue cable", &[e.clone(), e.clone()]),
            Verb::Ask {
                reason: AskReason::AmbiguousTarget,
                ..
            }
        ));
        e.label = "Note".into();
        e.role = "AXTextField".into();
        e.enabled = false;
        assert!(matches!(
            plan("Type v1 into Note", &[e.clone()]),
            Verb::Stop { .. }
        ));
        e.enabled = true;
        assert!(
            matches!(plan("Type v1 into Note without submitting", &[e]), Verb::ReplaceField { value, .. } if value == "v1")
        );
    }
}
