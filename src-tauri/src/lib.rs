//! folu-core —— 医生回访系统 V0 的领域层与存储层。
//!
//! 分层（与 `V0-ARCH-001#layers` 一致，依赖单向向下）：
//!
//! ```text
//! domain  领域服务层：排期推算、导入校验、回访编排、统计口径 —— 不发 SQL
//! store   数据访问层：DDL、迁移、事务边界、备份 —— 唯一允许出现 SQL 的层
//! ```
//!
//! 命令层（Tauri commands）与 UI 层（Vue）不在本 crate 内：它们依赖 `tauri` /
//! `npm` 生态，而当前构建环境网络封闭。本 crate 是**可编译、可测试**的全部业务逻辑。

pub mod commands;
pub mod date;
pub mod domain;
pub mod sha256;
pub mod store;
pub mod uuid;

pub use date::Date;
pub use uuid::Uuid;

/// 全项目统一的结果别名。
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Db(store::sqlite::DbError),
    Domain(String),
    Io(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Db(e) => write!(f, "{e}"),
            Error::Domain(m) => write!(f, "{m}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<store::sqlite::DbError> for Error {
    fn from(e: store::sqlite::DbError) -> Self {
        Error::Db(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
