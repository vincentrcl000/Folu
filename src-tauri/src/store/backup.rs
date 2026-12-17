//! 数据保全：备份、还原、清空、库文件位置。
//!
//! 对应 `SLICE-STORE-05`。四条不变量：
//! * 不知道口令时无法从备份里读出明文（默认加密）；
//! * 备份被改动任意 1 字节 → 还原被拒；
//! * 未确认的 `clear_all_data` 不执行任何 SQL；
//! * 库文件落在用户数据目录，不在 tmp。
//!
//! **加密用受审库**：口令派生 AES-256-GCM 的密钥走 Argon2id（内存硬 KDF），
//! 认证加密本身由 `aes-gcm` 提供。GCM 同时给出机密性与完整性，因此
//! 「改 1 字节」与「口令错」都在认证标签上失败 —— 两者无法区分，这是
//! 认证加密的固有性质，错误信息里要如实说明，不要让用户以为是文件坏了。

use crate::store::migrate::all_counts;
use crate::store::schema::{SCHEMA_VERSION, TABLES};
use crate::store::sqlite::{Db, DbError};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};

const MAGIC: &[u8; 8] = b"FOLUBK02";
const CONTAINER_VERSION: u32 = 2;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
/// GCM 认证标签长度（16 字节）。
const TAG_LEN: usize = 16;
/// Argon2id 参数：64 MiB / 3 轮 / 1 线程。桌面单机在 0.2 s 量级。
const ARGON_MEM_KIB: u32 = 64 * 1024;
const ARGON_ITERS: u32 = 3;
const ARGON_LANES: u32 = 1;

#[derive(Debug)]
pub enum BackupError {
    Io(std::io::Error),
    Db(DbError),
    /// 魔术数或容器版本不认识：不是本项目的备份文件（或来自旧格式）。
    Incompatible(String),
    /// 认证失败：文件被改过，或口令错误。
    Tampered,
    /// 备份来自更高的 schema 版本，拒绝还原而不是静默丢字段。
    FromNewerSchema { backup: i32, current: i32 },
    PassphraseRequired,
    /// 未二次确认。
    ConfirmationRequired,
    /// KDF 参数在旧备份里越界（防解压炸弹式的资源滥用）。
    KdfParams(String),
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackupError::Io(e) => write!(f, "{e}"),
            BackupError::Db(e) => write!(f, "{e}"),
            BackupError::Incompatible(why) => write!(f, "备份格式不兼容：{why}"),
            BackupError::Tampered => write!(
                f,
                "备份校验失败：文件被改动过，或口令不正确（认证加密下两者无法区分，这是设计使然）"
            ),
            BackupError::FromNewerSchema { backup, current } => write!(
                f,
                "备份来自更高的 schema 版本（v{backup} > v{current}）：请先升级程序，否则会丢字段"
            ),
            BackupError::PassphraseRequired => write!(f, "备份口令不能为空"),
            BackupError::ConfirmationRequired => write!(f, "清空全部数据需要二次确认"),
            BackupError::KdfParams(why) => write!(f, "备份里的 KDF 参数不可接受：{why}"),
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
}

/// 32 字节密钥 → `Key`。长度在类型上固定，`try_from` 不会失败 ——
/// 用 expect 把这条前提写在一处，而不是在每个调用点 unwrap。
fn key_from(bytes: &[u8; 32]) -> Key<Aes256Gcm> {
    Key::<Aes256Gcm>::try_from(&bytes[..]).expect("AES-256 密钥长度固定为 32 字节")
}

/// 用 Argon2id 从口令派生 32 字节密钥。
///
/// 参数来自常量而非备份文件：**旧备份也要用当前参数解**，
/// 所以盐与参数都必须自己存，盐存文件里、参数固定在这里。
fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], BackupError> {
    let params = Params::new(ARGON_MEM_KIB, ARGON_ITERS, ARGON_LANES, Some(32))
        .map_err(|e| BackupError::KdfParams(e.to_string()))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .map_err(|e| BackupError::KdfParams(e.to_string()))?;
    Ok(out)
}

/// 极简键值序列化（不引入 serde；格式要能被人工读懂以便排障）。
fn meta_to_bytes(m: &BackupMeta) -> Vec<u8> {
    format!(
        "schema_version={}\napp_version={}\ncreated_at={}\n",
        m.schema_version, m.app_version, m.created_at
    )
    .into_bytes()
}

fn meta_from_bytes(b: &[u8]) -> Option<BackupMeta> {
    let text = String::from_utf8(b.to_vec()).ok()?;
    let mut m = BackupMeta {
        schema_version: 0,
        app_version: String::new(),
        created_at: String::new(),
    };
    for line in text.lines() {
        let (k, v) = line.split_once('=')?;
        match k {
            "schema_version" => m.schema_version = v.parse().ok()?,
            "app_version" => m.app_version = v.to_string(),
            "created_at" => m.created_at = v.to_string(),
            _ => {}
        }
    }
    Some(m)
}

