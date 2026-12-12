//! 名单导入：识别字段、规范化、分拣、确认、提交。
//!
//! 对应 `SLICE-IMPORT-01..06`。本模块**不解析 xlsx 二进制**：那需要 `calamine`，
//! 而当前构建环境网络封闭。调用方把已解码的单元格（`RawRow`）交给这里；
//! 表头映射、别名、脏数据、幂等、事务、回执全部在本模块内，且都可测。

pub mod commit;
pub mod reader;
pub mod normalize;
pub mod validate;

pub use reader::{read_sheet, ReadError, Sheet};
pub use commit::{
    commit, resolve, to_csv, CommitOutcome, ConflictDecision, Confirmations, Receipt,
    ReceiptLine, Resolved, TaskPlanner,
};
pub use normalize::{norm_date, norm_gender, norm_phone, norm_text, RowError};
pub use validate::{
    aliases, map_headers, triage, ColumnMap, ConflictKind, ConflictRow, ErrorRow, Field,
    Lookup, MapError, RawRow, Triage, ValidRow, ALL_FIELDS,
};
