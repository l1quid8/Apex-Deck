// Disposable daemons with actual request parsing, authenticated client binding,
// endpoint signing and durable checkpoints. The fixture substitutes UI admission.
mod paired_moves {
    use super::*;

    fn computer(name: &str, linux: bool) -> (Arc<Daemon>, TempDir, String) {
        let (mut daemon, data) = daemon();
        let owner = Arc::get_mut(&mut daemon).unwrap();
        owner.host_id = name.into();
        owner.linux_device_policy = Some(linux);
        assert!(owner.confinement.set(Ok(())).is_ok());
        std::fs::write(data.0.join("host-id"), name).unwrap();
        std::fs::write(
            data.0.join(crate::trust_host::FILE),
            r#"{"trusted":true,"epoch":"current"}"#,
        )
        .unwrap();
        crate::owner_transfer::enable_pairs(&daemon.host, &data.0, daemon.devices.clone()).unwrap();
        let input = json!({
            "name": "Agent", "folder": data.0.join("work"), "style": "",
            "profile": {
                "id": "p", "display_name": "Test provider",
                "backend": {"kind": "open_ai_compatible", "base_url": "http://127.0.0.1:9/v1", "model": "text"}
            }
        });
        let a = daemon
            .host
            .personal_create(serde_json::from_value(input).unwrap())
            .unwrap();
        (daemon, data, a.id)
    }

    async fn ask(client: &mut Client, dest: bool, request: Value) -> Value {
        let mut args = json!({"request":request});
        if dest {
            args["expectedHostId"] = json!("new");
        }
        client
            .send(json!({"id":1,"cmd":"personal_transfer","args":args}))
            .await;
        let frame = client.until_reply(1).await.pop().unwrap();
        assert!(frame.get("ok").is_some(), "{}", frame["err"]);
        frame["ok"].clone()
    }

