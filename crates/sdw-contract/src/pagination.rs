//! 分页参数。默认 50，最大 200，cursor 是不透明字符串。

use serde::{Deserialize, Serialize};

pub const DEFAULT_LIMIT: u32 = 50;
pub const MAX_LIMIT: u32 = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl PageQuery {
    pub fn limit(&self) -> u32 {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref().filter(|s| !s.trim().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_is_clamped_and_defaulted() {
        assert_eq!(PageQuery::default().limit(), DEFAULT_LIMIT);
        assert_eq!(
            PageQuery {
                limit: Some(0),
                cursor: None
            }
            .limit(),
            1
        );
        assert_eq!(
            PageQuery {
                limit: Some(999),
                cursor: None
            }
            .limit(),
            MAX_LIMIT
        );
    }

    #[test]
    fn blank_cursor_is_ignored() {
        assert_eq!(
            PageQuery {
                limit: None,
                cursor: Some("  ".into())
            }
            .cursor(),
            None
        );
        assert_eq!(
            PageQuery {
                limit: None,
                cursor: Some("abc".into())
            }
            .cursor(),
            Some("abc")
        );
    }
}
