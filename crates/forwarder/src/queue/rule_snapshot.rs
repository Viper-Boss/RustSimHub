// SPDX-License-Identifier: AGPL-3.0-only
//! A restore can only reuse the live destinations and their current credentials.
//! It cannot copy an account, replay outbox data or enable sending.
use super::*;
use serde::Deserialize;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSnapshot {
    fingerprint: [u8; 32],
    rules: Vec<Rule>,
}
impl RuleSnapshot {
    pub fn capture(binding: &Binding, policy: &Policy) -> Result<Self> {
        binding.validate()?;
        policy.validate()?;
        let secret = zeroize::Zeroizing::new(serde_json::to_vec(&(binding, &policy.targets))?);
        Ok(Self {
            fingerprint: Sha256::digest(&*secret).into(),
            rules: policy.rules.clone(),
        })
    }
    pub fn count(&self) -> usize {
        self.rules.len()
    }
    fn apply(self, binding: &Binding, policy: &Policy) -> Result<PolicyEdit> {
        if self.fingerprint != Self::capture(binding, policy)?.fingerprint || policy.enabled {
            return Err(Error::Forbidden);
        }
        Ok(PolicyEdit {
            rules_revision: Some(RULES_REVISION),
            enabled: false,
            targets: policy
                .targets
                .iter()
                .map(|t| TargetEdit {
                    id: t.id.clone(),
                    destination: DestinationEdit::Keep {},
                })
                .collect(),
            rules: self.rules,
        })
    }
}
impl Queue {
    pub fn restore_rules(&self, binding: &Binding, snapshot: RuleSnapshot) -> Result<PolicyEdit> {
        self.require_binding(binding)?;
        snapshot.apply(binding, &self.meta()?.policy)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_is_owner_bound_disabled_and_contains_no_destination() {
        let mut binding = Binding {
            device_key: [22; 32],
            owner_key: [41; 32],
            owner_generation: 1,
            realm: "12345678-1234-4234-8234-123456789abc".into(),
        };
        let mut policy = Policy::default();
        policy.targets.push(Target {
            id: "12345678-1234-4234-8234-123456789abc".into(),
            destination: Destination::Webhook {
                url: Secret::new("https://example.org/path_only_in_live_target".into()),
                bearer: None,
            },
        });
        let snapshot = RuleSnapshot::capture(&binding, &policy).unwrap();
        let stored = serde_json::to_string(&snapshot).unwrap();
        assert!(!stored.contains("path_only_in_live_target"));
        let edit = snapshot.apply(&binding, &policy).unwrap();
        assert!(!edit.enabled);
        assert!(matches!(
            edit.targets[0].destination,
            DestinationEdit::Keep {}
        ));
        let snapshot = RuleSnapshot::capture(&binding, &policy).unwrap();
        binding.owner_generation += 1;
        assert!(snapshot.apply(&binding, &policy).is_err());
        let snapshot = RuleSnapshot::capture(&binding, &policy).unwrap();
        policy.targets.clear();
        assert!(snapshot.apply(&binding, &policy).is_err());
    }
}
