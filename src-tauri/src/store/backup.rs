//! 数据保全：备份、还原、清空、库文件位置。
//!
//! 对应 `SLICE-STORE-05`。四条不变量：
//! * 不知道口令时无法从备份里读出明文（默认加密）；
//! * 备份被改动任意 1 字节 → 还原被拒；
//! * 未确认的 `clear_all_data` 不执行任何 SQL；
//! * 库文件落在用户数据目录，不在 tmp。
//!
//! **加密实现是临时方案**：本机网络封闭，`aes-gcm` 不可得。这里用
//! SHA-256 派生的密钥流 + HMAC-SHA256 认证（encrypt-then-MAC）。
//! 它能满足「离线可跑 + 篡改必被拒」，但**不是受审的加密库**；
//! 集成期必须替换为 AES-256-GCM（见 detailed.md 偏差登记）。

use crate::sha256::{hmac_sha256, sha256};
use crate::store::migrate::all_counts;
use crate::store::schema::{SCHEMA_VERSION, TABLES};
use crate::store::sqlite::{Db, DbError, Value};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"FOLUBK01";
const CONTAINER_VERSION: u32 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 16;
const TAG_LEN: usize = 32;
const KDF_ROUNDS: usize = 10_000;

#[derive(Debug)]
pub enum BackupError {
    Io(std::io::Error),
    Db(DbError),
    /// 魔术数或容器版本不认识：不是本项目的备份文件。
    Incompatible(String),
    /// 认证标签不匹配：文件被改过，或口令错误。
    Tampered,
    /// 备份来自更高的 schema 版本，拒绝还原而不是静默丢字段。
    FromNewerSchema { backup: i32, current: i32 },
    PassphraseRequired,
    /// 未二次确认。
    ConfirmationRequired,
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackupError::Io(e) => write!(f, "{e}"),
            BackupError::Db(e) => write!(f, "{e}"),
            BackupError::Incompatible(why) => write!(f, "备份格式不兼容：{why}"),
            BackupError::Tampered => write!(
                f,
                "备份文件校验失败：文件被改动过，或口令不正确（两者无法区分，这是认证加密的固有性质）"
            ),
            BackupError::FromNewerSchema { backup, current } => write!(
                f,
                "备份来自更高的 schema 版本（v{backup} > v{current}）：请先升级程序，否则会丢字段"
            ),
            BackupError::PassphraseRequired => write!(f, "备份口令不能为空"),
            BackupError::ConfirmationRequired => write!(f, "清空全部数据需要二次确认"),
        }
    }
}

impl std::error::Error for BackupError {}

