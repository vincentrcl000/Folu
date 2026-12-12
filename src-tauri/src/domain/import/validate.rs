//! 行级校验与三向分拣 + 冲突人工确认。
//!
//! 对应 `SLICE-IMPORT-03` / `SLICE-IMPORT-04`。分拣是**纯函数**，不写库：
//! 所有判定在内存完成，供预览展示。

use crate::date::Date;
use crate::domain::import::normalize::{
    norm_gender, norm_opt_date, norm_opt_phone, norm_text, RowError,
};
use crate::store::patient::{Gender, NewPatient};
use crate::store::visit::NewVisit;

/// 导入器认识的字段。
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub enum Field {
    Name,
    Gender,
    BirthDate,
    Phone,
    MedicalNo,
    VisitDate,
    VisitType,
    ChiefComplaint,
    Diagnosis,
    Endoscopy,
    Pathology,
    HpStatus,
    Treatment,
    NextPlan,
    TemplateName,
}

/// 表头别名表。归一化（去空格/全角/小写）后比较。
pub fn aliases(field: Field) -> &'static [&'static str] {
    match field {
        Field::Name => &["姓名", "病人姓名", "患者姓名", "name"],
        Field::Gender => &["性别", "gender"],
        Field::BirthDate => &["出生日期", "生日", "出生年月", "birth_date"],
        Field::Phone => &["手机号", "手机", "联系电话", "电话", "手机号码", "phone"],
        Field::MedicalNo => &["病历号", "病历编号", "medical_no"],
        Field::VisitDate => &["就诊日期", "就诊时间", "来诊日期", "visit_date"],
        Field::VisitType => &["就诊类型", "类型", "就诊方式", "visit_type"],
        Field::ChiefComplaint => &["主诉", "chief_complaint"],
        Field::Diagnosis => &["诊断", "初步诊断", "临床诊断", "diagnosis"],
        Field::Endoscopy => &["内镜所见", "内镜", "endoscopy"],
        Field::Pathology => &["病理", "病理结果", "pathology"],
        Field::HpStatus => &["hp状态", "hp", "幽门螺杆菌", "hp_status"],
        Field::Treatment => &["治疗方案", "治疗", "treatment"],
        Field::NextPlan => &["下次复查建议", "复查建议", "next_plan"],
        Field::TemplateName => &["回访模板名", "随访模板", "模板", "template"],
    }
}

pub const ALL_FIELDS: [Field; 15] = [
    Field::Name,
    Field::Gender,
    Field::BirthDate,
    Field::Phone,
    Field::MedicalNo,
    Field::VisitDate,
    Field::VisitType,
    Field::ChiefComplaint,
    Field::Diagnosis,
    Field::Endoscopy,
    Field::Pathology,
    Field::HpStatus,
    Field::Treatment,
    Field::NextPlan,
    Field::TemplateName,
];

/// 表头 → 字段。
#[derive(Clone, Debug, Default)]
pub struct ColumnMap {
    pub columns: std::collections::HashMap<Field, usize>,
    pub duplicate_warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapError {
    pub missing: Vec<Field>,
}

impl std::fmt::Display for MapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<String> = self.missing.iter().map(|f| format!("{f:?}")).collect();
        write!(f, "缺少必需列：{}", names.join("、"))
    }
}

impl std::error::Error for MapError {}

/// 表头归一化：去空格、下划线、全角，转小写。reader 识别表头行时也要用同一套。
pub fn normalise_header(h: &str) -> String {
    norm_text(h).to_lowercase().replace([' ', '_'], "")
}

pub fn map_headers(headers: &[String]) -> Result<ColumnMap, MapError> {
    let mut map = ColumnMap::default();
    for (idx, h) in headers.iter().enumerate() {
        let n = normalise_header(h);
        for field in ALL_FIELDS {
            if aliases(field).iter().any(|a| normalise_header(a) == n) {
                if map.columns.contains_key(&field) {
                    map.duplicate_warnings
                        .push(format!("字段 {field:?} 多列命中，取最左一列"));
                    continue;
                }
                map.columns.insert(field, idx);
            }
        }
    }
    let mut missing = Vec::new();
    for required in [Field::Name, Field::VisitDate] {
        if !map.columns.contains_key(&required) {
            missing.push(required);
        }
    }
    if missing.is_empty() {
        Ok(map)
    } else {
        Err(MapError { missing })
    }
}

