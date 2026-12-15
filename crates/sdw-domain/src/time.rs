//! 时间统一用 Unix epoch 毫秒存储，API 层再转 ISO-8601。

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_reasonable() {
        // 2020-01-01 之后，避免系统时钟完全没设置
        assert!(now_ms() > 1_577_836_800_000);
    }
}
