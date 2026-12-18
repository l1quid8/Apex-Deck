//! Debug-only, one session per process. No service socket, settings writes,
//! stored profiles, provider credentials, qualification or cloud voice.
use super::decision::*;
use super::{read, reserve_helper, run, BufReader, Opening, Preview, UnixStream};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::sync::watch;
use tokio::time::timeout;

pub async fn serve_practice(app: UnixStream, helper: UnixStream) {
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
    session.deps = Deps {
        decider: Arc::new(Practice),
        caps: Arc::new(|| Capabilities {
            decide: true,
            supervised: true,
            ..Default::default()
        }),
        profile: Arc::new(|id| {
            (id == Some("practice")).then(|| {
                (
                    DecisionConfig {
                        base_url: String::new(),
                        route: Route::ChatCompletions,
                        model: "practice".into(),
                        key_name: None,
                    },
                    Level::Supervised,
                )
            })
        }),
        ..Deps::inert()
    };
    run(app, helper, session).await;
}

struct Practice;
impl Decider for Practice {
    fn decide<'a>(
        &'a self,
        _: &'a DecisionConfig,
        request: DecisionRequest,
        _: watch::Receiver<bool>,
    ) -> BoxFut<'a, Result<Decision, DecisionError>> {
        Box::pin(async move {
            let verb = if request.last_receipt.is_some() {
                Verb::Finish { refs: vec![] }
            } else {
                plan(&request.goal, &request.observation.elements)
            };
            Ok(Decision {
                proposal: Proposal {
                    view: request.observation.view,
                    verb,
                    note: None,
                },
                usage: Default::default(),
            })
        })
    }
}

// Keep the vocabulary deliberately small. The normal goal parser has already
// replaced the literal with v1 and the coordinator still validates the field.
fn plan(text: &str, elements: &[apex_core::computer_live::Element]) -> Verb {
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
    use apex_core::computer_live::Element;
    #[tokio::test]
    async fn owner_loss_cancels_a_stalled_practice_reservation() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut client, server) = UnixStream::pair().unwrap();
        let (helper, mut peer) = UnixStream::pair().unwrap();
        let task = tokio::spawn(serve_practice(server, helper));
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
