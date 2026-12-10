//! 排期引擎：到期日的**唯一**实现、任务生成、下一周期、改期、推导链。
//!
//! 对应 `SLICE-SCHED-02..05`。纯函数，不碰 IO、不读系统时钟（「今天」由调用方传入）。

use crate::date::Date;
use crate::store::task::{BaseMode, NewTask};
use crate::store::template::{TaskKind, TemplateNode};
use crate::uuid::Uuid;

/// 到期日的唯一计算入口。全项目不得有第二个 `base_date + offset` 的实现。
pub fn due_date(base_date: Date, offset_days: i32) -> Date {
    base_date.add_days(offset_days as i64)
}

#[derive(Clone, Debug)]
pub struct TaskFacts {
    pub base_date: Date,
    pub offset_days: i32,
    pub due_date: Date,
    pub base_mode: BaseMode,
    pub origin: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvariantBroken {
    pub expected: Date,
    pub actual: Date,
}

impl std::fmt::Display for InvariantBroken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "到期日与推导式不符：按 base_date + offset_days 应为 {}，库中是 {}",
            self.expected, self.actual
        )
    }
}

impl std::error::Error for InvariantBroken {}

/// 反向自证：用存下来的四要素重算，与库中的 due_date 比较。
///
/// **不读 template_node**：`offset_days` 在生成时已复制进 task，
/// 模板日后被改不影响既有任务的复算。
pub fn verify(t: &TaskFacts) -> Result<(), InvariantBroken> {
    let expected = due_date(t.base_date, t.offset_days);
    if expected == t.due_date {
        Ok(())
    } else {
        Err(InvariantBroken { expected, actual: t.due_date })
    }
}

/// 预览行，也是交给 M-STORE 的对象。`preview_id` 防止「预览一次、提交另算一次」。
#[derive(Clone, Debug)]
pub struct DraftTask {
    pub preview_id: Uuid,
    pub node_seq: i32,
    pub offset_days: i32,
    pub base_date: Date,
    pub base_mode: BaseMode,
    pub due_date: Date,
    pub task_kind: TaskKind,
    pub template_name: String,
    pub explain: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ScheduleError {
    NegativeInterval,
    IntervalTooLarge { days: i32 },
    /// 非接通状态不该走本函数（调用方必须先分派）。
    NotApplicable { reason: &'static str },
    NoNodes,
}

impl std::fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScheduleError::NegativeInterval => write!(f, "间隔不能为负"),
            ScheduleError::IntervalTooLarge { days } => write!(f, "间隔 {days} 天过大"),
            ScheduleError::NotApplicable { reason } => write!(f, "本函数不适用：{reason}"),
            ScheduleError::NoNodes => write!(f, "模板没有任何节点"),
        }
    }
}

impl std::error::Error for ScheduleError {}

/// 任务生成请求。
pub struct GenerateRequest<'a> {
    pub template_uuid: Uuid,
    pub template_name: &'a str,
    pub nodes: &'a [TemplateNode],
    pub visit_date: Date,
    /// 默认 = `visit_date`；可改（例如 Hp 根除后复查的基准是「治疗结束日」）。
    pub base_date: Option<Date>,
    /// 按 `node_seq` 逐条手工改到期日。
    pub overrides: Vec<(i32, Date)>,
}

/// 生成草稿。**不写库**。
///
/// 手工改过到期日的那条，`offset_days` 会**重算**为 `due - base_date`，
/// 以保住 `due_date == base_date + offset_days`（架构不变量 1）。
pub fn generate(req: &GenerateRequest<'_>) -> Result<Vec<DraftTask>, ScheduleError> {
    if req.nodes.is_empty() {
        return Err(ScheduleError::NoNodes);
    }
    let base = req.base_date.unwrap_or(req.visit_date);
    let mut out = Vec::with_capacity(req.nodes.len());
    for node in req.nodes {
        let override_due = req
            .overrides
            .iter()
            .find(|(seq, _)| *seq == node.seq)
            .map(|(_, d)| *d);
        let (offset_days, due, note) = match override_due {
            Some(d) => {
                let off = d.days_since(base) as i32;
                (off, d, "（手工调整）")
            }
            None => (node.offset_days, due_date(base, node.offset_days), ""),
        };
        out.push(DraftTask {
            preview_id: Uuid::new_v4(),
            node_seq: node.seq,
            offset_days,
            base_date: base,
            base_mode: BaseMode::Actual,
            due_date: due,
            task_kind: node.task_kind.clone(),
            template_name: req.template_name.to_string(),
            explain: format!("{} + {} 天 = {}{}", base, offset_days, due, note),
        });
    }
    out.sort_by_key(|d| d.node_seq);
    Ok(out)
}

