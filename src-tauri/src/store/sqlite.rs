//! SQLite 的最小 FFI 封装。只封装本项目用到的：prepare / bind / step / column /
//! exec / 事务保存点。
//!
//! 链接的是 `libsqlite3-sys` 的 `bundled` 静态库（编译进可执行文件）——
//! Windows 没有系统 libsqlite3，`#[link(name = "sqlite3")]` 在那边链接不过；
//! 同一份 extern 声明在 macOS / Linux / Windows 上都解析到这组静态符号。
//!
//! 安全性：`Db` 不是 `Sync`；连接按需创建、用完即关。所有 SQL 用参数绑定，
//! 不做字符串拼接（除 `LIVE` 这类常量片段）。

// 引用 `libsqlite3-sys`：cargo 只为「被用到的」依赖传递它的 native link 指令
// （`-l static=sqlite3`）；不引用就只传 `-L`，符号解析不到。
use libsqlite3_sys as _;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fmt;
use std::ptr;

#[repr(C)]
struct RawDb {
    _p: [u8; 0],
}

extern "C" {
    fn sqlite3_open(filename: *const c_char, db: *mut *mut RawDb) -> c_int;
    fn sqlite3_close(db: *mut RawDb) -> c_int;
    fn sqlite3_errmsg(db: *mut RawDb) -> *const c_char;
    fn sqlite3_exec(
        db: *mut RawDb,
        sql: *const c_char,
        cb: *mut c_void,
        arg: *mut c_void,
        err: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut RawDb,
        sql: *const c_char,
        n: c_int,
        stmt: *mut *mut RawStmt,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_step(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_reset(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_bind_null(stmt: *mut RawStmt, idx: c_int) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut RawStmt, idx: c_int, v: i64) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut RawStmt,
        idx: c_int,
        v: *const c_char,
        n: c_int,
        destructor: isize,
    ) -> c_int;
    fn sqlite3_column_type(stmt: *mut RawStmt, idx: c_int) -> c_int;
    fn sqlite3_column_count(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_column_int64(stmt: *mut RawStmt, idx: c_int) -> i64;
    fn sqlite3_column_text(stmt: *mut RawStmt, idx: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut RawStmt, idx: c_int) -> c_int;
    fn sqlite3_changes(db: *mut RawDb) -> c_int;
    fn sqlite3_last_insert_rowid(db: *mut RawDb) -> i64;
    fn sqlite3_libversion() -> *const c_char;
}

#[repr(C)]
struct RawStmt {
    _p: [u8; 0],
}

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_NULL: c_int = 5;
/// `SQLITE_TRANSIENT` — sqlite 自己复制一份字符串。
const SQLITE_TRANSIENT: isize = -1;

#[derive(Debug, Clone)]
pub struct DbError {
    pub code: i32,
    pub msg: String,
    pub sql: Option<String>,
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.sql {
            Some(s) => write!(f, "SQLite 错误 {}: {} (SQL: {})", self.code, self.msg, s),
            None => write!(f, "SQLite 错误 {}: {}", self.code, self.msg),
        }
    }
}

impl std::error::Error for DbError {}

impl DbError {
    /// 唯一约束冲突（含 UNIQUE / PRIMARY KEY）。
    pub fn is_unique_violation(&self) -> bool {
        self.code == 19
            || self.msg.contains("UNIQUE constraint failed")
            || self.msg.contains("PRIMARY KEY")
    }
}

#[derive(Debug)]
pub enum Value {
    Null,
    Int(i64),
    Text(String),
}

impl Value {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

pub struct Db {
    raw: *mut RawDb,
}

impl Db {
    pub fn open(path: &str) -> Result<Db, DbError> {
        let c = CString::new(path).map_err(|_| DbError {
            code: -1,
            msg: "路径含 NUL 字节".into(),
            sql: None,
        })?;
        let mut raw: *mut RawDb = ptr::null_mut();
        let rc = unsafe { sqlite3_open(c.as_ptr(), &mut raw) };
        if rc != SQLITE_OK || raw.is_null() {
            let msg = if raw.is_null() {
                "无法创建连接".to_string()
            } else {
                unsafe { CStr::from_ptr(sqlite3_errmsg(raw)).to_string_lossy().into_owned() }
            };
            if !raw.is_null() {
                unsafe { sqlite3_close(raw) };
            }
            return Err(DbError { code: rc, msg, sql: None });
        }
        let db = Db { raw };
        db.exec_batch("PRAGMA foreign_keys = ON;")?;
        db.exec_batch("PRAGMA busy_timeout = 5000;")?;
        Ok(db)
    }

    pub fn open_memory() -> Result<Db, DbError> {
        Db::open(":memory:")
    }

    pub fn version() -> String {
        unsafe { CStr::from_ptr(sqlite3_libversion()).to_string_lossy().into_owned() }
    }

    fn last_error(&self, code: i32, sql: Option<String>) -> DbError {
        let msg = unsafe {
            let p = sqlite3_errmsg(self.raw);
            if p.is_null() {
                "unknown".into()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        DbError { code, msg, sql }
    }

    /// 多条语句依次执行（DDL、PRAGMA、脚本）。
    pub fn exec_batch(&self, sql: &str) -> Result<(), DbError> {
        let c = CString::new(sql).map_err(|_| DbError {
            code: -1,
            msg: "SQL 含 NUL 字节".into(),
            sql: None,
        })?;
        let mut err: *mut c_char = ptr::null_mut();
        let rc = unsafe {
            sqlite3_exec(self.raw, c.as_ptr(), ptr::null_mut(), ptr::null_mut(), &mut err)
        };
        if rc != SQLITE_OK {
            let msg = if err.is_null() {
                format!("exec failed rc={rc}")
            } else {
                let m = unsafe { CStr::from_ptr(err).to_string_lossy().into_owned() };
                unsafe { sqlite3_free(err) };
                m
            };
            return Err(DbError { code: rc, msg, sql: Some(sql.to_string()) });
        }
        Ok(())
    }

    pub fn prepare(&self, sql: &str) -> Result<Stmt<'_>, DbError> {
        let c = CString::new(sql).map_err(|_| DbError {
            code: -1,
            msg: "SQL 含 NUL 字节".into(),
            sql: None,
        })?;
        let mut stmt: *mut RawStmt = ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(self.raw, c.as_ptr(), -1, &mut stmt, ptr::null_mut())
        };
        if rc != SQLITE_OK {
            return Err(self.last_error(rc, Some(sql.to_string())));
        }
        Ok(Stmt { db: self, raw: stmt })
    }

    /// 便捷执行：绑定参数、期望 0 或 1 行结果，返回受影响行数或首行。
    pub fn execute(&self, sql: &str, params: &[Value]) -> Result<usize, DbError> {
        let mut stmt = self.prepare(sql)?;
        stmt.bind_all(params)?;
        while stmt.step()?.is_some() {}
        Ok(unsafe { sqlite3_changes(self.raw) as usize })
    }

    pub fn query_all(&self, sql: &str, params: &[Value]) -> Result<Vec<Vec<Value>>, DbError> {
        let mut stmt = self.prepare(sql)?;
        stmt.bind_all(params)?;
        let mut out = Vec::new();
        while let Some(row) = stmt.step()? {
            out.push(row);
        }
        Ok(out)
    }

    pub fn query_one(
        &self,
        sql: &str,
        params: &[Value],
    ) -> Result<Option<Vec<Value>>, DbError> {
        Ok(self.query_all(sql, params)?.into_iter().next())
    }

    /// 标量查询：`COUNT(*)` 之类。
    pub fn count(&self, sql: &str, params: &[Value]) -> Result<i64, DbError> {
        Ok(self
            .query_one(sql, params)?
            .and_then(|r| r.first().and_then(|v| v.as_int()))
            .unwrap_or(0))
    }

    pub fn last_rowid(&self) -> i64 {
        unsafe { sqlite3_last_insert_rowid(self.raw) }
    }

    pub fn changes(&self) -> usize {
        unsafe { sqlite3_changes(self.raw) as usize }
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { sqlite3_close(self.raw) };
        }
    }
}

extern "C" {
    fn sqlite3_free(p: *mut c_char);
}

pub struct Stmt<'a> {
    db: &'a Db,
    raw: *mut RawStmt,
}

