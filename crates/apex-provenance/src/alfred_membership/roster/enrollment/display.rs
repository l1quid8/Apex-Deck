use serde::ser::{Serialize, SerializeStruct, Serializer};

/// A native enrollment view with only the information needed by DeviceMatch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Prompt {
    Choose {
        attempt_id: [u8; 16],
        challenges: [String; 3],
    },
    Waiting {
        attempt_id: [u8; 16],
    },
    ShowNumber {
        attempt_id: [u8; 16],
        code: String,
    },
    Confirm {
        attempt_id: [u8; 16],
        code: String,
    },
}

/// User intent recognized by the current prompt. This is not an authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Choose(String),
    NoneOfThese,
    Later,
    Cancel,
    No,
    Yes,
}

impl Prompt {
    pub fn attempt_id(&self) -> [u8; 16] {
        match self {
            Self::Choose { attempt_id, .. }
            | Self::Waiting { attempt_id }
            | Self::ShowNumber { attempt_id, .. }
            | Self::Confirm { attempt_id, .. } => *attempt_id,
        }
    }

    pub fn allows(&self, action: &Action) -> bool {
        match (self, action) {
            (Self::Choose { challenges, .. }, Action::Choose(choice)) => {
                challenges.iter().any(|challenge| challenge == choice)
            }
            (Self::Choose { .. }, Action::NoneOfThese | Action::Later) => true,
            (Self::Waiting { .. }, Action::Cancel) => true,
            (Self::ShowNumber { .. }, Action::Later) => true,
            (Self::Confirm { .. }, Action::No | Action::Yes) => true,
            _ => false,
        }
    }
}

impl Serialize for Prompt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let (audience, step, attempt_id) = match self {
            Self::Choose { attempt_id, .. } => ("phone", "choose", attempt_id),
            Self::Waiting { attempt_id } => ("phone", "waiting", attempt_id),
            Self::ShowNumber { attempt_id, .. } => ("desktop", "show-number", attempt_id),
            Self::Confirm { attempt_id, .. } => ("desktop", "confirm", attempt_id),
        };
        let fields = match self {
            Self::Choose { .. } => 4,
            Self::Waiting { .. } => 3,
            Self::ShowNumber { .. } | Self::Confirm { .. } => 4,
        };
        let mut state = serializer.serialize_struct("Prompt", fields)?;
        state.serialize_field("audience", audience)?;
        state.serialize_field("step", step)?;
        state.serialize_field("attemptId", &hex_id(attempt_id))?;
        match self {
            Self::Choose { challenges, .. } => state.serialize_field("challenges", challenges)?,
            Self::Waiting { .. } => {}
            Self::ShowNumber { code, .. } | Self::Confirm { code, .. } => {
                state.serialize_field("code", code)?
            }
        }
        state.end()
    }
}

fn hex_id(id: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(32);
    for byte in id {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 0x0f) as usize] as char);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{Action, Prompt};
    use serde_json::{json, to_value};

    const ID: [u8; 16] = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc,
        0xfe,
    ];
    const ID_HEX: &str = "0123456789abcdef1032547698badcfe";

    #[test]
    fn serializes_only_the_device_match_presentation_subset() {
        let cases = [
            (
                Prompt::Choose {
                    attempt_id: ID,
                    challenges: ["123456".into(), "234567".into(), "345678".into()],
                },
                json!({"audience":"phone","step":"choose","attemptId":ID_HEX,"challenges":["123456","234567","345678"]}),
            ),
            (
                Prompt::Waiting { attempt_id: ID },
                json!({"audience":"phone","step":"waiting","attemptId":ID_HEX}),
            ),
            (
                Prompt::ShowNumber {
                    attempt_id: ID,
                    code: "456789".into(),
                },
                json!({"audience":"desktop","step":"show-number","attemptId":ID_HEX,"code":"456789"}),
            ),
            (
                Prompt::Confirm {
                    attempt_id: ID,
                    code: "567890".into(),
                },
                json!({"audience":"desktop","step":"confirm","attemptId":ID_HEX,"code":"567890"}),
            ),
        ];
        for (prompt, expected) in cases {
            assert_eq!(to_value(prompt).unwrap(), expected);
        }
    }

    #[test]
    fn attempt_id_and_action_allowlist_match_each_step() {
        let choose = Prompt::Choose {
            attempt_id: ID,
            challenges: ["111111".into(), "222222".into(), "333333".into()],
        };
        assert_eq!(choose.attempt_id(), ID);
        assert!(choose.allows(&Action::Choose("222222".into())));
        assert!(!choose.allows(&Action::Choose("444444".into())));
        assert!(choose.allows(&Action::NoneOfThese));
        assert!(choose.allows(&Action::Later));
        assert!(!choose.allows(&Action::Cancel));

        let waiting = Prompt::Waiting { attempt_id: ID };
        assert!(waiting.allows(&Action::Cancel));
        assert!(!waiting.allows(&Action::Later));

        let show = Prompt::ShowNumber {
            attempt_id: ID,
            code: "123456".into(),
        };
        assert!(show.allows(&Action::Later));
        assert!(!show.allows(&Action::Yes));

        let confirm = Prompt::Confirm {
            attempt_id: ID,
            code: "123456".into(),
        };
        assert!(confirm.allows(&Action::No));
        assert!(confirm.allows(&Action::Yes));
        assert!(!confirm.allows(&Action::Choose("123456".into())));
    }
}
