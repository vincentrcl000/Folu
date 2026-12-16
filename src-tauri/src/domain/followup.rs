//! 待回访清单、登记表单、保存编排、三条反例路径。
//!
//! 对应 `SLICE-FOLLOW-01/03/04/05`。三桶由**一次分区**产生，界面只负责渲染 ——
//! 三个独立查询会让边界上的任务同时出现在两侧或被漏掉。

use crate::date::Date;
use crate::domain::schedule::{redial, NextDraft};
use crate::store::record::{ConnectStatus, RegisterRequest};
use crate::store::task::{TaskRepo, TaskView};
use crate::store::template::TaskKind;

#[derive(Clone, Debug, Default)]
pub struct TaskList {
    pub today: Vec<TaskView>,
    pub overdue: Vec<TaskView>,
    pub upcoming: Vec<TaskView>,
    /// 回访队列：全部 pending 按 due_date 升序（含 7 天以外的未来任务）。
    pub queue: Vec<TaskView>,
}

impl TaskList {
    /// 三个桶两两不相交的结构性保证：并集大小 == 各桶之和。
    pub fn is_disjoint(&self) -> bool {
        let all = self.today.len() + self.overdue.len() + self.upcoming.len();
        let mut seen = std::collections::HashSet::new();
        for t in self.today.iter().chain(&self.overdue).chain(&self.upcoming) {
            seen.insert(t.uuid.to_string());
        }
        seen.len() == all
    }
}

pub fn list(
    repo: &TaskRepo<'_>,
    today: Date,
    horizon_days: u32,
) -> Result<TaskList, crate::store::task::TaskError> {
    Ok(TaskList {
        today: repo.due_on(today)?,
        overdue: repo.overdue(today)?,
        upcoming: repo.upcoming(today, horizon_days)?,
        queue: repo.queue()?,
    })
}

/// 登记分支。**全项目唯一**的接通状态分派点。
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Branch {
    End,
    Next,
    Redial,
}

/// `end_after_visit` 只有医生显式选「结束随访」时为 true。
pub fn route(status: ConnectStatus, end_after_visit: bool) -> Branch {
    match status {
        ConnectStatus::Connected if end_after_visit => Branch::End,
        ConnectStatus::Connected => Branch::Next,
        // 未接通 / 号码错误 / 拒访：一律次日重拨。
        // 拒访不并入 End —— 医生可能过几天再劝一次；真正不再随访要医生显式选。
        _ => Branch::Redial,
    }
}

/// 表单可编辑字段。
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Field {
    Symptom,
    Adherence,
    NeedRevisit,
    Conclusion,
}

pub fn editable_fields(status: ConnectStatus) -> &'static [Field] {
    const ALL: [Field; 4] = [Field::Symptom, Field::Adherence, Field::NeedRevisit, Field::Conclusion];
    const NONE: [Field; 0] = [];
    if status.is_connected() {
        &ALL
    } else {
        &NONE
    }
}

#[derive(Clone, Debug)]
pub struct RecordDraft {
    pub task_uuid: crate::uuid::Uuid,
    pub contact_date: Date,
    pub channel: crate::store::record::Channel,
    pub connect_status: ConnectStatus,
    pub symptom: Option<String>,
    pub adherence: Option<String>,
    pub need_revisit: Option<bool>,
    pub feedback: Option<String>,
    /// 下次回访时间（医生显式填）。两种填法（日历 / 数字+单位）在界面层归一到这个日期。
    /// `None` = 按 FR-010 规则推算。
    pub next_visit: Option<Date>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DraftError {
    ClinicalFieldsNotApplicable,
    FeedbackRequired,
    FutureDate { raw: String },
    /// 下次回访时间早于本次回访日期。
    NextVisitBeforeContact { next: String, contact: String },
}

impl std::fmt::Display for DraftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DraftError::ClinicalFieldsNotApplicable => {
                write!(f, "未接通/号码错误/拒访不应填写临床字段")
            }
            DraftError::FeedbackRequired => write!(f, "已接通时必须填写回访结论"),
            DraftError::FutureDate { raw } => write!(f, "回访日期 {raw} 不能晚于今天"),
            DraftError::NextVisitBeforeContact { next, contact } => write!(
                f,
                "下次回访时间 {next} 不能早于本次回访日期 {contact}"
            ),
        }
    }
}

impl std::error::Error for DraftError {}

pub fn validate(d: &RecordDraft, today: Date) -> Result<(), DraftError> {
    if d.contact_date > today {
        return Err(DraftError::FutureDate { raw: d.contact_date.to_string() });
    }
    if let Some(nv) = d.next_visit {
        if nv < d.contact_date {
            return Err(DraftError::NextVisitBeforeContact {
                next: nv.to_string(),
                contact: d.contact_date.to_string(),
            });
        }
    }
    if !d.connect_status.is_connected() {
        let has_clinical = d.symptom.is_some()
            || d.adherence.is_some()
            || d.need_revisit.is_some()
            || d.feedback.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
        if has_clinical {
            return Err(DraftError::ClinicalFieldsNotApplicable);
        }
        return Ok(());
    }
    match d.feedback.as_deref() {
        Some(c) if !c.trim().is_empty() => Ok(()),
        _ => Err(DraftError::FeedbackRequired),
    }
}

impl RecordDraft {
    pub fn to_request(&self) -> RegisterRequest {
        RegisterRequest {
            task_uuid: self.task_uuid,
            contact_date: self.contact_date,
            channel: self.channel,
            connect_status: self.connect_status,
            symptom: self.symptom.clone(),
            adherence: self.adherence.clone(),
            need_revisit: self.need_revisit,
            feedback: self.feedback.clone(),
        }
    }
}

/// 保存结果里「下一次会是哪天」。
#[derive(Clone, Debug)]
pub struct NextInfo {
    pub due_date: Date,
    pub explain: String,
    pub branch: Branch,
}

/// 算出下一任务草案（不写库）。写库由 `store::record::register_followup` 一次完成。
pub fn plan_next(
    draft: &RecordDraft,
    prev_due: Date,
    next_seq: i32,
    next_kind: TaskKind,
    next_offset_days: i32,
    base_mode: crate::store::task::BaseMode,
    end_after_visit: bool,
) -> Option<NextInfo> {
    match route(draft.connect_status, end_after_visit) {
        Branch::End => None,
        Branch::Redial => {
            let nd: NextDraft = redial(draft.contact_date, next_seq, next_kind);
            Some(NextInfo { due_date: nd.due_date, explain: nd.explain, branch: Branch::Redial })
        }
        Branch::Next => {
            // 医生显式填的「下次回访时间」优先于推算（FR-010）。
            if let Some(nv) = draft.next_visit {
                return Some(NextInfo {
                    due_date: nv,
                    explain: format!("医生指定下次回访：{nv}"),
                    branch: Branch::Next,
                });
            }
            let base = match base_mode {
                crate::store::task::BaseMode::Plan => prev_due,
                crate::store::task::BaseMode::Actual => draft.contact_date,
            };
            let due = base.add_days(next_offset_days as i64);
            let caliber = match base_mode {
                crate::store::task::BaseMode::Plan => "按计划（上次应访日）",
                crate::store::task::BaseMode::Actual => "按实际（本次回访日）",
            };
            Some(NextInfo {
                due_date: due,
                explain: format!("{caliber}：基准 {base} + {next_offset_days} 天 = {due}"),
                branch: Branch::Next,
            })
        }
    }
}