impl DraftTask {
    /// 转成落库对象。**提交的必须就是预览过的那批对象**，不得重算。
    pub fn to_new_task(&self, visit_uuid: Uuid, template_uuid: Uuid) -> NewTask {
        NewTask {
            visit_uuid,
            template_uuid,
            template_name: self.template_name.clone(),
            node_seq: self.node_seq,
            offset_days: self.offset_days,
            base_date: self.base_date,
            base_mode: self.base_mode,
            due_date: self.due_date,
            task_kind: self.task_kind.clone(),
            origin: Some(format!("preview:{}", self.preview_id)),
        }
    }
}

/// 下一周期请求。调用方**必须先按 `connect_status` 分派**：
/// `Connected` 才调本函数，其余调 `redial`。
pub struct NextRequest<'a> {
    pub prev: &'a TaskFacts,
    pub contact_date: Date,
    pub next_node: &'a TemplateNode,
    pub base_mode: BaseMode,
}

#[derive(Clone, Debug)]
pub struct NextDraft {
    pub base_date: Date,
    pub offset_days: i32,
    pub due_date: Date,
    pub base_mode: BaseMode,
    pub node_seq: i32,
    pub task_kind: TaskKind,
    pub explain: String,
}

/// 下一任务的基准日：按计划 = 上次**应访日**；按实际 = 本次**实际**回访日。
pub fn next_task(req: &NextRequest<'_>) -> Result<NextDraft, ScheduleError> {
    let base = match req.base_mode {
        BaseMode::Plan => req.prev.due_date,
        BaseMode::Actual => req.contact_date,
    };
    let offset = req.next_node.offset_days;
    let due = due_date(base, offset);
    let caliber = match req.base_mode {
        BaseMode::Plan => "按计划（上次应访日）",
        BaseMode::Actual => "按实际（本次回访日）",
    };
    Ok(NextDraft {
        base_date: base,
        offset_days: offset,
        due_date: due,
        base_mode: req.base_mode,
        node_seq: req.next_node.seq,
        task_kind: req.next_node.task_kind.clone(),
        explain: format!("{}：基准 {} + {} 天 = {}", caliber, base, offset, due),
    })
}

/// 未接通 / 号码错误 / 拒访：固定次日重拨，与模板间隔无关。
pub fn redial(contact_date: Date, node_seq: i32, task_kind: TaskKind) -> NextDraft {
    NextDraft {
        base_date: contact_date,
        offset_days: 1,
        due_date: contact_date.add_days(1),
        base_mode: BaseMode::Actual,
        node_seq,
        task_kind,
        explain: format!("未接通：次日重拨（{} + 1 天）", contact_date),
    }
}

/// 改期草稿：重设 `base_date` 以保等式，原值另存。
#[derive(Clone, Debug)]
pub struct RescheduleDraft {
    pub new_base_date: Date,
    pub new_due: Date,
    pub original_date: Date,
}

pub fn reschedule(task: &TaskFacts, new_due: Date) -> RescheduleDraft {
    RescheduleDraft {
        new_base_date: new_due.add_days(-(task.offset_days as i64)),
        new_due,
        original_date: task.due_date,
    }
}

/// 推导链：一条能把「日期怎么来的」讲清的自足记录。
#[derive(Clone, Debug)]
pub struct RescheduleRow {
    pub original_date: Date,
    pub new_date: Date,
    pub reason: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Explanation {
    pub template_name: String,
    pub node_seq: i32,
    pub base_date: Date,
    pub offset_days: i32,
    pub due_date: Date,
    pub base_mode: BaseMode,
    pub reschedules: Vec<RescheduleRow>,
    pub rendered: String,
}

pub fn explain(task: &TaskFacts, template_name: &str, node_seq: i32, rows: &[RescheduleRow]) -> Explanation {
    let mut rendered = format!(
        "{} 节点{}：{} + {} 天 = {}（{}）",
        template_name,
        node_seq,
        task.base_date,
        task.offset_days,
        task.due_date,
        match task.base_mode {
            BaseMode::Plan => "按计划",
            BaseMode::Actual => "按实际",
        }
    );
    for r in rows {
        rendered.push_str(&format!(
            " → 改期 {} → {}{}",
            r.original_date,
            r.new_date,
            r.reason
                .as_ref()
                .map(|x| format!("（{}）", x))
                .unwrap_or_default()
        ));
    }
    Explanation {
        template_name: template_name.to_string(),
        node_seq,
        base_date: task.base_date,
        offset_days: task.offset_days,
        due_date: task.due_date,
        base_mode: task.base_mode,
        reschedules: rows.to_vec(),
        rendered,
    }
}