impl<'a> Stmt<'a> {
    pub fn bind_all(&mut self, params: &[Value]) -> Result<(), DbError> {
        for (i, v) in params.iter().enumerate() {
            self.bind(i + 1, v)?;
        }
        Ok(())
    }

    pub fn bind(&mut self, idx: usize, v: &Value) -> Result<(), DbError> {
        let rc = unsafe {
            match v {
                Value::Null => sqlite3_bind_null(self.raw, idx as c_int),
                Value::Int(i) => sqlite3_bind_int64(self.raw, idx as c_int, *i),
                Value::Text(s) => {
                    let c = CString::new(s.as_str()).map_err(|_| DbError {
                        code: -1,
                        msg: "绑定值含 NUL 字节".into(),
                        sql: None,
                    })?;
                    sqlite3_bind_text(
                        self.raw,
                        idx as c_int,
                        c.as_ptr(),
                        s.len() as c_int,
                        SQLITE_TRANSIENT,
                    )
                }
            }
        };
        if rc != SQLITE_OK {
            return Err(self.db.last_error(rc, None));
        }
        Ok(())
    }

    /// `Some(row)` = 有数据；`None` = 执行完毕。
    pub fn step(&mut self) -> Result<Option<Vec<Value>>, DbError> {
        let rc = unsafe { sqlite3_step(self.raw) };
        match rc {
            SQLITE_ROW => {
                // 列数来自 sqlite 本身。早先按「遇到 NULL 就停」的探测法是错的：
                // 真正的 NULL 列也会让循环提前结束，一行 (a, NULL, c) 会被截成两列。
                let n = unsafe { sqlite3_column_count(self.raw) };
                let mut row = Vec::with_capacity(n.max(1) as usize);
                for i in 0..n {
                    row.push(unsafe { self.column(i) });
                }
                Ok(Some(row))
            }
            SQLITE_DONE => Ok(None),
            other => Err(self.db.last_error(other, None)),
        }
    }

