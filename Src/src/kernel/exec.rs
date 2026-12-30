use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::model::{ExecReport, Plan, PlanStep, Role, StepOp};
use crate::api::{self, CourseKind, CourseQuery, School, Session, TeachingClass, VolunteerItem};
use crate::phase::{self, SelectPhase};

const TRANSIENT_LIMIT: Duration = Duration::from_secs(90);
const RETRY_WAIT: Duration = Duration::from_millis(120);

pub fn execute_rush(
    school: &School,
    session: &Session,
    plan: &Plan,
    offset_ms: i64,
    open_at_ms: i64,
) -> ExecReport {
    execute_with(
        school,
        session,
        plan,
        Pace::Rush {
            offset_ms,
            deadline_ms: open_at_ms + 10_000,
            ignore_conflict: false,
        },
    )
}

pub fn execute(school: &School, session: &Session, plan: &Plan) -> ExecReport {
    execute_with(school, session, plan, Pace::Normal)
}

pub fn execute_watch(school: &School, session: &Session, plan: &Plan) -> ExecReport {
    let (school, session) = live_session(school, session);
    execute_with(&school, &session, plan, Pace::Watch)
}

pub fn execute_rush_quick(
    school: &School,
    session: &Session,
    plan: &Plan,
    offset_ms: i64,
    open_at_ms: i64,
) -> ExecReport {
    let mut log = Vec::new();
    if !plan.success {
        return ExecReport {
            ok: false,
            message: if plan.error.is_empty() {
                "计划不可执行".to_string()
            } else {
                plan.error.clone()
            },
            log,
        };
    }
    let mut plan = plan.clone();
    if let Err(err) = bind_plan_kinds(&mut plan) {
        return ExecReport {
            ok: false,
            message: err,
            log,
        };
    }
    let pace = Pace::Rush {
        offset_ms,
        deadline_ms: open_at_ms + 10_000,
        ignore_conflict: true,
    };
    let drops: Vec<String> = plan
        .steps
        .iter()
        .filter(|step| step.op == StepOp::Delete)
        .map(|step| step.teaching_class_id.clone())
        .collect();
    let adds: Vec<String> = plan
        .steps
        .iter()
        .filter(|step| step.op == StepOp::Add)
        .map(|step| step.teaching_class_id.clone())
        .collect();
    let add_ok = AtomicBool::new(adds.is_empty());
    let drop_err = Mutex::new(None::<String>);
    let add_err = Mutex::new(None::<String>);
    let stop = crate::kernel::job_stop_flag();
    thread::scope(|scope| {
        for teaching_class_id in &drops {
            let drop_err = &drop_err;
            let stop = stop.clone();
            scope.spawn(|| {
                crate::kernel::with_job_stop(stop, || {
                    if let Err(err) = kernel_drop(school, session, teaching_class_id, pace)
                        && let Ok(mut slot) = drop_err.lock()
                        && slot.is_none()
                    {
                        *slot = Some(err);
                    }
                });
            });
        }
        for teaching_class_id in &adds {
            let add_err = &add_err;
            let add_ok = &add_ok;
            let plan = &plan;
            let adds = &adds;
            let stop = stop.clone();
            scope.spawn(|| {
                crate::kernel::with_job_stop(stop, || {
                    match add_class(school, session, plan, teaching_class_id, pace) {
                        Ok(()) => {}
                        Err(err) => {
                            if let Ok(mut slot) = add_err.lock()
                                && slot.is_none()
                            {
                                *slot = Some(err);
                            }
                        }
                    }
                    let held = crate::kernel::snapshot_ids(school, session);
                    if adds
                        .iter()
                        .all(|id| held.iter().any(|item| item.eq_ignore_ascii_case(id)))
                    {
                        add_ok.store(true, Ordering::SeqCst);
                    }
                });
            });
        }
        if !adds.is_empty() {
            let add_ok = &add_ok;
            let adds = &adds;
            let stop = stop.clone();
            scope.spawn(move || {
                while !pace.expired()
                    && !stop.load(Ordering::SeqCst)
                    && !add_ok.load(Ordering::SeqCst)
                {
                    let held = crate::kernel::cached_ids().unwrap_or_default();
                    if !held.is_empty()
                        && adds
                            .iter()
                            .all(|id| held.iter().any(|item| item.eq_ignore_ascii_case(id)))
                    {
                        add_ok.store(true, Ordering::SeqCst);
                        stop.store(true, Ordering::SeqCst);
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            });
        }
    });
    stop.store(false, Ordering::SeqCst);
    let held = crate::kernel::snapshot_ids(school, session);
    let adds_done = adds
        .iter()
        .all(|id| held.iter().any(|item| item.eq_ignore_ascii_case(id)));
    let drops_done = drops
        .iter()
        .all(|id| !held.iter().any(|item| item.eq_ignore_ascii_case(id)));
    if !drops.is_empty() {
        log.push(format!("退课并行提交: {}", drops.join(", ")));
    }
    if !adds.is_empty() {
        log.push(format!("选课并行提交: {}", adds.join(", ")));
    }
    if (adds.is_empty() || adds_done) && (drops.is_empty() || drops_done) {
        return ExecReport {
            ok: true,
            message: format!("{} 执行完成", plan.name),
            log,
        };
    }
    let message = add_err
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .or_else(|| drop_err.lock().ok().and_then(|guard| guard.clone()))
        .unwrap_or_else(|| {
            if adds.is_empty() {
                "截止前仍未确认已退".to_string()
            } else {
                "截止前仍未确认已选".to_string()
            }
        });
    ExecReport {
        ok: false,
        message,
        log,
    }
}

#[derive(Clone, Copy)]
enum Pace {
    Normal,
    Watch,
    Rush {
        offset_ms: i64,
        deadline_ms: i64,
        ignore_conflict: bool,
    },
}

impl Pace {
    fn retry_wait(self) -> Duration {
        match self {
            Self::Normal | Self::Watch => RETRY_WAIT,
            Self::Rush { .. } => Duration::from_millis(50),
        }
    }

    fn expired(self) -> bool {
        match self {
            Self::Normal | Self::Watch => false,
            Self::Rush {
                offset_ms,
                deadline_ms,
                ..
            } => local_ms() + offset_ms > deadline_ms,
        }
    }

    fn rush(self) -> bool {
        matches!(self, Self::Rush { .. })
    }

    fn watch(self) -> bool {
        matches!(self, Self::Watch)
    }

    fn ignore_conflict(self) -> bool {
        matches!(
            self,
            Self::Rush {
                ignore_conflict: true,
                ..
            }
        )
    }

    fn offset_ms(self) -> i64 {
        match self {
            Self::Normal | Self::Watch => 0,
            Self::Rush { offset_ms, .. } => offset_ms,
        }
    }

    fn deadline_ms(self) -> Option<i64> {
        match self {
            Self::Normal | Self::Watch => None,
            Self::Rush { deadline_ms, .. } => Some(deadline_ms),
        }
    }
}

pub fn bind_plan_kinds(plan: &mut Plan) -> Result<(), String> {
    resolve_plan_kinds(plan);
    let add_ids: Vec<String> = plan
        .steps
        .iter()
        .filter(|step| step.op == StepOp::Add)
        .map(|step| step.teaching_class_id.clone())
        .collect();
    for id in add_ids {
        let Some(node) = plan
            .topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
        else {
            return Err(format!("{id} 缺少选课节点"));
        };
        if node.course_number.trim().is_empty() && node.group.trim().is_empty() {
            return Err(format!("{id} 缺少课程编号, 请粘贴或填写"));
        }
        if !node.kind_resolved || !node.kind.can_add() {
            return Err(format!("{id} 缺少课程类型, 请粘贴或填写"));
        }
    }
    Ok(())
}

fn resolve_plan_kinds(plan: &mut Plan) {
    for node in &mut plan.topology.nodes {
        if node.kind_resolved && node.kind.can_add() {
            continue;
        }
        let number = if node.course_number.trim().is_empty() {
            node.group.trim()
        } else {
            node.course_number.trim()
        };
        if let Some(kind) = crate::store::kind_for_course(number) {
            node.kind = kind;
            node.kind_resolved = kind.can_add();
        }
    }
}

pub fn needs_kind_bind(plan: &Plan) -> bool {
    plan.steps.iter().any(|step| {
        step.op == StepOp::Add
            && plan
                .topology
                .nodes
                .iter()
                .find(|node| node.teaching_class_id == step.teaching_class_id)
                .is_none_or(|node| !node.kind_resolved || !node.kind.can_add())
    })
}

fn execute_with(school: &School, session: &Session, plan: &Plan, pace: Pace) -> ExecReport {
    let mut owned = plan.clone();
    resolve_plan_kinds(&mut owned);
    let plan = &owned;
    let mut log = Vec::new();
    if !plan.success {
        return ExecReport {
            ok: false,
            message: if plan.error.is_empty() {
                "计划不可执行".to_string()
            } else {
                plan.error.clone()
            },
            log,
        };
    }
    if plan.steps.is_empty() {
        return ExecReport {
            ok: true,
            message: format!("{} 无需改动", plan.name),
            log,
        };
    }
    if !pace.rush() && !phase::batch_started(&session.student) {
        return ExecReport {
            ok: false,
            message: "当前轮次不可选".to_string(),
            log,
        };
    }
    if SelectPhase::of(&session.student) == SelectPhase::Preselect
        && plan.steps.iter().any(|step| step.op == StepOp::Delete)
    {
        log.push("预选阶段退选的是志愿, 抽签前仍可再改".to_string());
    }

    let mut plan = plan.clone();
    if let Err(err) = bind_plan_kinds(&mut plan) {
        return ExecReport {
            ok: false,
            message: err,
            log,
        };
    }
    let plan = &plan;

    let mut held = match snapshot_start(school, session, plan, pace) {
        Ok(ids) => ids,
        Err(_) if pace.rush() => crate::kernel::cached_ids().unwrap_or_default(),
        Err(err) => {
            return ExecReport {
                ok: false,
                message: format!("读取当前课表失败: {err}"),
                log,
            };
        }
    };
    for (index, step) in plan.steps.iter().enumerate() {
        if stopped() {
            return ExecReport {
                ok: false,
                message: "任务已停止".to_string(),
                log,
            };
        }
        match run_step(school, session, plan, step, &mut held, &mut log, pace) {
            Ok(()) => {}
            Err(err) => {
                log.push(format!("第 {} 步失败: {err}", index + 1));
                if stopped() || err.contains("任务已停止") {
                    return ExecReport {
                        ok: false,
                        message: "任务已停止".to_string(),
                        log,
                    };
                }
                if step.op == StepOp::Add {
                    match try_failover(school, session, plan, step, &mut held, &mut log, pace) {
                        Failover::Grab => continue,
                        Failover::Safe(id) => {
                            return ExecReport {
                                ok: false,
                                message: format!(
                                    "{err}; 主选失败, 已落到回退或原课 {id}, 不再追最高志愿"
                                ),
                                log,
                            };
                        }
                        Failover::None => {}
                    }
                }
                let recovered = rollback(school, session, plan, &mut log, pace);
                return ExecReport {
                    ok: false,
                    message: if recovered {
                        format!("{err}; 已尽量回退到原课或回退课")
                    } else {
                        format!("{err}; 回退未完全成功")
                    },
                    log,
                };
            }
        }
    }
    ExecReport {
        ok: true,
        message: format!("{} 执行完成", plan.name),
        log,
    }
}

pub fn check_ready(
    school: &School,
    session: &Session,
    plan: &Plan,
    require_capacity: bool,
    require_conflict: bool,
) -> Result<(), String> {
    if !plan.success {
        return Err(if plan.error.is_empty() {
            "计划不可执行".to_string()
        } else {
            plan.error.clone()
        });
    }
    if !phase::batch_started(&session.student) {
        return Err("选课尚未开放".to_string());
    }
    let held = snapshot_retry(school, session, Pace::Watch)?;
    let drop_and_add = plan.steps.iter().any(|step| step.op == StepOp::Delete)
        && plan.steps.iter().any(|step| step.op == StepOp::Add);
    if SelectPhase::of(&session.student) == SelectPhase::Direct
        && (require_capacity || drop_and_add)
    {
        for id in grab_ids(plan) {
            if held.iter().any(|item| item == &id) {
                continue;
            }
            if !class_free_retry(school, session, &id, Pace::Watch)? {
                return Err(format!("{id} 当前已满"));
            }
        }
    }
    if require_conflict || drop_and_add {
        let selected = phase::selected(school, &session.student, &session.token)?;
        let ids: Vec<String> = if drop_and_add {
            plan.steps
                .iter()
                .filter(|step| step.op == StepOp::Add)
                .map(|step| step.teaching_class_id.clone())
                .collect()
        } else {
            plan.target.clone()
        };
        for id in ids {
            if held.iter().any(|item| item == &id) {
                continue;
            }
            ensure_add_conflict(school, session, plan, &selected, &id)?;
        }
    }
    Ok(())
}

enum Failover {
    Grab,
    Safe(String),
    None,
}

fn run_step(
    school: &School,
    session: &Session,
    plan: &Plan,
    step: &PlanStep,
    held: &mut Vec<String>,
    log: &mut Vec<String>,
    pace: Pace,
) -> Result<(), String> {
    match step.op {
        StepOp::Check => {
            if held.iter().any(|id| id == &step.teaching_class_id) {
                log.push(format!("{} 已在课表, 跳过检查", step.teaching_class_id));
                return Ok(());
            }
            if !pace.rush() {
                ensure_add_ready(school, session, plan, held, &step.teaching_class_id, pace)?;
            }
            log.push(step.note.clone());
            Ok(())
        }
        StepOp::Delete => {
            if !pace.rush() && !held.iter().any(|id| id == &step.teaching_class_id) {
                log.push(format!("{} 已不在课表, 跳过退课", step.teaching_class_id));
                return Ok(());
            }
            if !pace.rush() {
                recheck_before_delete(school, session, plan, held, pace)?;
            }
            kernel_drop(school, session, &step.teaching_class_id, pace)?;
            refresh_held(
                school,
                session,
                held,
                None,
                Some(&step.teaching_class_id),
                pace,
            );
            log.push(step.note.clone());
            Ok(())
        }
        StepOp::Add => {
            if !pace.rush() && held.iter().any(|id| id == &step.teaching_class_id) {
                log.push(format!("{} 已在课表, 跳过选课", step.teaching_class_id));
                return Ok(());
            }
            add_class(school, session, plan, &step.teaching_class_id, pace)?;
            refresh_held(
                school,
                session,
                held,
                Some(&step.teaching_class_id),
                None,
                pace,
            );
            log.push(step.note.clone());
            Ok(())
        }
    }
}

fn try_failover(
    school: &School,
    session: &Session,
    plan: &Plan,
    step: &PlanStep,
    held: &mut Vec<String>,
    log: &mut Vec<String>,
    pace: Pace,
) -> Failover {
    for alt in &step.failover {
        if held.iter().any(|id| id == &alt.teaching_class_id) {
            return match role_of(plan, &alt.teaching_class_id) {
                Role::Grab => Failover::Grab,
                Role::Fallback | Role::Restore => Failover::Safe(alt.teaching_class_id.clone()),
            };
        }
        log.push(format!("尝试 {}", alt.note));
        if add_class(school, session, plan, &alt.teaching_class_id, pace).is_ok() {
            refresh_held(
                school,
                session,
                held,
                Some(&alt.teaching_class_id),
                None,
                pace,
            );
            log.push(format!("{} 成功", alt.note));
            return match role_of(plan, &alt.teaching_class_id) {
                Role::Grab => Failover::Grab,
                Role::Fallback | Role::Restore => Failover::Safe(alt.teaching_class_id.clone()),
            };
        }
    }
    Failover::None
}

fn rollback(
    school: &School,
    session: &Session,
    plan: &Plan,
    log: &mut Vec<String>,
    pace: Pace,
) -> bool {
    let scope: Vec<String> = plan
        .topology
        .nodes
        .iter()
        .map(|node| node.teaching_class_id.clone())
        .collect();
    let original: Vec<String> = plan
        .topology
        .nodes
        .iter()
        .filter(|node| node.selected)
        .map(|node| node.teaching_class_id.clone())
        .collect();
    let mut ok = true;
    let held = match snapshot_retry(school, session, pace) {
        Ok(ids) => ids,
        Err(err) => {
            log.push(format!("回退前读取课表失败: {err}"));
            return false;
        }
    };
    for id in &held {
        if !scope.iter().any(|item| item == id) {
            continue;
        }
        if original.iter().any(|item| item == id) {
            continue;
        }
        match kernel_drop(school, session, id, pace) {
            Ok(_) => log.push(format!("回退撤掉新班 {id}")),
            Err(err) => {
                ok = false;
                log.push(format!("回退撤班失败 {id}: {err}"));
            }
        }
    }

    let mut now = snapshot_retry(school, session, pace).unwrap_or_else(|_| held.clone());
    for id in &original {
        if now.iter().any(|item| item == id) {
            continue;
        }
        match add_class(school, session, plan, id, pace) {
            Ok(()) => {
                log.push(format!("恢复原课 {id}"));
                now.push(id.clone());
            }
            Err(err) => {
                log.push(format!("恢复原课 {id} 失败: {err}"));
                if restore_fallback(school, session, plan, id, &mut now, log, pace) {
                    log.push(format!("原课 {id} 改用回退课"));
                } else {
                    ok = false;
                }
            }
        }
    }
    ok
}

fn restore_fallback(
    school: &School,
    session: &Session,
    plan: &Plan,
    original: &str,
    now: &mut Vec<String>,
    log: &mut Vec<String>,
    pace: Pace,
) -> bool {
    let group = plan
        .topology
        .nodes
        .iter()
        .find(|node| node.teaching_class_id == original)
        .map(|node| node.group.clone())
        .unwrap_or_else(|| original.to_string());
    let mut fallbacks: Vec<_> = plan
        .topology
        .nodes
        .iter()
        .filter(|node| {
            node.group == group && role_of(plan, &node.teaching_class_id) == Role::Fallback
        })
        .collect();
    fallbacks.sort_by_key(|left| left.rank);
    for node in fallbacks {
        if now.iter().any(|id| id == &node.teaching_class_id) {
            return true;
        }
        if add_class(school, session, plan, &node.teaching_class_id, pace).is_ok() {
            now.push(node.teaching_class_id.clone());
            log.push(format!("稳妥恢复回退 {}", node.teaching_class_id));
            return true;
        }
    }
    false
}

fn recheck_before_delete(
    school: &School,
    session: &Session,
    plan: &Plan,
    held: &[String],
    pace: Pace,
) -> Result<(), String> {
    let adds: Vec<String> = plan
        .steps
        .iter()
        .filter(|step| step.op == StepOp::Add)
        .map(|step| step.teaching_class_id.clone())
        .collect();
    if adds.is_empty() {
        return Ok(());
    }
    for id in adds {
        if held.iter().any(|item| item == &id) {
            continue;
        }
        ensure_add_ready(school, session, plan, held, &id, pace).map_err(|err| {
            if err.contains("不能退课") {
                err
            } else {
                format!("{id} 尚不可选, 不能退课: {err}")
            }
        })?;
    }
    Ok(())
}

fn ensure_add_ready(
    school: &School,
    session: &Session,
    plan: &Plan,
    held: &[String],
    teaching_class_id: &str,
    pace: Pace,
) -> Result<(), String> {
    if held.iter().any(|id| id == teaching_class_id) {
        return Ok(());
    }
    if SelectPhase::of(&session.student) == SelectPhase::Direct {
        wait_free(school, session, teaching_class_id, pace)?;
    }
    let selected = phase::selected(school, &session.student, &session.token)?;
    ensure_add_conflict(school, session, plan, &selected, teaching_class_id)?;
    match school.can_choose(&session.student, &session.token, teaching_class_id) {
        Ok(()) => Ok(()),
        Err(err) if api::session_expired(&err) => Err(err),
        Err(err)
            if err.contains("冲突")
                && add_conflict_allowed(school, session, plan, &selected, teaching_class_id)? =>
        {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn ensure_add_conflict(
    school: &School,
    session: &Session,
    plan: &Plan,
    selected: &[VolunteerItem],
    teaching_class_id: &str,
) -> Result<(), String> {
    if add_conflict_allowed(school, session, plan, selected, teaching_class_id)? {
        Ok(())
    } else {
        Err(format!("{teaching_class_id} 当前冲突"))
    }
}

fn add_conflict_allowed(
    school: &School,
    session: &Session,
    plan: &Plan,
    selected: &[VolunteerItem],
    teaching_class_id: &str,
) -> Result<bool, String> {
    let class = lookup_class(school, session, plan, selected, teaching_class_id)?;
    if !class.conflict {
        return Ok(true);
    }
    let add_number = class_course_number(plan, selected, &class, teaching_class_id);
    let drop_ids = planned_drop_ids(plan);
    let same_course_drop = drop_ids.iter().any(|drop_id| {
        let drop_number = held_course_number(plan, selected, drop_id);
        !add_number.is_empty() && add_number == drop_number
    });
    if !same_course_drop {
        return Ok(false);
    }
    Ok(!has_other_conflict(
        &class,
        selected,
        &drop_ids,
        &add_number,
    ))
}

fn has_other_conflict(
    class: &TeachingClass,
    selected: &[VolunteerItem],
    drop_ids: &[String],
    add_number: &str,
) -> bool {
    let allowed: Vec<&VolunteerItem> = selected
        .iter()
        .filter(|item| drop_ids.iter().any(|id| id == &item.teaching_class_id))
        .collect();
    let items = conflict_desc_items(&class.conflict_desc);
    if !items.is_empty() {
        return items.iter().any(|(name, index)| {
            let drop_hit = allowed
                .iter()
                .any(|item| conflict_item_matches(item, name, index));
            let self_hit = conflict_class_matches(class, name, index);
            !drop_hit && !self_hit
        });
    }
    selected.iter().any(|item| {
        if drop_ids.iter().any(|id| id == &item.teaching_class_id) {
            return false;
        }
        if !add_number.is_empty() && item.course_number == add_number {
            return true;
        }
        places_overlap(&class.place, &item.place)
    })
}

fn conflict_item_matches(item: &VolunteerItem, name: &str, index: &str) -> bool {
    conflict_fields_match(
        &item.course_name,
        &item.course_number,
        &item.course_index,
        name,
        index,
    )
}

fn conflict_class_matches(class: &TeachingClass, name: &str, index: &str) -> bool {
    conflict_fields_match(
        &class.course_name,
        &class.course_number,
        &class.course_index,
        name,
        index,
    )
}

fn conflict_fields_match(
    course_name: &str,
    course_number: &str,
    course_index: &str,
    name: &str,
    index: &str,
) -> bool {
    let name_ok = course_name.trim() == name.trim()
        || course_number.trim() == name.trim()
        || (!course_name.trim().is_empty() && name.contains(course_name.trim()));
    if !name_ok {
        return false;
    }
    index.trim().is_empty()
        || course_index.trim().is_empty()
        || course_index.trim() == index.trim()
}

fn conflict_desc_items(desc: &str) -> Vec<(String, String)> {
    let mut items = Vec::new();
    let mut rest = desc;
    while let Some(start) = rest.find('[') {
        rest = &rest[start..];
        let Some((name, after_name)) = take_bracket(rest) else {
            break;
        };
        let Some((index, after_index)) = take_bracket(after_name.trim_start()) else {
            rest = after_name;
            continue;
        };
        items.push((name.to_string(), index.to_string()));
        let after_index = after_index.trim_start();
        let after_label = after_index
            .strip_prefix("上课时间")
            .unwrap_or(after_index)
            .trim_start();
        if let Some((_, after_time)) = take_bracket(after_label) {
            rest = after_time;
        } else {
            rest = after_index;
        }
    }
    items
}

fn take_bracket(input: &str) -> Option<(&str, &str)> {
    let input = input.strip_prefix('[')?;
    let end = input.find(']')?;
    Some((&input[..end], &input[end + 1..]))
}

fn places_overlap(left: &str, right: &str) -> bool {
    let left = crate::kernel::parse_meetings(left);
    let right = crate::kernel::parse_meetings(right);
    left.iter().any(|(day, begin, end)| {
        right.iter().any(|(other_day, other_begin, other_end)| {
            day == other_day && begin <= other_end && other_begin <= end
        })
    })
}

fn planned_drop_ids(plan: &Plan) -> Vec<String> {
    plan.steps
        .iter()
        .filter(|step| step.op == StepOp::Delete)
        .map(|step| step.teaching_class_id.clone())
        .collect()
}

fn class_course_number(
    plan: &Plan,
    selected: &[VolunteerItem],
    class: &TeachingClass,
    teaching_class_id: &str,
) -> String {
    if !class.course_number.trim().is_empty() {
        return class.course_number.trim().to_string();
    }
    held_course_number(plan, selected, teaching_class_id)
}

fn held_course_number(plan: &Plan, selected: &[VolunteerItem], teaching_class_id: &str) -> String {
    if let Some(item) = selected
        .iter()
        .find(|item| item.teaching_class_id == teaching_class_id)
        && !item.course_number.trim().is_empty()
    {
        return item.course_number.trim().to_string();
    }
    plan.topology
        .nodes
        .iter()
        .find(|node| node.teaching_class_id == teaching_class_id)
        .map(|node| {
            if node.course_number.trim().is_empty() {
                node.group.trim().to_string()
            } else {
                node.course_number.trim().to_string()
            }
        })
        .unwrap_or_default()
}

fn lookup_class(
    school: &School,
    session: &Session,
    plan: &Plan,
    selected: &[VolunteerItem],
    teaching_class_id: &str,
) -> Result<TeachingClass, String> {
    let kind = plan
        .topology
        .nodes
        .iter()
        .find(|node| node.teaching_class_id == teaching_class_id)
        .map(|node| node.kind)
        .filter(|kind| kind.can_add())
        .or_else(|| {
            let number = held_course_number(plan, selected, teaching_class_id);
            crate::store::kind_for_course(&number).filter(|kind| kind.can_add())
        })
        .ok_or_else(|| format!("{teaching_class_id} 缺少课程类型, 无法查询冲突"))?;
    let number = held_course_number(plan, selected, teaching_class_id);
    for keyword in [number.as_str(), teaching_class_id] {
        if keyword.trim().is_empty() {
            continue;
        }
        let query = CourseQuery {
            kind,
            keyword: keyword.to_string(),
            conflict: "2".to_string(),
            capacity: "2".to_string(),
            ..CourseQuery::default()
        };
        let page = school.all_courses(&session.student, &session.token, &query)?;
        if let Some(class) = page
            .courses
            .iter()
            .flat_map(|course| course.classes.iter())
            .find(|class| class.id == teaching_class_id)
        {
            return Ok(class.clone());
        }
    }
    Err(format!("没有查到教学班 {teaching_class_id} 的冲突信息"))
}

fn wait_free(
    school: &School,
    session: &Session,
    teaching_class_id: &str,
    pace: Pace,
) -> Result<(), String> {
    let started = Instant::now();
    let budget = wait_budget(pace);
    loop {
        if stopped() {
            return Err("任务已停止".to_string());
        }
        match school.class_free(&session.student, &session.token, teaching_class_id) {
            Ok(true) => return Ok(()),
            Ok(false) if pace.watch() => {
                return Err(format!("{teaching_class_id} 当前已满"));
            }
            Ok(false) if !pace.expired() && started.elapsed() < budget => {
                thread::sleep(pace.retry_wait());
            }
            Ok(false) => return Err(format!("{teaching_class_id} 已满, 不能开始退课")),
            Err(err) if api::session_expired(&err) => return Err(err),
            Err(err)
                if (api::retryable(&err) || api::inconclusive(&err))
                    && !pace.expired()
                    && started.elapsed() < budget =>
            {
                thread::sleep(pace.retry_wait());
            }
            Err(err) => return Err(err),
        }
    }
}

fn add_class(
    school: &School,
    session: &Session,
    plan: &Plan,
    teaching_class_id: &str,
    pace: Pace,
) -> Result<(), String> {
    if !pace.rush() && holds_now(school, session, teaching_class_id, pace) {
        return Ok(());
    }
    let node = plan
        .topology
        .nodes
        .iter()
        .find(|node| node.teaching_class_id == teaching_class_id);
    let kind = match node {
        Some(node) if node.kind_resolved && node.kind.can_add() => node.kind,
        Some(node) => {
            let number = if node.course_number.trim().is_empty() {
                node.group.trim()
            } else {
                node.course_number.trim()
            };
            crate::store::kind_for_course(number)
                .filter(|kind| kind.can_add())
                .ok_or_else(|| format!("{teaching_class_id} 缺少课程类型, 请粘贴或填写"))?
        }
        None => return Err(format!("{teaching_class_id} 缺少课程类型, 请粘贴或填写")),
    };
    let preset_test = match node {
        Some(node) if node.has_test && !node.test_teaching_class_id.is_empty() => {
            Some(node.test_teaching_class_id.clone())
        }
        _ => None,
    };
    let need_test = node.is_some_and(|node| node.has_test);
    let started = Instant::now();
    let mut last_err = String::new();
    if pace.rush() {
        let test_id = loop {
            if let Some(id) = preset_test.clone() {
                break Some(id);
            }
            if !need_test {
                break None;
            }
            match school.pick_test_class(&session.student, &session.token, kind, teaching_class_id)
            {
                Ok(id) => break id,
                Err(err) if api::session_expired(&err) || pace.expired() => return Err(err),
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        };
        let conflict_retry = pace.ignore_conflict();
        return crate::kernel::operate(crate::kernel::OperateReq {
            school,
            session,
            add: true,
            teaching_class_id,
            kind,
            test_teaching_class_id: test_id.as_deref(),
            deadline_ms: pace.deadline_ms(),
            offset_ms: pace.offset_ms(),
            conflict_retry,
        });
    }
    if pace.watch() {
        return watch_add(
            school,
            session,
            teaching_class_id,
            kind,
            preset_test,
            need_test,
            pace,
        );
    }
    loop {
        if stopped() {
            return Err("任务已停止".to_string());
        }
        if !api::not_open(&last_err) && holds_now(school, session, teaching_class_id, pace) {
            return Ok(());
        }
        if pace.expired() {
            for _ in 0..6 {
                if holds_now(school, session, teaching_class_id, pace) {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(150));
            }
            return Err(if last_err.is_empty() {
                "超过开放时间 10 秒, 停止抢课".to_string()
            } else {
                format!("超过开放时间 10 秒, 停止抢课: {last_err}")
            });
        }
        let test_id = if let Some(id) = preset_test.clone() {
            Some(id)
        } else if need_test {
            match school.pick_test_class(&session.student, &session.token, kind, teaching_class_id)
            {
                Ok(id) => id,
                Err(err) if keep_trying(&err, pace, started) => {
                    last_err = err;
                    thread::sleep(pace.retry_wait());
                    continue;
                }
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let result = school.kernel_add(
            &session.student,
            &session.token,
            kind,
            teaching_class_id,
            test_id.as_deref(),
        );
        match result {
            Ok(_) => return Ok(()),
            Err(err) if api::already_held(&err) => {
                if holds_now(school, session, teaching_class_id, pace) {
                    return Ok(());
                }
                return Err("已选同课其他教学班, 请先退旧班".to_string());
            }
            Err(err) => {
                if holds_now(school, session, teaching_class_id, pace) {
                    return Ok(());
                }
                if api::fatal(&err) {
                    return Err(err);
                }
                last_err = err.clone();
                if api::processing(&err) {
                    if wait_held(school, session, teaching_class_id, pace) {
                        return Ok(());
                    }
                    if keep_trying(&err, pace, started) {
                        continue;
                    }
                    return Err(err);
                }
                if keep_trying(&err, pace, started) {
                    thread::sleep(pace.retry_wait());
                    continue;
                }
                return Err(err);
            }
        }
    }
}

fn kernel_drop(
    school: &School,
    session: &Session,
    teaching_class_id: &str,
    pace: Pace,
) -> Result<String, String> {
    if !pace.rush() && dropped_now(school, session, teaching_class_id, pace) {
        return Ok("已不在课表".to_string());
    }
    let started = Instant::now();
    let mut last_err = String::new();
    if pace.rush() {
        crate::kernel::operate(crate::kernel::OperateReq {
            school,
            session,
            add: false,
            teaching_class_id,
            kind: crate::api::CourseKind::Recommend,
            test_teaching_class_id: None,
            deadline_ms: pace.deadline_ms(),
            offset_ms: pace.offset_ms(),
            conflict_retry: false,
        })?;
        return Ok("已不在课表".to_string());
    }
    if pace.watch() {
        return watch_drop(school, session, teaching_class_id, pace);
    }
    loop {
        if stopped() {
            return Err("任务已停止".to_string());
        }
        if !api::not_open(&last_err) && dropped_now(school, session, teaching_class_id, pace) {
            return Ok("已不在课表".to_string());
        }
        if pace.expired() {
            for _ in 0..6 {
                if dropped_now(school, session, teaching_class_id, pace) {
                    return Ok("已不在课表".to_string());
                }
                thread::sleep(Duration::from_millis(150));
            }
            return Err(if last_err.is_empty() {
                "超过开放时间 10 秒, 停止抢课".to_string()
            } else {
                format!("超过开放时间 10 秒, 停止抢课: {last_err}")
            });
        }
        let result = if pace.rush() {
            school.rush_drop(&session.student, &session.token, teaching_class_id)
        } else {
            school.delete_volunteer(
                &session.student,
                &session.token,
                teaching_class_id,
                phase::SelectPhase::of(&session.student).drop_ok(),
            )
        };
        match result {
            Ok(message) => return Ok(message),
            Err(err) if api::already_dropped(&err) => return Ok("已不在课表".to_string()),
            Err(err) => {
                if dropped_now(school, session, teaching_class_id, pace) {
                    return Ok("已不在课表".to_string());
                }
                if api::fatal(&err) && !api::retryable(&err) {
                    return Err(err);
                }
                last_err = err.clone();
                if api::processing(&err) {
                    if wait_dropped(school, session, teaching_class_id, pace) {
                        return Ok("已不在课表".to_string());
                    }
                    if keep_trying(&err, pace, started) {
                        continue;
                    }
                    return Err(err);
                }
                if keep_trying(&err, pace, started) {
                    thread::sleep(pace.retry_wait());
                    continue;
                }
                return Err(err);
            }
        }
    }
}

fn snapshot(school: &School, session: &Session) -> Result<Vec<String>, String> {
    phase::held_ids(school, &session.student, &session.token)
}

fn snapshot_retry(school: &School, session: &Session, pace: Pace) -> Result<Vec<String>, String> {
    snapshot_retry_for(school, session, pace, snapshot_budget(pace))
}

fn snapshot_start(
    school: &School,
    session: &Session,
    plan: &Plan,
    pace: Pace,
) -> Result<Vec<String>, String> {
    if pace.rush() {
        return Ok(crate::kernel::cached_ids().unwrap_or_default());
    }
    match snapshot_retry_for(school, session, pace, start_budget(pace)) {
        Ok(ids) => Ok(ids),
        Err(_) if !plan.steps.iter().any(|step| step.op == StepOp::Delete) => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

fn snapshot_retry_for(
    school: &School,
    session: &Session,
    pace: Pace,
    budget: Duration,
) -> Result<Vec<String>, String> {
    let started = Instant::now();
    loop {
        match snapshot(school, session) {
            Ok(ids) => return Ok(ids),
            Err(err) if api::session_expired(&err) => return Err(err),
            Err(err) => {
                if pace.expired() || started.elapsed() >= budget {
                    return Err(err);
                }
                thread::sleep(pace.retry_wait().max(Duration::from_millis(80)));
            }
        }
    }
}

fn snapshot_budget(pace: Pace) -> Duration {
    if pace.rush() {
        Duration::from_millis(800)
    } else if pace.watch() {
        Duration::from_secs(3)
    } else {
        TRANSIENT_LIMIT
    }
}

fn start_budget(pace: Pace) -> Duration {
    if pace.rush() {
        Duration::from_millis(1500)
    } else if pace.watch() {
        Duration::from_secs(4)
    } else {
        TRANSIENT_LIMIT
    }
}

fn refresh_held(
    school: &School,
    session: &Session,
    held: &mut Vec<String>,
    added: Option<&str>,
    dropped: Option<&str>,
    pace: Pace,
) {
    if pace.rush() {
        if let Some(id) = dropped {
            held.retain(|item| item != id);
        }
        if let Some(id) = added
            && !held.iter().any(|item| item == id)
        {
            held.push(id.to_string());
        }
        return;
    }
    if let Ok(ids) = snapshot_retry_for(school, session, pace, snapshot_budget(pace)) {
        *held = ids;
        return;
    }
    if let Some(id) = dropped {
        held.retain(|item| item != id);
    }
    if let Some(id) = added
        && !held.iter().any(|item| item == id)
    {
        held.push(id.to_string());
    }
}

fn holds_now(school: &School, session: &Session, teaching_class_id: &str, pace: Pace) -> bool {
    school
        .holds_class_timeout(
            &session.student,
            &session.token,
            teaching_class_id,
            hold_timeout(pace),
        )
        .unwrap_or(false)
}

fn dropped_now(school: &School, session: &Session, teaching_class_id: &str, pace: Pace) -> bool {
    school
        .holds_class_timeout(
            &session.student,
            &session.token,
            teaching_class_id,
            hold_timeout(pace),
        )
        .map(|held| !held)
        .unwrap_or(false)
}

fn hold_timeout(pace: Pace) -> Duration {
    if pace.rush() {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(6)
    }
}

fn wait_held(school: &School, session: &Session, teaching_class_id: &str, pace: Pace) -> bool {
    let started = Instant::now();
    let budget = if pace.rush() {
        Duration::from_millis(800)
    } else {
        Duration::from_secs(8)
    };
    while started.elapsed() < budget && !pace.expired() {
        if holds_now(school, session, teaching_class_id, pace) {
            return true;
        }
        thread::sleep(pace.retry_wait());
    }
    holds_now(school, session, teaching_class_id, pace)
}

fn wait_dropped(school: &School, session: &Session, teaching_class_id: &str, pace: Pace) -> bool {
    let started = Instant::now();
    let budget = if pace.rush() {
        Duration::from_millis(800)
    } else {
        Duration::from_secs(8)
    };
    while started.elapsed() < budget && !pace.expired() {
        if dropped_now(school, session, teaching_class_id, pace) {
            return true;
        }
        thread::sleep(pace.retry_wait());
    }
    dropped_now(school, session, teaching_class_id, pace)
}

fn class_free_retry(
    school: &School,
    session: &Session,
    teaching_class_id: &str,
    pace: Pace,
) -> Result<bool, String> {
    let started = Instant::now();
    let budget = if pace.watch() {
        Duration::from_secs(3)
    } else {
        TRANSIENT_LIMIT
    };
    loop {
        match school.class_free(&session.student, &session.token, teaching_class_id) {
            Ok(free) => return Ok(free),
            Err(err) if api::session_expired(&err) => return Err(err),
            Err(err)
                if (api::retryable(&err) || api::inconclusive(&err))
                    && started.elapsed() < budget =>
            {
                thread::sleep(RETRY_WAIT);
            }
            Err(err) => return Err(err),
        }
    }
}

fn watch_add(
    school: &School,
    session: &Session,
    teaching_class_id: &str,
    kind: crate::api::CourseKind,
    preset_test: Option<String>,
    need_test: bool,
    pace: Pace,
) -> Result<(), String> {
    let started = Instant::now();
    let mut last_err = String::new();
    loop {
        if stopped() {
            return Err("任务已停止".to_string());
        }
        let (school, session) = live_session(school, session);
        if holds_now(&school, &session, teaching_class_id, pace) {
            return Ok(());
        }
        let test_id = if let Some(id) = preset_test.clone() {
            Some(id)
        } else if need_test {
            match school.pick_test_class(&session.student, &session.token, kind, teaching_class_id)
            {
                Ok(id) => id,
                Err(err) if api::session_expired(&err) => return Err(err),
                Err(err) if keep_trying(&err, pace, started) => {
                    last_err = err;
                    thread::sleep(pace.retry_wait());
                    continue;
                }
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        match school.fire_add(
            &session.student,
            &session.token,
            kind,
            teaching_class_id,
            test_id.as_deref(),
        ) {
            Ok(()) => {}
            Err(err) if api::already_held(&err) => {
                if holds_now(&school, &session, teaching_class_id, pace) {
                    return Ok(());
                }
                return Err("已选同课其他教学班, 请先退旧班".to_string());
            }
            Err(err) if api::session_expired(&err) => return Err(err),
            Err(err) if api::fatal(&err) => {
                if holds_now(&school, &session, teaching_class_id, pace) {
                    return Ok(());
                }
                return Err(err);
            }
            Err(err) => last_err = err,
        }
        if wait_held(&school, &session, teaching_class_id, pace) {
            return Ok(());
        }
        if !keep_trying(
            if last_err.is_empty() {
                "提交已发出"
            } else {
                &last_err
            },
            pace,
            started,
        ) {
            return Err(if last_err.is_empty() {
                "处理中, 请稍后核对已选结果".to_string()
            } else {
                last_err
            });
        }
        thread::sleep(pace.retry_wait());
    }
}

fn watch_drop(
    school: &School,
    session: &Session,
    teaching_class_id: &str,
    pace: Pace,
) -> Result<String, String> {
    let started = Instant::now();
    let mut last_err = String::new();
    loop {
        if stopped() {
            return Err("任务已停止".to_string());
        }
        let (school, session) = live_session(school, session);
        if dropped_now(&school, &session, teaching_class_id, pace) {
            return Ok("已不在课表".to_string());
        }
        match school.fire_drop(&session.student, &session.token, teaching_class_id) {
            Ok(()) => {}
            Err(err) if api::already_dropped(&err) => return Ok("已不在课表".to_string()),
            Err(err) if api::session_expired(&err) => return Err(err),
            Err(err) if api::fatal(&err) && !api::retryable(&err) => {
                if dropped_now(&school, &session, teaching_class_id, pace) {
                    return Ok("已不在课表".to_string());
                }
                return Err(err);
            }
            Err(err) => last_err = err,
        }
        if wait_dropped(&school, &session, teaching_class_id, pace) {
            return Ok("已不在课表".to_string());
        }
        if !keep_trying(
            if last_err.is_empty() {
                "提交已发出"
            } else {
                &last_err
            },
            pace,
            started,
        ) {
            return Err(if last_err.is_empty() {
                "处理中, 请稍后核对已选结果".to_string()
            } else {
                last_err
            });
        }
        thread::sleep(pace.retry_wait());
    }
}

fn live_session(school: &School, session: &Session) -> (School, Session) {
    crate::backend::live_pair().unwrap_or_else(|| (school.clone(), session.clone()))
}

fn wait_budget(pace: Pace) -> Duration {
    if pace.watch() {
        Duration::from_secs(3)
    } else {
        TRANSIENT_LIMIT
    }
}

fn stopped() -> bool {
    crate::kernel::job_stop_flag().load(Ordering::SeqCst)
}

fn keep_trying(err: &str, pace: Pace, started: Instant) -> bool {
    if stopped() || api::fatal(err) {
        return false;
    }
    if pace.rush() {
        return !pace.expired();
    }
    if pace.watch() {
        return started.elapsed() < Duration::from_secs(8);
    }
    started.elapsed() < TRANSIENT_LIMIT
}

fn grab_ids(plan: &Plan) -> Vec<String> {
    let mut ids = Vec::new();
    for step in &plan.steps {
        let grab = step.op == StepOp::Check
            || (step.op == StepOp::Add && role_of(plan, &step.teaching_class_id) == Role::Grab);
        if grab && !ids.iter().any(|id| id == &step.teaching_class_id) {
            ids.push(step.teaching_class_id.clone());
        }
    }
    ids
}

fn role_of(plan: &Plan, id: &str) -> Role {
    let node = plan
        .topology
        .nodes
        .iter()
        .find(|node| node.teaching_class_id == id);
    let Some(node) = node else {
        return Role::Fallback;
    };
    let restore = plan
        .topology
        .nodes
        .iter()
        .find(|item| item.group == node.group && item.selected);
    match restore {
        None if node.selected => Role::Restore,
        None => Role::Grab,
        Some(item) if item.teaching_class_id == id => Role::Restore,
        Some(item) if node.rank > 0 && item.rank > 0 && node.rank < item.rank => Role::Grab,
        Some(_) if node.rank <= 0 && node.target => Role::Grab,
        Some(_) => Role::Fallback,
    }
}

fn local_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
