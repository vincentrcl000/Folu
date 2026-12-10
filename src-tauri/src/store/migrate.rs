//! 迁移：`PRAGMA user_version` 驱动的升序执行。
//!
//! 全部待执行迁移**包在一个事务里**：任一步失败就整体回滚，不留半套表
//! （`SLICE-STORE-01` 的 INV-…-1/-2）。SQLite 的 DDL 是事务性的，所以这条能成立。

use crate::store::schema::{MIGRATIONS, SCHEMA_VERSION, TABLES};
use crate::store::sqlite::{Db, DbError, Value};

#[derive(Debug)]
pub enum MigrateError {
    Db(DbError),
    /// 迁移脚本执行失败：版本号、底层错误原样带出，便于定位是哪一版。
    Failed { version: i32, source: DbError },
    /// `MIGRATIONS` 不连续（缺版本号），schema 版本号与实际脚本对不上。
    NotContiguous { expected: i32, got: i32 },
}

impl std::fmt::Display for MigrateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MigrateError::Db(e) => write!(f, "{e}"),
            MigrateError::Failed { version, source } => {
                write!(f, "迁移 v{version} 失败并已回滚：{source}")
            }
            MigrateError::NotContiguous { expected, got } => write!(
                f,
                "迁移版本不连续：期望 v{expected}，实际 v{got}"
            ),
        }
    }
}

impl std::error::Error for MigrateError {}

impl From<DbError> for MigrateError {
    fn from(e: DbError) -> Self {
        MigrateError::Db(e)
    }
}

/// 校验 `MIGRATIONS` 从 1 连续到 `SCHEMA_VERSION`。
pub fn assert_contiguous() -> Result<(), MigrateError> {
    let mut expected = 1;
    for (v, _) in MIGRATIONS {
        if *v != expected {
            return Err(MigrateError::NotContiguous { expected, got: *v });
        }
        expected += 1;
    }
    if expected - 1 != SCHEMA_VERSION {
        return Err(MigrateError::NotContiguous {
            expected: SCHEMA_VERSION,
            got: expected - 1,
        });
    }
    Ok(())
}

pub fn user_version(db: &Db) -> Result<i32, DbError> {
    let v = db.count("PRAGMA user_version", &[])?;
    Ok(v as i32)
}

fn set_user_version(db: &Db, v: i32) -> Result<(), DbError> {
    // PRAGMA 不支持参数绑定，这里的值来自常量表，不含外部输入。
    db.exec_batch(&format!("PRAGMA user_version = {v};"))
}

/// 把库升到 `SCHEMA_VERSION`。已是最新时是 no-op。
pub fn migrate(db: &Db) -> Result<(), MigrateError> {
    assert_contiguous()?;
    let current = user_version(db)?;
    if current >= SCHEMA_VERSION {
        return Ok(());
    }

    db.exec_batch("BEGIN IMMEDIATE;")?;
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        if let Err(e) = db.exec_batch(sql) {
            let _ = db.exec_batch("ROLLBACK;");
            return Err(MigrateError::Failed { version: *version, source: e });
        }
        if let Err(e) = set_user_version(db, *version) {
            let _ = db.exec_batch("ROLLBACK;");
            return Err(MigrateError::Failed { version: *version, source: e });
        }
    }
    if let Err(e) = db.exec_batch("COMMIT;") {
        let _ = db.exec_batch("ROLLBACK;");
        return Err(MigrateError::Db(e));
    }
    Ok(())
}

/// 实际存在的表名（排序），供「表集合与设计逐字一致」这类断言使用。
pub fn existing_tables(db: &Db) -> Result<Vec<String>, DbError> {
    let rows = db.query_all(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        &[],
    )?;
    Ok(rows
        .into_iter()
        .filter_map(|r| r.first().and_then(|v| v.as_text()).map(|s| s.to_string()))
        .collect())
}

/// 某表的列名（按 `PRAGMA table_info` 顺序）。
pub fn columns_of(db: &Db, table: &str) -> Result<Vec<String>, DbError> {
    let rows = db.query_all(&format!("PRAGMA table_info({table})"), &[])?;
    Ok(rows
        .into_iter()
        .filter_map(|r| r.get(1).and_then(|v| v.as_text()).map(|s| s.to_string()))
        .collect())
}

/// 六张业务表的行数（原子性断言用）。
pub fn business_counts(db: &Db) -> Result<Vec<(String, i64)>, DbError> {
    let mut out = Vec::new();
    for t in crate::store::schema::BUSINESS_TABLES {
        let n = db.count(&format!("SELECT COUNT(*) FROM {t}"), &[])?;
        out.push((t.to_string(), n));
    }
    Ok(out)
}

/// 全部八张表的行数。
pub fn all_counts(db: &Db) -> Result<Vec<(String, i64)>, DbError> {
    let mut out = Vec::new();
    for t in TABLES {
        let n = db.count(&format!("SELECT COUNT(*) FROM {t}"), &[])?;
        out.push((t.to_string(), n));
    }
    Ok(out)
}

/// 该路径是否已是一个含本项目 schema 的库。
pub fn is_initialised(db: &Db) -> bool {
    user_version(db).map(|v| v >= SCHEMA_VERSION).unwrap_or(false)
}

/// 便捷：打开并迁移（应用启动时唯一的入口）。
pub fn open_and_migrate(path: &str) -> Result<Db, MigrateError> {
    let db = Db::open(path)?;
    migrate(&db)?;
    Ok(db)
}

/// 判断一个绑定值是否为空 —— `Value` 没有 `Eq`，这里只做本模块需要的判定。
pub fn is_null(v: &Value) -> bool {
    v.is_null()
}
