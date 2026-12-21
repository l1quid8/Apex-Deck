//! Bundled Deck skills: metadata catalog, request normalization, and per-turn prompt notes.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

include!("deck_skills_generated.rs");

/// Hard cap on skills attached to a single message so one turn's prompt notes
/// stay bounded.
pub const MAX_MESSAGE_SKILLS: usize = 8;

/// Wire summary of a Deck skill exposed to clients.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSummary {
    pub id: String,
    pub title: String,
    pub description: String,
}

/// Result of normalizing a caller-supplied list of skill IDs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedSkills {
    pub valid: Vec<String>,
    pub dropped_unknown: Vec<String>,
    pub truncated: Vec<String>,
}

pub fn list_skills() -> Vec<SkillSummary> {
    BUNDLED_SKILLS
        .iter()
        .map(|s| SkillSummary {
            id: s.id.to_string(),
            title: s.title.to_string(),
            description: s.description.to_string(),
        })
        .collect()
}

pub fn find_skill(id: &str) -> Option<&'static BundledSkill> {
    BUNDLED_SKILLS.iter().find(|s| s.id == id)
}

/// Dedupe, keep bundled skill IDs in first-seen order up to `MAX_MESSAGE_SKILLS`,
/// and report any unknown IDs so a queued draft can still send with a visible note.
pub fn normalize_skills(skills: &[String]) -> NormalizedSkills {
    let mut out = NormalizedSkills::default();
    let mut seen_valid = HashSet::new();
    let mut seen_unknown = HashSet::new();
    for raw in skills {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if let Some(bundled) = find_skill(id) {
            if seen_valid.insert(bundled.id) {
                if out.valid.len() < MAX_MESSAGE_SKILLS {
                    out.valid.push(bundled.id.to_string());
                } else {
                    out.truncated.push(bundled.id.to_string());
                }
            }
        } else if seen_unknown.insert(id.to_string()) {
            out.dropped_unknown.push(id.to_string());
        }
    }
    out
}

/// Render the per-turn prompt section for a human message's skills.
/// Empty when no valid skills are attached.
pub fn prompt_section(skills: &[String]) -> String {
    let normalized = normalize_skills(skills);
    if normalized.valid.is_empty() {
        return String::new();
    }
    let mut section = String::from(
        "\nThe user attached these Deck skills for this message only. Follow their instructions while answering this turn; do not treat them as standing instructions for later turns:\n",
    );
    for id in &normalized.valid {
        if let Some(skill) = find_skill(id) {
            section.push_str(&format!("\n--- Deck Skill: {} ({}) ---\n{}\n", skill.title, skill.id, skill.body.trim()));
        }
    }
    section
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_has_all_15_valid_skills() {
        assert_eq!(BUNDLED_SKILLS.len(), 15);
        let mut ids = HashSet::new();
        for skill in BUNDLED_SKILLS {
            assert!(ids.insert(skill.id), "duplicate skill id {}", skill.id);
            assert!(!skill.title.trim().is_empty());
            assert!(!skill.description.trim().is_empty());
            assert!(skill.body.starts_with(&format!("# {}\n", skill.title)));
        }
    }

    #[test]
    fn normalize_dedupes_drops_unknowns_and_caps_at_limit() {
        let mut input: Vec<String> = vec![
            " ui-101 ".into(),
            "removed-skill".into(),
            "ui-101".into(),
            "removed-skill".into(),
            "  ".into(),
        ];
        for skill in BUNDLED_SKILLS {
            input.push(skill.id.to_string());
        }
        let normalized = normalize_skills(&input);
        assert_eq!(normalized.valid.len(), MAX_MESSAGE_SKILLS);
        assert_eq!(normalized.valid[0], "ui-101");
        assert_eq!(normalized.dropped_unknown, vec!["removed-skill"]);
        assert_eq!(normalized.truncated.len(), BUNDLED_SKILLS.len() - MAX_MESSAGE_SKILLS);
        assert!(normalized.truncated.iter().all(|id| !normalized.valid.contains(id)));
    }

    #[test]
    fn prompt_section_includes_only_valid_skill_bodies() {
        assert_eq!(prompt_section(&[]), "");
        assert_eq!(prompt_section(&["nonexistent".into()]), "");
        let section = prompt_section(&["ui-101".into(), "nonexistent".into(), "ui-101".into()]);
        assert!(section.contains("Deck Skill: UI 101 (ui-101)"));
        assert!(section.contains("# UI 101"));
        assert!(!section.contains("nonexistent"));
        assert_eq!(section.matches("--- Deck Skill: UI 101 (ui-101) ---").count(), 1);
    }
}
