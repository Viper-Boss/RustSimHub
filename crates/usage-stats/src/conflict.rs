// SPDX-License-Identifier: AGPL-3.0-only
//! Mutual-exclusion guard preventing managed check-in (Path C) from double-reporting
//! alongside the standalone `tools/nkn-usage-checkin` daemon (Path A).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StandaloneCheckinStatus {
    Absent,
    Active,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictError {
    StandaloneActive,
    StandaloneUnknown,
}

impl std::fmt::Display for ConflictError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "usage reporting conflict: {self:?}")
    }
}

impl std::error::Error for ConflictError {}

pub trait IndependentCheckinDetector: Send + Sync {
    fn status(&self) -> StandaloneCheckinStatus;
}

/// Fail-closed default: without an explicit verified check showing Path A is absent,
/// Path C refuses to start so two identities never double-count the same installation.
pub struct UnknownDetector;

impl IndependentCheckinDetector for UnknownDetector {
    fn status(&self) -> StandaloneCheckinStatus {
        StandaloneCheckinStatus::Unknown
    }
}

pub fn check_reporting_conflict(
    detector: &dyn IndependentCheckinDetector,
) -> Result<(), ConflictError> {
    match detector.status() {
        StandaloneCheckinStatus::Absent => Ok(()),
        StandaloneCheckinStatus::Active => Err(ConflictError::StandaloneActive),
        StandaloneCheckinStatus::Unknown => Err(ConflictError::StandaloneUnknown),
    }
}
