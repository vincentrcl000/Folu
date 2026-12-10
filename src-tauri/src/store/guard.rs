//! 软删过滤的**唯一**实现点。
//!
//! `V0-DETAIL-STORE-001` §9.2 要求：`deleted_at IS NULL` 只在常量 `LIVE` 里出现一次，
//! 调用方不得自己拼。这样「作废的数据还能被查到」只可能来自一个地方，改一处即可全量生效。

/// 追加到 WHERE 之后的存活条件。所有查询必须带上它。
pub const LIVE: &str = "deleted_at IS NULL";

/// 拼接 `WHERE <extra> AND deleted_at IS NULL`；`extra` 为空时只有存活条件。
///
/// `extra` 只能是**代码内的字面量**（含 `?` 占位符），不接受用户输入拼接。
pub fn where_live(extra: &str) -> String {
    if extra.trim().is_empty() {
        format!("WHERE {LIVE}")
    } else {
        format!("WHERE ({extra}) AND {LIVE}")
    }
}

/// 单个已定型条件之上的存活过滤，用于 `file_...` 之外的零散谓词。
pub fn and_live(extra: &str) -> String {
    format!("({extra}) AND {LIVE}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_extra_yields_bare_live() {
        assert_eq!(where_live(""), "WHERE deleted_at IS NULL");
        assert_eq!(where_live("   "), "WHERE deleted_at IS NULL");
    }

    #[test]
    fn extra_is_parenthesised_so_and_binds_correctly() {
        // 少了括号，`a OR b AND deleted_at IS NULL` 会因优先级而把已软删的行带出来。
        assert_eq!(
            where_live("a = ? OR b = ?"),
            "WHERE (a = ? OR b = ?) AND deleted_at IS NULL"
        );
    }

    #[test]
    fn and_live_wraps_predicate() {
        assert_eq!(and_live("status = 'pending'"), "(status = 'pending') AND deleted_at IS NULL");
    }
}