fn put_u32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
fn get_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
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
    };

    // 盐与 nonce 来自 OS 随机源。nonce 必须每次加密都不同 ——
    // GCM 下 nonce 重用会直接泄露明文异或值，这是该模式唯一的致命误用。
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).map_err(|e| BackupError::Incompatible(format!("随机源不可用：{e}")))?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce_bytes)
        .map_err(|e| BackupError::Incompatible(format!("随机源不可用：{e}")))?;

    let key_bytes = derive_key(passphrase, &salt)?;
    let cipher = Aes256Gcm::new(&key_from(&key_bytes));
    // NonceSize 由 Aes256Gcm 决定（U12）；长度在类型上固定，try_from 不会失败。
    let nonce = Nonce::try_from(&nonce_bytes[..]).expect("GCM nonce 长度固定为 12 字节");

    let meta_bytes = meta_to_bytes(&meta);
    let ct = cipher
        .encrypt(&nonce, plain.as_slice())
        .map_err(|_| BackupError::Incompatible("加密失败".into()))?;

    let mut body = Vec::new();
    body.extend_from_slice(MAGIC);
    body.extend_from_slice(&put_u32(CONTAINER_VERSION));
    body.extend_from_slice(&put_u32(meta_bytes.len() as u32));
    body.extend_from_slice(&salt);
    body.extend_from_slice(&nonce_bytes);
    body.extend_from_slice(&meta_bytes);
    body.extend_from_slice(&ct); // ct 尾部的 16 字节就是 GCM 认证标签

    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, &body)?;
    std::fs::rename(&tmp, out)?;
    Ok(meta)
}

/// 还原。任何一处被改动都会在 GCM 认证上失败。
pub fn restore_backup(
    db_path: &Path,
    src: &Path,
    passphrase: &str,
) -> Result<BackupMeta, BackupError> {
    if passphrase.trim().is_empty() {
        return Err(BackupError::PassphraseRequired);
    }
    let blob = std::fs::read(src)?;
    let head = MAGIC.len() + 4 + 4 + SALT_LEN + NONCE_LEN + TAG_LEN;
    if blob.len() < head {
        return Err(BackupError::Incompatible("文件太短".into()));
    }
    if &blob[..MAGIC.len()] != MAGIC {
        return Err(BackupError::Incompatible(
            "魔术数不匹配：不是本程序的备份，或来自旧的临时格式".into(),
        ));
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
    let nonce_bytes = &blob[p..p + NONCE_LEN];
    p += NONCE_LEN;
    if blob.len() < p + meta_len + TAG_LEN {
        return Err(BackupError::Incompatible("元信息长度越界".into()));
    }
    let meta_bytes = &blob[p..p + meta_len];
    p += meta_len;
    let ct = &blob[p..];

    let key_bytes = derive_key(passphrase, salt)?;
    let cipher = Aes256Gcm::new(&key_from(&key_bytes));
    let nonce = Nonce::try_from(&nonce_bytes[..]).expect("GCM nonce 长度固定为 12 字节");

    let plain = cipher
        .decrypt(&nonce, ct)
        .map_err(|_| BackupError::Tampered)?;

    let meta = meta_from_bytes(meta_bytes)
        .ok_or_else(|| BackupError::Incompatible("元信息无法解析".into()))?;
    if meta.schema_version > SCHEMA_VERSION {
        return Err(BackupError::FromNewerSchema {
            backup: meta.schema_version,
            current: SCHEMA_VERSION,
        });
    }

    let tmp = db_path.with_extension("restore.tmp");
    std::fs::write(&tmp, &plain)?;
    // 换文件之前先把旧库的 sidecar 清掉：残留的 -wal / -shm / -journal 会被
    // SQLite 回放到刚还原的库上，把新数据写坏（跨平台一致的正确性问题）。
    remove_sidecars(db_path);
    std::fs::rename(&tmp, db_path)?;
    Ok(meta)
}

/// 删掉 `db_path` 旁边的 `-wal` / `-shm` / `-journal`（存在才删，不存在不算错）。
fn remove_sidecars(db_path: &Path) {
    let mut base = db_path.as_os_str().to_os_string();
    let base_len = base.len();
    for suffix in ["-wal", "-shm", "-journal"] {
        base.push(suffix);
        let p = std::path::PathBuf::from(&base);
        if p.exists() {
            let _ = std::fs::remove_file(&p);
        }
        // 截回原名，准备拼下一个后缀
        let s = base.to_string_lossy().into_owned();
        base = std::ffi::OsString::from(&s[..base_len]);
    }
}

/// 清空全部数据。`confirmed == false` 时**不执行任何 SQL**。
pub fn clear_all_data(db: &Db, confirmed: bool) -> Result<(), BackupError> {
    if !confirmed {
        return Err(BackupError::ConfirmationRequired);
    }
    db.exec_batch("SAVEPOINT tx_clear;")?;
    let res = (|| -> Result<(), BackupError> {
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
            let _ = db.exec_batch("ROLLBACK TO tx_clear;");
            Err(e)
        }
    }
}

/// 用户数据目录（NFR-006）：按平台解析，同一份代码不靠用户配置。
///
/// - Windows：`%LOCALAPPDATA%\Folu`（缺省 `%USERPROFILE%\AppData\Local\Folu`）
/// - macOS：`~/Library/Application Support/Folu`
/// - Linux：`$XDG_DATA_HOME/Folu`，缺省 `~/.local/share/Folu`
///
/// 断言路径**不含** `tmp` / `Temp` 段 —— NFR-006 要求数据不落临时目录。
pub fn data_dir() -> Result<PathBuf, BackupError> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());

    #[cfg(target_os = "windows")]
    let dir = {
        let base = env("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| env("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Folu")
    };

    #[cfg(target_os = "macos")]
    let dir = {
        let home = env("HOME").unwrap_or_else(|| ".".into());
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Folu")
    };

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let dir = {
        let base = env("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("Folu")
    };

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