    unsafe fn column(&self, idx: c_int) -> Value {
        match sqlite3_column_type(self.raw, idx) {
            SQLITE_NULL => Value::Null,
            1 => Value::Int(sqlite3_column_int64(self.raw, idx)),
            2 => Value::Int(sqlite3_column_int64(self.raw, idx)),
            3 => {
                let p = sqlite3_column_text(self.raw, idx);
                let n = sqlite3_column_bytes(self.raw, idx);
                if p.is_null() {
                    Value::Text(String::new())
                } else {
                    let slice = std::slice::from_raw_parts(p, n as usize);
                    Value::Text(String::from_utf8_lossy(slice).into_owned())
                }
            }
            _ => Value::Int(sqlite3_column_int64(self.raw, idx)),
        }
    }

    pub fn reset(&mut self) {
        unsafe { sqlite3_reset(self.raw) };
    }
}

impl<'a> Drop for Stmt<'a> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { sqlite3_finalize(self.raw) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_memory_db_and_runs_ddl() {
        let db = Db::open_memory().unwrap();
        db.exec_batch("CREATE TABLE t(x INTEGER);").unwrap();
        db.execute("INSERT INTO t(x) VALUES (?)", &[Value::Int(42)]).unwrap();
        let n = db.count("SELECT COUNT(*) FROM t", &[]).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn binds_text_and_reads_it_back() {
        let db = Db::open_memory().unwrap();
        db.exec_batch("CREATE TABLE t(s TEXT);").unwrap();
        db.execute("INSERT INTO t(s) VALUES (?)", &[Value::Text("张三".into())])
            .unwrap();
        let row = db.query_one("SELECT s FROM t", &[]).unwrap().unwrap();
        assert_eq!(row[0].as_text(), Some("张三"));
    }

    #[test]
    fn unique_violation_is_recognisable() {
        let db = Db::open_memory().unwrap();
        db.exec_batch("CREATE TABLE t(s TEXT UNIQUE);").unwrap();
        db.execute("INSERT INTO t(s) VALUES (?)", &[Value::Text("a".into())])
            .unwrap();
        let err = db
            .execute("INSERT INTO t(s) VALUES (?)", &[Value::Text("a".into())])
            .unwrap_err();
        assert!(err.is_unique_violation(), "{err}");
    }

    #[test]
    fn user_version_roundtrips() {
        let db = Db::open_memory().unwrap();
        db.exec_batch("PRAGMA user_version = 3;").unwrap();
        assert_eq!(db.count("PRAGMA user_version", &[]).unwrap(), 3);
    }

    #[test]
    fn foreign_keys_are_on() {
        let db = Db::open_memory().unwrap();
        assert_eq!(db.count("PRAGMA foreign_keys", &[]).unwrap(), 1);
    }
}