impl From<std::io::Error> for BackupError {
    fn from(e: std::io::Error) -> Self {
        BackupError::Io(e)
    }
}
impl From<DbError> for BackupError {
    fn from(e: DbError) -> Self {
        BackupError::Db(e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupMeta {
    pub schema_version: i32,
    pub app_version: String,
    pub created_at: String,
    /// 明文字节的 sha256 十六进制 —— 解密后再校一次。
    pub checksum: String,
}

/// 迭代哈希派生的密钥。**不是正式 KDF**（无内存硬度），只作离线临时方案。
fn derive_key(passphrase: &str, salt: &[u8]) -> [u8; 32] {
    let mut acc = sha256(&[passphrase.as_bytes(), salt].concat());
    for _ in 1..KDF_ROUNDS {
        acc = sha256(&[&acc[..], salt, passphrase.as_bytes()].concat());
    }
    acc
}

fn keystream_xor(key: &[u8; 32], nonce: &[u8], data: &mut [u8]) {
    let mut counter: u32 = 0;
    let mut off = 0;
    while off < data.len() {
        let block = sha256(&[&key[..], nonce, &counter.to_be_bytes()].concat());
        let n = block.len().min(data.len() - off);
        for i in 0..n {
            data[off + i] ^= block[i];
        }
        off += n;
        counter = counter.wrapping_add(1);
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

fn put_u32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
fn get_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// 把 meta 序列化成极简的行式文本（不引入 serde）。
fn meta_to_bytes(m: &BackupMeta) -> Vec<u8> {
    format!(
        "schema_version={}\napp_version={}\ncreated_at={}\nchecksum={}\n",
        m.schema_version, m.app_version, m.created_at, m.checksum
    )
    .into_bytes()
}

fn meta_from_bytes(b: &[u8]) -> Option<BackupMeta> {
    let text = String::from_utf8(b.to_vec()).ok()?;
    let mut m = BackupMeta {
        schema_version: 0,
        app_version: String::new(),
        created_at: String::new(),
        checksum: String::new(),
    };
    for line in text.lines() {
        let (k, v) = line.split_once('=')?;
        match k {
            "schema_version" => m.schema_version = v.parse().ok()?,
            "app_version" => m.app_version = v.to_string(),
            "created_at" => m.created_at = v.to_string(),
            "checksum" => m.checksum = v.to_string(),
            _ => {}
        }
    }
    Some(m)
}

/// 生成备份。返回写入的元信息。
pub fn create_backup(
    db: &Db,
    db_path: &Path,
    out: &Path,
    passphrase: &str,
) -> Result<BackupMeta, BackupError> {
    if passphrase.trim().is_empty() {
        return Err(BackupError::PassphraseRequired);
    }
    // WAL 落盘，保证拷出来的是完整库
    let _ = db.exec_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    let plain = std::fs::read(db_path)?;

    let meta = BackupMeta {
        schema_version: SCHEMA_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|_| "0".into()),
        checksum: hex(&sha256(&plain)),
    };

    let salt = random_bytes(SALT_LEN);
    let nonce = random_bytes(NONCE_LEN);
    let key = derive_key(passphrase, &salt);

    let mut ct = plain.clone();
    keystream_xor(&key, &nonce, &mut ct);

    let meta_bytes = meta_to_bytes(&meta);
    let mut body = Vec::new();
    body.extend_from_slice(MAGIC);
    body.extend_from_slice(&put_u32(CONTAINER_VERSION));
    body.extend_from_slice(&put_u32(meta_bytes.len() as u32));
    body.extend_from_slice(&salt);
    body.extend_from_slice(&nonce);
    body.extend_from_slice(&meta_bytes);
    body.extend_from_slice(&ct);

    let tag = hmac_sha256(&key, &body);
    body.extend_from_slice(&tag);

    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, &body)?;
    std::fs::rename(&tmp, out)?;
    Ok(meta)
}

/// 还原。任何一处被改动都会在认证标签上失败。
pub fn restore_backup(
    db_path: &Path,
    src: &Path,
    passphrase: &str,
) -> Result<BackupMeta, BackupError> {
    if passphrase.trim().is_empty() {
        return Err(BackupError::PassphraseRequired);
    }
    let blob = std::fs::read(src)?;
    if blob.len() < MAGIC.len() + 4 + 4 + SALT_LEN + NONCE_LEN + TAG_LEN {
        return Err(BackupError::Incompatible("文件太短".into()));
    }
    if &blob[..MAGIC.len()] != MAGIC {
        return Err(BackupError::Incompatible("魔术数不匹配，不是本程序的备份".into()));
    }
    let mut p = MAGIC.len();
    let ver = get_u32(&blob[p..p + 4]);
    p += 4;
    if ver != CONTAINER_VERSION {
        return Err(BackupError::Incompatible(format!("容器版本 {ver} 不支持")));
    }
    let meta_len = get_u32(&blob[p..p + 4]) as usize;
    p += 4;
    let salt = &blob[p..p + SALT_LEN];
    p += SALT_LEN;
    let nonce = &blob[p..p + NONCE_LEN];
    p += NONCE_LEN;
    if blob.len() < p + meta_len + TAG_LEN {
        return Err(BackupError::Incompatible("元信息长度越界".into()));
    }
    let meta_bytes = &blob[p..p + meta_len];
    p += meta_len;
    let ct = &blob[p..blob.len() - TAG_LEN];
    let tag = &blob[blob.len() - TAG_LEN..];

    let key = derive_key(passphrase, salt);
    let body = &blob[..blob.len() - TAG_LEN];
    if hmac_sha256(&key, body) != tag {
        return Err(BackupError::Tampered);
    }

    let meta = meta_from_bytes(meta_bytes)
        .ok_or_else(|| BackupError::Incompatible("元信息无法解析".into()))?;
    if meta.schema_version > SCHEMA_VERSION {
        return Err(BackupError::FromNewerSchema {
            backup: meta.schema_version,
            current: SCHEMA_VERSION,
        });
    }

    let mut plain = ct.to_vec();
    keystream_xor(&key, nonce, &mut plain);
    if hex(&sha256(&plain)) != meta.checksum {
        return Err(BackupError::Tampered);
    }

    let tmp = db_path.with_extension("restore.tmp");
    std::fs::write(&tmp, &plain)?;
    std::fs::rename(&tmp, db_path)?;
    Ok(meta)
}

/// 清空全部数据。`confirmed == false` 时**不执行任何 SQL**。
pub fn clear_all_data(db: &Db, confirmed: bool) -> Result<(), BackupError> {
    if !confirmed {
        return Err(BackupError::ConfirmationRequired);
    }
    db.exec_batch("SAVEPOINT tx_clear;")?;
    let res = (|| -> Result<(), BackupError> {
        // 反序删除，避免外键顺序问题；PRAGMA defer_foreign_keys 不能跨语句，直接按依赖倒序。
        for t in [
            "record",
            "task_reschedule",
            "task",
            "template_node",
            "template",
            "visit",
            "patient",
            "local_reminder_state",
        ] {
            db.execute(&format!("DELETE FROM {t}"), &[])?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => {
            db.exec_batch("RELEASE tx_clear;")?;
            Ok(())
        }
        Err(e) => {
            let _ = db.exec_batch("ROLLBACK;");
            Err(e)
        }
    }
}

/// 库文件所在目录：`<HOME>/Library/Application Support/Folu`。
///
/// 断言路径**不含** `tmp` / `Temp` 段 —— NFR-006 要求数据不落临时目录。
pub fn data_dir() -> Result<PathBuf, BackupError> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let dir = PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Folu");
    let path = dir.to_string_lossy().to_string();
    let lower = path.to_lowercase();
    let mut parts = lower.split(['/', '\\']);
    if parts.any(|seg| seg == "tmp" || seg == "temp") {
        return Err(BackupError::Incompatible(format!(
            "数据目录落在临时目录下：{path}"
        )));
    }
    Ok(dir)
}

/// 供断言使用的表计数快照。
pub fn table_counts(db: &Db) -> Result<Vec<(String, i64)>, BackupError> {
    Ok(all_counts(db)?)
}

/// 表名列表（`TABLES` 的只读副本，避免调用方 import schema）。
pub fn tables() -> &'static [&'static str] {
    &TABLES
}

fn random_bytes(n: usize) -> Vec<u8> {
    // 不是密码学随机：这里的盐/nonce 只需要唯一，不需要不可预测性（密钥来自口令）。
    use std::sync::atomic::{AtomicU64, Ordering};
    static C: AtomicU64 = AtomicU64::new(0);
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
        ^ C.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        out.extend_from_slice(&seed.to_le_bytes());
    }
    out.truncate(n);
    out
}

#[allow(dead_code)]
fn _unused_hex(v: &str) -> Option<Vec<u8>> {
    unhex(v)
}

#[allow(dead_code)]
fn _unused_value() -> Value {
    Value::Null
}
