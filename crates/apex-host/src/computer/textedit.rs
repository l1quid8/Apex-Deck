use super::*;
use crate::SessionCancel;

#[derive(schemars::JsonSchema, Debug, Clone, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredSelectionRequest")]
pub enum Request {
    Check,
    Review { scope: Scope },
}

#[derive(schemars::JsonSchema, Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredSelectionScope")]
pub struct Scope {
    owner_id: String,
    owner_name: String,
    assistant_name: String,
    assistant_id: String,
    host_endpoint_id: String,
    host_id: String,
    grant_id: String,
    task_id: String,
    attempt_id: String,
    action_id: String,
    lease_ms: u64,
}

pub(crate) fn valid_excerpt(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 512
        && !text.chars().any(|c| {
            c != '\n'
                && (apex_core::is_control_or_format(c) || matches!(c, '\u{2028}' | '\u{2029}'))
        })
}

const STOPPED: &str = "TextEdit sharing ended.";

#[cfg(any(target_os = "macos", test))]
impl Scope {
    fn valid(&self, local: &str) -> bool {
        let id = |v: &str| {
            !v.is_empty()
                && v.len() <= 128
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        };
        let hex = |v: &str| {
            v.len() == 64
                && v.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        };
        let label = |v: &str| v.len() <= 160 && !v.contains('\n') && valid_excerpt(v);
        local == self.host_id
            && self.owner_id != local
            && id(&self.owner_id)
            && label(&self.owner_name)
            && label(&self.assistant_name)
            && id(&self.assistant_id)
            && hex(&self.host_endpoint_id)
            && id(&self.host_id)
            && id(&self.grant_id)
            && id(&self.task_id)
            && id(&self.attempt_id)
            && self
                .attempt_id
                .starts_with(&format!("{}-op-", self.task_id))
            && self
                .action_id
                .split_once(":sha256:")
                .is_some_and(|(id, hash)| id == self.task_id && hex(hash))
            && (1..=30_000).contains(&self.lease_ms)
    }

    fn approved(self, answer: Value) -> Result<Value, String> {
        let text = answer["text"]
            .as_str()
            .filter(|s| valid_excerpt(s))
            .ok_or(STOPPED)?;
        if answer["scope"] != json!(self) || answer["confirmed"] != true {
            return Err(STOPPED.into());
        }
        Ok(json!({"text":text}))
    }
}

impl Host {
    #[cfg(target_os = "macos")]
    pub(crate) async fn alfred_selection(
        &self,
        request: Request,
        cancel: Arc<SessionCancel>,
    ) -> Result<Value, String> {
        let duration = match &request {
            Request::Check => Duration::from_secs(6),
            Request::Review { scope } if scope.valid(&self.local_host_id()?) => {
                Duration::from_millis(scope.lease_ms)
            }
            _ => return Err(STOPPED.into()),
        };
        let deadline = tokio::time::Instant::now() + duration;
        tokio::select! {
            biased;
            _ = cancel.cancelled()=>Err(STOPPED.into()),
            _ = tokio::time::sleep_until(deadline)=>Err(STOPPED.into()),
            result = self.computer.review_selection(request,deadline)=>result,
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) async fn alfred_selection(
        &self,
        _: Request,
        _: Arc<SessionCancel>,
    ) -> Result<Value, String> {
        Err(STOPPED.into())
    }
}

#[cfg(target_os = "macos")]
impl Computer {
    async fn review_selection(
        self: &Arc<Self>,
        request: Request,
        deadline: tokio::time::Instant,
    ) -> Result<Value, String> {
        if !self.enabled.load(Ordering::SeqCst) {
            return Err(STOPPED.into());
        }
        let id = ParticipantId("alfred-selection".into());
        let admission = self.admission("alfred-selection", &id.0);
        verified_bundle().await?;
        let mut stream = connect().await?;
        let status = rpc(&mut stream, "unified/status", json!({})).await?;
        if status["textEditSelectionV1"] != true
            || status["accessibilityTrusted"] != true
            || !self.ready(&admission)
        {
            return Err(STOPPED.into());
        }
        let Request::Review { mut scope } = request else {
            return Ok(json!({"available":true}));
        };
        let token = turn_token().map_err(|_| STOPPED)?;
        let shutdown = duplicate_control(stream.get_ref()).map_err(|_| STOPPED)?;
        self.commit(
            &admission,
            Active {
                token: token.clone(),
                socket: shutdown,
                thread: admission.thread.clone(),
                participant: id.0.clone(),
                ended: None,
            },
        )
        .map_err(|_| STOPPED)?;
        let _lease = Lease {
            computer: Arc::downgrade(self),
            token: token.clone(),
        };
        let mut params = registration(
            &admission,
            &id,
            (None, None),
            &token,
            Access::Read,
            true,
            false,
            &self.grant_scope(&admission),
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        scope.lease_ms = remaining.as_millis() as u64;
        params["scope"] = json!(scope);
        let result = crate::helper_channel::rpc_with_deadline(
            &mut stream,
            "unified/share-textedit",
            params,
            remaining,
        )
        .await?;
        if !self.ready(&admission) || !self.active.lock().unwrap().contains_key(&token) {
            return Err(STOPPED.into());
        }
        scope.approved(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textedit_binds_every_result_to_the_live_owner_and_exact_attempt() {
        let scope:Scope=serde_json::from_value(json!({
            "hostId":"mac","ownerId":"linux","ownerName":"QA Host","assistantName":"Alfred","assistantId":"asst-4","hostEndpointId":"a".repeat(64),"grantId":"folder-id",
            "taskId":"t-12","attemptId":"t-12-op-1","actionId":format!("t-12:sha256:{}","a".repeat(64)),"leaseMs":30000,
        })).unwrap();
        assert!(scope.valid("mac"));
        assert!(!scope.valid("another-mac"));
        let response = json!({"scope":scope,"confirmed":true,"text":"Synthetic selection"});
        assert_eq!(
            scope.clone().approved(response.clone()).unwrap(),
            json!({"text":"Synthetic selection"})
        );
        for name in [
            "hostId",
            "ownerId",
            "assistantId",
            "hostEndpointId",
            "grantId",
            "taskId",
            "attemptId",
            "actionId",
            "leaseMs",
        ] {
            let mut changed = response.clone();
            changed["scope"][name] = Value::Null;
            assert!(scope.clone().approved(changed).is_err());
        }
        for text in ["", "   ", "x\0", "x\u{202c}", "é".repeat(257).as_str()] {
            assert!(scope
                .clone()
                .approved(json!({"scope":scope,"confirmed":true,"text":text}))
                .is_err());
        }
        assert!(scope
            .clone()
            .approved(json!({"scope":scope,"confirmed":false,"text":"stop"}))
            .is_err());
    }
}
