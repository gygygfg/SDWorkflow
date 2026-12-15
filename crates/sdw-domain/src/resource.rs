//! 资源准入：作业入队前先算显存 / 内存 / 磁盘，不满足就拒绝。
//!
//! v1 的规则是“显存 + 内存双门槛、磁盘始终留 30GB”。v2 把它变成纯函数，
//! 由调用方传入当前可用量，领域层不做探测。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRequest {
    pub vram_mb: u64,
    pub ram_mb: u64,
    pub disk_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceAvailable {
    pub vram_mb: u64,
    pub ram_mb: u64,
    pub disk_free_bytes: u64,
    pub disk_reserve_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceDecision {
    pub allowed: bool,
    pub reasons: Vec<String>,
}

impl ResourceDecision {
    fn allow() -> Self {
        Self {
            allowed: true,
            reasons: Vec::new(),
        }
    }

    fn deny(mut self, reason: impl Into<String>) -> Self {
        self.allowed = false;
        self.reasons.push(reason.into());
        self
    }
}

pub fn plan(request: ResourceRequest, available: ResourceAvailable) -> ResourceDecision {
    let mut decision = ResourceDecision::allow();

    if request.vram_mb > available.vram_mb {
        decision = decision.deny(format!(
            "显存不足：需要 {} MB，可用 {} MB",
            request.vram_mb, available.vram_mb
        ));
    }
    if request.ram_mb > available.ram_mb {
        decision = decision.deny(format!(
            "内存不足：需要 {} MB，可用 {} MB",
            request.ram_mb, available.ram_mb
        ));
    }

    let usable_disk = available
        .disk_free_bytes
        .saturating_sub(available.disk_reserve_bytes);
    if request.disk_bytes > usable_disk {
        decision = decision.deny(format!(
            "磁盘不足：需要 {} 字节，扣除保留后可用 {} 字节",
            request.disk_bytes, usable_disk
        ));
    }

    decision
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> ResourceAvailable {
        ResourceAvailable {
            vram_mb: 8192,
            ram_mb: 16384,
            disk_free_bytes: 100 * 1024 * 1024 * 1024,
            disk_reserve_bytes: 30 * 1024 * 1024 * 1024,
        }
    }

    #[test]
    fn exact_fit_is_allowed() {
        let d = plan(
            ResourceRequest {
                vram_mb: 8192,
                ram_mb: 16384,
                disk_bytes: 70 * 1024 * 1024 * 1024,
            },
            available(),
        );
        assert!(d.allowed, "{:?}", d.reasons);
    }

    #[test]
    fn any_dimension_over_limit_denies() {
        let base = ResourceRequest {
            vram_mb: 1,
            ram_mb: 1,
            disk_bytes: 1,
        };
        let mut av = available();
        av.vram_mb = 0;
        assert!(!plan(base, av).allowed);

        let mut av = available();
        av.ram_mb = 0;
        assert!(!plan(base, av).allowed);

        let mut av = available();
        av.disk_free_bytes = av.disk_reserve_bytes;
        assert!(!plan(base, av).allowed);
    }

    #[test]
    fn reserve_is_not_counted_as_usable() {
        let d = plan(
            ResourceRequest {
                vram_mb: 1,
                ram_mb: 1,
                disk_bytes: 1,
            },
            ResourceAvailable {
                vram_mb: 1,
                ram_mb: 1,
                disk_free_bytes: 1024,
                disk_reserve_bytes: 1024,
            },
        );
        assert!(!d.allowed);
        assert_eq!(d.reasons.len(), 1);
    }

    #[test]
    fn multiple_reasons_are_reported_together() {
        let d = plan(
            ResourceRequest {
                vram_mb: 99999,
                ram_mb: 99999,
                disk_bytes: 200 * 1024 * 1024 * 1024,
            },
            available(),
        );
        assert!(!d.allowed);
        assert_eq!(d.reasons.len(), 3);
    }
}
