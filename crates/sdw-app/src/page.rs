//! 应用层分页。cursor 是不透明字符串，当前实现用有序 ID。

pub const MAX_PAGE_SIZE: usize = 200;
pub const DEFAULT_PAGE_SIZE: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

pub fn clamp_limit(limit: usize) -> usize {
    limit.clamp(1, MAX_PAGE_SIZE)
}

/// 仓储层多取一条用于判断是否还有下一页；这里截断并给出 cursor。
pub fn finish<T>(mut items: Vec<T>, limit: usize, id_of: impl Fn(&T) -> String) -> Page<T> {
    let limit = clamp_limit(limit);
    let next_cursor = if items.len() > limit {
        items.truncate(limit);
        items.last().map(id_of)
    } else {
        None
    };
    Page { items, next_cursor }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_hides_extra_probe_row_and_returns_cursor() {
        let page = finish(vec![1, 2, 3], 2, |n| n.to_string());
        assert_eq!(page.items, vec![1, 2]);
        assert_eq!(page.next_cursor.as_deref(), Some("2"));
    }

    #[test]
    fn finish_reports_no_cursor_for_last_page() {
        let page = finish(vec![1, 2], 2, |n| n.to_string());
        assert_eq!(page.items, vec![1, 2]);
        assert!(page.next_cursor.is_none());
    }
}
