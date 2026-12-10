//! template / template_node repository。
//!
//! 对应 `SLICE-STORE-03` 的前半段。`offset_days` 是唯一真值源：
//! 模板界面上的「3 个月」在写入时折算成 90 天，之后一切按整数天算。

use crate::store::guard::where_live;
use crate::store::sqlite::{Db, DbError, Value};
use crate::uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskKind {
    Symptom,
    Recheck,
    Revisit,
}

impl TaskKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskKind::Symptom => "symptom",
            TaskKind::Recheck => "recheck",
            TaskKind::Revisit => "revisit",
        }
    }
    pub fn parse(s: &str) -> Option<TaskKind> {
        match s {
            "symptom" => Some(TaskKind::Symptom),
            "recheck" => Some(TaskKind::Recheck),
            "revisit" => Some(TaskKind::Revisit),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Template {
    pub uuid: Uuid,
    pub name: String,
    pub basis: Option<String>,
    pub is_active: bool,
}

#[derive(Clone, Debug)]
pub struct TemplateNode {
    pub uuid: Uuid,
    pub template_uuid: Uuid,
    pub seq: i32,
    pub offset_days: i32,
    pub task_kind: TaskKind,
    pub script: Option<String>,
}

#[derive(Debug)]
pub enum TemplateError {
    Db(DbError),
    NameTaken,
    NotFound,
}

impl std::fmt::Display for TemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TemplateError::Db(e) => write!(f, "{e}"),
            TemplateError::NameTaken => write!(f, "模板名已存在"),
            TemplateError::NotFound => write!(f, "模板不存在或已作废"),
        }
    }
}

impl std::error::Error for TemplateError {}

impl From<DbError> for TemplateError {
    fn from(e: DbError) -> Self {
        TemplateError::Db(e)
    }
}

fn now_iso() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

pub struct TemplateRepo<'a> {
    db: &'a Db,
}

impl<'a> TemplateRepo<'a> {
    pub fn new(db: &'a Db) -> Self {
        TemplateRepo { db }
    }

    pub fn create(&self, name: &str, basis: Option<&str>) -> Result<Uuid, TemplateError> {
        let uuid = Uuid::new_v4();
        let res = self.db.execute(
            "INSERT INTO template(uuid, name, basis, is_active, updated_at) VALUES (?, ?, ?, 1, ?)",
            &[
                Value::Text(uuid.to_string()),
                Value::Text(name.to_string()),
                match basis {
                    Some(b) => Value::Text(b.to_string()),
                    None => Value::Null,
                },
                Value::Text(now_iso()),
            ],
        );
        match res {
            Ok(_) => Ok(uuid),
            Err(e) if e.is_unique_violation() => Err(TemplateError::NameTaken),
            Err(e) => Err(TemplateError::Db(e)),
        }
    }

    pub fn add_node(
        &self,
        template_uuid: Uuid,
        seq: i32,
        offset_days: i32,
        kind: TaskKind,
    ) -> Result<Uuid, TemplateError> {
        let uuid = Uuid::new_v4();
        self.db.execute(
            "INSERT INTO template_node(uuid, template_uuid, seq, offset_days, task_kind, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
            &[
                Value::Text(uuid.to_string()),
                Value::Text(template_uuid.to_string()),
                Value::Int(seq as i64),
                Value::Int(offset_days as i64),
                Value::Text(kind.as_str().to_string()),
                Value::Text(now_iso()),
            ],
        )?;
        Ok(uuid)
    }

    pub fn list_active(&self) -> Result<Vec<Template>, TemplateError> {
        let sql = format!(
            "SELECT uuid, name, basis, is_active FROM template {} ORDER BY name",
            where_live("is_active = 1")
        );
        Ok(self
            .db
            .query_all(&sql, &[])?
            .into_iter()
            .map(|r| Template {
                uuid: r[0].as_text().and_then(Uuid::parse).expect("uuid"),
                name: r[1].as_text().unwrap_or("").to_string(),
                basis: r[2].as_text().map(|s| s.to_string()),
                is_active: r[3].as_int().unwrap_or(0) != 0,
            })
            .collect())
    }

    /// 按 `seq` 升序。**允许 seq 不连续**（医生删过节点），但顺序必须稳定。
    pub fn nodes(&self, template_uuid: Uuid) -> Result<Vec<TemplateNode>, TemplateError> {
        let sql = format!(
            "SELECT uuid, template_uuid, seq, offset_days, task_kind, script \
             FROM template_node {} ORDER BY seq",
            where_live("template_uuid = ?")
        );
        Ok(self
            .db
            .query_all(&sql, &[Value::Text(template_uuid.to_string())])?
            .into_iter()
            .map(|r| TemplateNode {
                uuid: r[0].as_text().and_then(Uuid::parse).expect("uuid"),
                template_uuid: r[1].as_text().and_then(Uuid::parse).expect("template_uuid"),
                seq: r[2].as_int().unwrap_or(0) as i32,
                offset_days: r[3].as_int().unwrap_or(0) as i32,
                task_kind: r[4]
                    .as_text()
                    .and_then(TaskKind::parse)
                    .unwrap_or(TaskKind::Symptom),
                script: r[5].as_text().map(|s| s.to_string()),
            })
            .collect())
    }

    pub fn find_by_name(&self, name: &str) -> Result<Option<Template>, TemplateError> {
        let sql = format!(
            "SELECT uuid, name, basis, is_active FROM template {}",
            where_live("name = ?")
        );
        Ok(self
            .db
            .query_one(&sql, &[Value::Text(name.to_string())])?
            .map(|r| Template {
                uuid: r[0].as_text().and_then(Uuid::parse).expect("uuid"),
                name: r[1].as_text().unwrap_or("").to_string(),
                basis: r[2].as_text().map(|s| s.to_string()),
                is_active: r[3].as_int().unwrap_or(0) != 0,
            }))
    }
}
