//! patient repository。唯一键、软删过滤、`MergePolicy` 分支都在这里。
//!
//! 对应 `SLICE-STORE-02`。关键退化点：命中既有患者时**默认不写库**（`Skip`）——
//! 静默覆盖一次，医生就再也分不清「库里的值是我改的还是导入改的」（FR-005）。

use crate::date::Date;
use crate::store::guard::where_live;
use crate::store::sqlite::{Db, DbError, Value};
use crate::uuid::Uuid;

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Gender {
    Male,
    Female,
    Unknown,
}

impl Gender {
    pub fn as_str(self) -> &'static str {
        match self {
            Gender::Male => "男",
            Gender::Female => "女",
            Gender::Unknown => "未知",
        }
    }
    pub fn parse(s: &str) -> Option<Gender> {
        match s.trim() {
            "男" | "M" | "m" | "male" | "Male" | "1" => Some(Gender::Male),
            "女" | "F" | "f" | "female" | "Female" | "2" => Some(Gender::Female),
            "未知" | "" => Some(Gender::Unknown),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct NewPatient {
    /// 病人号（来自 HIS，如 5000588065）。**第一身份键**：同一患者的多份报告共用一个号。
    pub patient_no: Option<String>,
    pub name: String,
    pub gender: Gender,
    pub birth_date: Option<Date>,
    pub phone: Option<String>,
    pub medical_no: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Patient {
    pub uuid: Uuid,
    pub patient_no: Option<String>,
    pub name: String,
    pub gender: Gender,
    pub birth_date: Option<Date>,
    pub phone: Option<String>,
    pub medical_no: Option<String>,
    pub note: Option<String>,
    pub deleted: bool,
}

/// 命中既有患者时怎么办。**没有第三档「自动判断」**。
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum MergePolicy {
    /// 默认：保留库中值，只返回既有 uuid，不写库。
    Skip,
    /// 仅当用户逐条确认「覆盖更新」或打开了全局覆盖开关。
    Overwrite,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum UpsertOutcome {
    Created(Uuid),
    Existing(Uuid),
    Updated(Uuid),
}

impl UpsertOutcome {
    pub fn uuid(self) -> Uuid {
        match self {
            UpsertOutcome::Created(u) | UpsertOutcome::Existing(u) | UpsertOutcome::Updated(u) => u,
        }
    }
}

#[derive(Debug)]
pub enum PatientError {
    /// FR-001：手机号与出生日期至少必填其一。
    KeyMissing,
    /// 并发或重复插入撞唯一索引。
    Conflict { field: &'static str },
    Db(DbError),
}

impl std::fmt::Display for PatientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PatientError::KeyMissing => {
                write!(f, "手机号与出生日期至少填一个：两者皆空的患者无法与同名同姓者区分")
            }
            PatientError::Conflict { field } => write!(f, "患者唯一键冲突（{field}）"),
            PatientError::Db(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PatientError {}

impl From<DbError> for PatientError {
    fn from(e: DbError) -> Self {
        PatientError::Db(e)
    }
}

fn now_iso() -> String {
    // 只用于 updated_at 的排序与展示，精度到秒即可。
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

pub struct PatientRepo<'a> {
    db: &'a Db,
}

impl<'a> PatientRepo<'a> {
    pub fn new(db: &'a Db) -> Self {
        PatientRepo { db }
    }

    pub fn find_by_patient_no(&self, patient_no: &str) -> Result<Option<Patient>, PatientError> {
        self.query_one("patient_no = ?", &[Value::Text(patient_no.to_string())])
    }

    pub fn find_by_phone(&self, phone: &str) -> Result<Option<Patient>, PatientError> {
        self.query_one("phone = ?", &[Value::Text(phone.to_string())])
    }

    pub fn find_by_name_birth(&self, name: &str, birth: Date) -> Result<Option<Patient>, PatientError> {
        self.query_one(
            "name = ? AND birth_date = ?",
            &[Value::Text(name.to_string()), Value::Text(birth.to_string())],
        )
    }

    pub fn get(&self, uuid: Uuid) -> Result<Option<Patient>, PatientError> {
        self.query_one("uuid = ?", &[Value::Text(uuid.to_string())])
    }

    fn query_one(&self, predicate: &str, params: &[Value]) -> Result<Option<Patient>, PatientError> {
        let sql = format!(
            "SELECT uuid, name, gender, birth_date, phone, medical_no, note, patient_no, \
             CASE WHEN {live} THEN 0 ELSE 1 END AS deleted FROM patient {}",
            where_live(predicate),
            live = "deleted_at IS NULL"
        );
        let row = self.db.query_one(&sql, params)?;
        Ok(row.map(row_to_patient))
    }

    /// 插入或合并。`Skip` 语义下命中既有行时**一个字节都不写**。
    pub fn upsert(
        &self,
        p: &NewPatient,
        policy: MergePolicy,
    ) -> Result<UpsertOutcome, PatientError> {
        let has_patient_no = p.patient_no.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
        if !has_patient_no
            && p.phone.as_deref().unwrap_or("").trim().is_empty()
            && p.birth_date.is_none()
        {
            return Err(PatientError::KeyMissing);
        }

        // 身份键优先级：**病人号** → 手机号 → 姓名+生日。
        // 真表里同一患者跨多份报告共用一个病人号；手机号可能没填。
        let existing = if has_patient_no {
            self.find_by_patient_no(p.patient_no.as_deref().unwrap().trim())?
        } else {
            match p.phone.as_deref() {
                Some(phone) if !phone.trim().is_empty() => self.find_by_phone(phone)?,
                _ => match p.birth_date {
                    Some(b) => self.find_by_name_birth(&p.name, b)?,
                    None => None,
                },
            }
        };

        if let Some(found) = existing {
            return match policy {
                MergePolicy::Skip => Ok(UpsertOutcome::Existing(found.uuid)),
                MergePolicy::Overwrite => {
                    self.db.execute(
                        "UPDATE patient SET patient_no = ?, name = ?, gender = ?, birth_date = ?, \
                         phone = ?, medical_no = ?, note = ?, updated_at = ? WHERE uuid = ?",
                        &[
                            opt_text(p.patient_no.clone()),
                            Value::Text(p.name.clone()),
                            Value::Text(p.gender.as_str().into()),
                            opt_text(p.birth_date.map(|d| d.to_string())),
                            opt_text(p.phone.clone()),
                            opt_text(p.medical_no.clone()),
                            opt_text(p.note.clone()),
                            Value::Text(now_iso()),
                            Value::Text(found.uuid.to_string()),
                        ],
                    )?;
                    Ok(UpsertOutcome::Updated(found.uuid))
                }
            };
        }

        let uuid = Uuid::new_v4();
        let res = self.db.execute(
            "INSERT INTO patient(uuid, name, gender, birth_date, phone, medical_no, note, patient_no, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                Value::Text(uuid.to_string()),
                Value::Text(p.name.clone()),
                Value::Text(p.gender.as_str().into()),
                opt_text(p.birth_date.map(|d| d.to_string())),
                opt_text(p.phone.clone()),
                opt_text(p.medical_no.clone()),
                opt_text(p.note.clone()),
                opt_text(p.patient_no.clone()),
                Value::Text(now_iso()),
            ],
        );
        match res {
            Ok(_) => Ok(UpsertOutcome::Created(uuid)),
            Err(e) if e.is_unique_violation() => {
                let field = if p.patient_no.is_some() {
                    "patient_no"
                } else if p.phone.is_some() {
                    "phone"
                } else {
                    "name+birth_date"
                };
                Err(PatientError::Conflict { field })
            }
            Err(e) => Err(PatientError::Db(e)),
        }
    }

    /// 软删。返回是否真的改了行。
    pub fn soft_delete(&self, uuid: Uuid) -> Result<bool, PatientError> {
        let n = self.db.execute(
            "UPDATE patient SET deleted_at = ?, updated_at = ? WHERE uuid = ? AND deleted_at IS NULL",
            &[
                Value::Text(now_iso()),
                Value::Text(now_iso()),
                Value::Text(uuid.to_string()),
            ],
        )?;
        Ok(n > 0)
    }
}

pub fn opt_text(v: Option<String>) -> Value {
    match v {
        Some(s) if !s.is_empty() => Value::Text(s),
        _ => Value::Null,
    }
}

fn row_to_patient(row: Vec<Value>) -> Patient {
    let get = |i: usize| row.get(i);
    Patient {
        uuid: get(0)
            .and_then(|v| v.as_text())
            .and_then(Uuid::parse)
            .expect("patient.uuid 必须是合法 UUID"),
        name: get(1).and_then(|v| v.as_text()).unwrap_or("").to_string(),
        patient_no: get(7).and_then(|v| v.as_text()).map(|s| s.to_string()),
        gender: get(2)
            .and_then(|v| v.as_text())
            .and_then(Gender::parse)
            .unwrap_or(Gender::Unknown),
        birth_date: get(3).and_then(|v| v.as_text()).and_then(|s| Date::parse(s).ok()),
        phone: get(4).and_then(|v| v.as_text()).map(|s| s.to_string()),
        medical_no: get(5).and_then(|v| v.as_text()).map(|s| s.to_string()),
        note: get(6).and_then(|v| v.as_text()).map(|s| s.to_string()),
        deleted: get(8).and_then(|v| v.as_int()).unwrap_or(0) != 0,
    }
}