impl ColumnMap {
    pub fn get<'r>(&self, row: &'r RawRow, f: Field) -> Option<&'r str> {
        self.columns
            .get(&f)
            .and_then(|i| row.cells.get(*i))
            .map(|s| s.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct RawRow {
    /// 原始 Excel 行号（1 基，含表头偏移）。回执全靠它。
    pub excel_line: usize,
    pub cells: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ValidRow {
    pub line: usize,
    pub patient: NewPatient,
    pub visit: NewVisit,
    pub template_name: String,
    /// 用于文件内/库内去重的业务键。
    pub business_key: (String, Date, String),
}

#[derive(Clone, Debug)]
pub struct ErrorRow {
    pub line: usize,
    pub errors: Vec<RowError>,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum ConflictKind {
    SameTypeSameDay,
    FieldMismatch,
}

#[derive(Clone, Debug)]
pub struct ConflictRow {
    pub line: usize,
    pub kind: ConflictKind,
    pub existing_visit_seq: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Triage {
    pub valid: Vec<ValidRow>,
    pub errors: Vec<ErrorRow>,
    pub conflicts: Vec<ConflictRow>,
}

/// 只读探测：库中是否已有该业务键的就诊。
pub trait Lookup {
    fn find_visit_seq(&self, patient_key: &str, date: Date, kind: &str) -> Option<i32>;
    fn template_exists(&self, name: &str) -> bool;
}

/// 三向分拣。一行有错**不影响**其它行成为 `valid`。
pub fn triage(rows: &[RawRow], map: &ColumnMap, db: &dyn Lookup) -> Triage {
    let mut out = Triage::default();
    let mut seen: std::collections::HashMap<(String, Date, String), usize> =
        std::collections::HashMap::new();

    for row in rows {
        if row.cells.iter().all(|c| c.trim().is_empty()) {
            continue; // 全空行不是数据行
        }
        let mut errors = Vec::new();

        let name = map.get(row, Field::Name).map(norm_text).unwrap_or_default();
        if name.is_empty() {
            errors.push(RowError::NameMissing);
        }

        let phone = match norm_opt_phone(map.get(row, Field::Phone)) {
            Ok(p) => p,
            Err(e) => {
                errors.push(e);
                None
            }
        };
        let birth = match norm_opt_date(map.get(row, Field::BirthDate)) {
            Ok(b) => b,
            Err(e) => {
                errors.push(e);
                None
            }
        };
        if phone.is_none() && birth.is_none() {
            errors.push(RowError::PatientKeyMissing);
        }

        let gender = match map.get(row, Field::Gender) {
            Some(g) if !g.trim().is_empty() => match norm_gender(g) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(e);
                    Gender::Unknown
                }
            },
            _ => Gender::Unknown,
        };

        let visit_date = match map.get(row, Field::VisitDate).map(super::normalize::norm_date) {
            Some(Ok(d)) => Some(d),
            Some(Err(e)) => {
                errors.push(e);
                None
            }
            None => {
                errors.push(RowError::DateUnparseable { raw: String::new() });
                None
            }
        };

        let template_name = map
            .get(row, Field::TemplateName)
            .map(norm_text)
            .unwrap_or_default();
        if !template_name.is_empty() && !db.template_exists(&template_name) {
            errors.push(RowError::UnknownTemplate { name: template_name.clone() });
        }

        if !errors.is_empty() {
            out.errors.push(ErrorRow { line: row.excel_line, errors });
            continue;
        }

        let visit_date = visit_date.expect("已通过校验");
        let visit_type = map
            .get(row, Field::VisitType)
            .map(norm_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "门诊".into());
        let key = (
            phone.clone().or_else(|| birth.map(|b| format!("{name}|{b}"))).unwrap_or_default(),
            visit_date,
            visit_type.clone(),
        );

        if let Some(first) = seen.get(&key) {
            out.errors.push(ErrorRow {
                line: row.excel_line,
                errors: vec![RowError::DuplicateInFile { first_line: *first }],
            });
            continue;
        }
        seen.insert(key.clone(), row.excel_line);

        let valid = ValidRow {
            line: row.excel_line,
            patient: NewPatient {
                name: name.clone(),
                gender,
                birth_date: birth,
                phone: phone.clone(),
                medical_no: map.get(row, Field::MedicalNo).map(norm_text).filter(|s| !s.is_empty()),
                note: None,
            },
            visit: NewVisit {
                patient_uuid: crate::uuid::Uuid::from_parts(0, 0), // 提交时回填
                visit_date,
                visit_type: visit_type.clone(),
                chief_complaint: map.get(row, Field::ChiefComplaint).map(norm_text).filter(|s| !s.is_empty()),
                diagnosis: map.get(row, Field::Diagnosis).map(norm_text).filter(|s| !s.is_empty()),
                endoscopy: map.get(row, Field::Endoscopy).map(norm_text).filter(|s| !s.is_empty()),
                pathology: map.get(row, Field::Pathology).map(norm_text).filter(|s| !s.is_empty()),
                hp_status: map.get(row, Field::HpStatus).map(norm_text).filter(|s| !s.is_empty()),
                treatment: map.get(row, Field::Treatment).map(norm_text).filter(|s| !s.is_empty()),
                memo: None,
            },
            template_name,
            business_key: key.clone(),
        };

        // 冲突探测：库中已有同一业务键
        if let Some(seq) = db.find_visit_seq(&key.0, visit_date, &visit_type) {
            out.conflicts.push(ConflictRow {
                line: row.excel_line,
                kind: ConflictKind::SameTypeSameDay,
                existing_visit_seq: seq,
            });
        }
        out.valid.push(valid);
    }
    out
}
