//! 阶段闸门：分析、生成、审阅、导出之间必须经过 idle。
//!
//! 规则是显式表，不靠字符串判断。新增阶段时必须同时在迁移表和测试里
//! 声明，避免“偷偷加一个阶段”绕过互斥。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Idle,
    Analyzing,
    Generating,
    Reviewing,
    Exporting,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Analyzing => "analyzing",
            Self::Generating => "generating",
            Self::Reviewing => "reviewing",
            Self::Exporting => "exporting",
        }
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        use Stage::*;
        matches!(
            (self, next),
            (Idle, Analyzing)
                | (Analyzing, Idle)
                | (Idle, Generating)
                | (Generating, Idle)
                | (Idle, Reviewing)
                | (Reviewing, Idle)
                | (Idle, Exporting)
                | (Exporting, Idle)
        )
    }

    pub fn transition(self, next: Self) -> Result<Self, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidTransition {
                from: self.as_str(),
                to: next.as_str(),
            })
        }
    }

    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_non_idle_stages_require_idle_boundary() {
        use Stage::*;
        for stage in [Analyzing, Generating, Reviewing, Exporting] {
            assert!(Idle.transition(stage).is_ok());
            assert!(stage.transition(Idle).is_ok());
            assert!(stage.transition(Generating).is_err());
        }
    }

    #[test]
    fn directly_crossing_busy_stages_is_rejected() {
        let err = Stage::Analyzing.transition(Stage::Generating).unwrap_err();
        assert!(matches!(err, DomainError::InvalidTransition { .. }));
    }

    #[test]
    fn idempotent_transition_is_rejected() {
        assert!(Stage::Idle.transition(Stage::Idle).is_err());
    }

    #[test]
    fn busy_flag_matches_stage() {
        assert!(!Stage::Idle.is_busy());
        assert!(Stage::Generating.is_busy());
    }
}