    #[tokio::test]
    async fn local_to_paired_computer_and_linux_use_the_live_device_and_exact_endpoints() {
        for linux in [false, true] {
            let (source, _source_data, id) = computer("this", false);
            let (target, target_data, profile) = computer("new", linux);
            crate::remote::key(&target_data.0).unwrap();
            let desktop = iroh::SecretKey::generate().public().to_string();
            target.devices.add(&desktop, "Desktop", false).unwrap();
            let other = add(&target, 2);
            let mut local = connect_to(&source, Trust::Local);
            let (mut remote, _) = connect_device(&target, &desktop, 1 << 16);
            for client in [&mut local, &mut remote] {
                let hello = client.hello().await;
                let caps = hello["ok"]["capabilities"].as_array().unwrap();
                assert!(caps.contains(&json!("alfred_agent_location_v1")));
                assert!(caps.contains(&json!("alfred_return_receipt_v1")));
                assert!(!caps.contains(&json!("alfred_owner_transfer_v1")));
            }
            let mut token = connect_to(&source, Trust::Token);
            token
                .send(json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret"}}))
                .await;
            let welcome = token.next().await.unwrap();
            let caps = welcome["ok"]["capabilities"].as_array().unwrap();
            assert!(!caps.contains(&json!("alfred_agent_location_v1")));
            assert!(!caps.contains(&json!("alfred_return_receipt_v1")));
            token.send(json!({"id":1,"cmd":"personal_transfer","args":{"request":{"step":"locations"}}})).await;
            assert!(token.until_reply(1).await.last().unwrap()["err"].is_string());

            let from = ask(&mut local, false, json!({"step":"locations"})).await;
            let to = ask(&mut remote, true, json!({"step":"locations"})).await;
            assert_eq!(to["clientEndpointId"], desktop);
            let route = json!({
                "sourceHostId": "this", "sourceEndpointId": from["endpointId"], "sourceAssistantId": id,
                "destinationHostId": "new", "destinationEndpointId": to["endpointId"],
                "clientEndpointId": desktop, "profileAssistantId": profile
            });
            let inspect = json!({"step":"inspectRoute","route":route});
            let (mut unbound, _) = connect_device(&target, &other, 1 << 16);
            unbound.hello().await;
            unbound
                .send(json!({
                    "id": 1, "cmd": "personal_transfer",
                    "args": {"expectedHostId": "new", "endpoint": desktop, "request": inspect}
                }))
                .await;
            assert!(unbound.until_reply(1).await.last().unwrap()["err"].is_string());
            let src = ask(&mut local, false, inspect.clone()).await;
            let dst = ask(&mut remote, true, inspect.clone()).await;
            let offer = ask(&mut local, false, json!({
                "step": "offer", "approval": src["approval"], "ready": dst["ready"], "confirmCopy": true
            })).await;
            // On this single-thread runtime run() queues the operation until
            // we yield. A replacement grant for the same key must not authorize
            // the queued request, even if the frame supplies its new revision.
            let admitted = target.devices.revision(&desktop);
            let intent = json!({
                "cmd": "personal_transfer",
                "args": {"expectedHostId":"new","revision":admitted + 2,
                    "endpoint":{"id":desktop,"revision":admitted + 2},
                    "request":{"step":"stage","approval":dst["approval"],"offer":offer["proof"]}}
            });
            let (send, mut replies) = mpsc::unbounded_channel();
            run(
                target.clone(),
                12,
                Command::from_json(intent.clone()).unwrap(),
                CommandContext::from_frame(&intent),
                send,
                apex_host::Caller::in_process(apex_host::GeneratedUiCapability::Unsupported),
                Some((desktop.clone(), admitted, "queued".into(), intent)),
                false,
            );
            target.devices.revoke(&desktop).unwrap();
            target.devices.add(&desktop, "Restored", true).unwrap();
            let failure = replies.recv().await.unwrap().result.unwrap_err();
            assert!(failure.contains("Pairing changed"), "{failure}");
            drop(remote);
            let (mut remote, _) = connect_device(&target, &desktop, 1 << 16);
            remote.hello().await;
            assert_eq!(
                ask(&mut remote, true, inspect.clone()).await["approval"],
                dst["approval"]
            );
            let staged = ask(
                &mut remote,
                true,
                json!({"step":"stage","approval":dst["approval"],"offer":offer["proof"]}),
            )
            .await;
            let frozen = ask(
                &mut local,
                false,
                json!({
                    "step": "freeze", "approval": offer["approval"], "staged": staged["proof"],
                    "confirmReadOnly": true
                }),
            )
            .await;
            assert!(source.host.personal_get(&id).unwrap().archived_at.is_some());
            assert!(target
                .host
                .personal_get(staged["targetId"].as_str().unwrap())
                .is_err());
            drop(remote);
            let (mut resumed, _) = connect_device(&target, &desktop, 1 << 16);
            resumed.hello().await;
            let state = ask(&mut resumed, true, inspect).await;
            assert_eq!(state["approval"], staged["approval"]);
            let active = ask(
                &mut resumed,
                true,
                json!({
                    "step": "activate", "approval": state["approval"], "frozen": frozen["proof"],
                    "confirmNewAccess": true, "confirmProvider": true
                }),
            )
            .await;
            assert_eq!(active["approval"]["phase"], "active");
            drop(resumed);
            let pending = ask(&mut local, false, json!({"step":"locations"})).await;
            assert_eq!(pending["pending"][0]["needsReceipt"], true);
            let (mut reconnected, _) = connect_device(&target, &desktop, 1 << 16);
            reconnected.hello().await;
            let receipt = ask(
                &mut reconnected,
                true,
                json!({
                    "step":"activationReceipt", "approval":frozen["approval"]
                }),
            )
            .await;
            assert_eq!(receipt["body"], active["proof"]["body"]);
            let compact = ask(
                &mut local,
                false,
                json!({
                    "step":"acknowledgeActivation", "approval":frozen["approval"], "active":receipt
                }),
            )
            .await;
            let pending = ask(&mut local, false, json!({"step":"locations"})).await;
            assert!(pending["pending"][0].get("needsReceipt").is_none());
            assert_eq!(compact["approval"]["phase"], "frozen");
            assert!(compact["proof"].is_null());
            let old = target.devices.revision(&desktop);
            // A restored registry can diverge from this daemon's memory.
            let stale = crate::devices::Devices::open(&target_data.0);
            target.devices.revoke(&desktop).unwrap();
            assert!(stale
                .commit_move(&desktop, old, &mut || panic!("stale grant saved"))
                .is_err());
            target.devices.add(&desktop, "Repaired", true).unwrap();
            assert!(target
                .devices
                .commit_move(&desktop, old, &mut || panic!("stale move saved"))
                .is_err());
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn recovery_grant_expires_on_repair_and_only_authorizes_one_desktop() {
        let (host, data, id) = computer("new", true);
        crate::remote::key(&data.0).unwrap();
        let desktop = iroh::SecretKey::generate().public().to_string();
        host.devices.add(&desktop, "Desktop", false).unwrap();
        let (mut client, _) = connect_device(&host, &desktop, 1 << 16);
        client.hello().await;
        let locations = json!({"step":"locations"});
        let before = ask(&mut client, true, locations.clone()).await;
        let recover = |grant: &Value| {
            host.host.recover_agent_owner(|| {
                serde_json::from_value(grant.clone()).map_err(|_| "invalid fixture".to_string())
            })
        };
        assert_eq!(before["movable"], json!([]));
        assert_eq!(before["recovery"][0]["assistantId"], id);
        host.devices.revoke(&desktop).unwrap();
        host.devices.add(&desktop, "New pairing", true).unwrap();
        assert!(recover(&before["recovery"][0]).is_err());
        let (mut current, _) = connect_device(&host, &desktop, 1 << 16);
        current.hello().await;
        let fresh = ask(&mut current, true, locations.clone()).await;
        recover(&fresh["recovery"][0]).unwrap();
        assert_eq!(
            ask(&mut current, true, locations.clone()).await["movable"],
            json!([id])
        );
        let other = add(&host, 2);
        let (mut unbound, _) = connect_device(&host, &other, 1 << 16);
        unbound.hello().await;
        let denied = ask(&mut unbound, true, locations).await;
        assert_eq!(denied["movable"], json!([]));
        assert_eq!(denied["recovery"], json!([]));
    }
}
