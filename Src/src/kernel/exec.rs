use std::thread;
use std::time::{Duration, Instant};

use super::model::{ExecReport, Plan, PlanStep, Role, StepOp};
use crate::api::{self, School, Session};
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
        },
    )
}

pub fn execute(school: &School, session: &Session, plan: &Plan) -> ExecReport {
    execute_with(school, session, plan, Pace::Normal)
}

#[derive(Clone, Copy)]
enum Pace {
    Normal,
    Rush { offset_ms: i64, deadline_ms: i64 },
}

impl Pace {
    fn retry_wait(self) -> Duration {
        match self {
            Self::Normal => RETRY_WAIT,
            Self::Rush { .. } => Duration::from_millis(50),
        }
    }

    fn expired(self) -> bool {
        match self {
            Self::Normal => false,
            Self::Rush {
                offset_ms,
                deadline_ms,
            } => local_ms() + offset_ms > deadline_ms,
        }
    }

    fn rush(self) -> bool {
        matches!(self, Self::Rush { .. })
    }

    fn offset_ms(self) -> i64 {
        match self {
            Self::Normal => 0,
            Self::Rush { offset_ms, .. } => offset_ms,
        }
    }

    fn deadline_ms(self) -> Option<i64> {
        match self {
            Self::Normal => None,
            Self::Rush { deadline_ms, .. } => Some(deadline_ms),
        }
    }
}

pub fn bind_plan_kinds(plan: &mut Plan) -> Result<(), String> {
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
        match run_step(school, session, plan, step, &mut held, &mut log, pace) {
            Ok(()) => {}
            Err(err) => {
                log.push(format!("第 {} 步失败: {err}", index + 1));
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
    let held = snapshot_retry(school, session, Pace::Normal)?;
    if SelectPhase::of(&session.student) == SelectPhase::Direct && require_capacity {
        for id in grab_ids(plan) {
            if held.iter().any(|item| item == &id) {
                continue;
            }
            if !class_free_retry(school, session, &id)? {
                return Err(format!("{id} 当前已满"));
            }
        }
    }
    if require_conflict {
        for id in &plan.target {
            if held.iter().any(|item| item == id) {
                continue;
            }
            if let Err(err) = school.can_choose(&session.student, &session.token, id) {
                if err.contains("冲突") && !conflict_unresolved(plan, &held, id) {
                    continue;
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

fn conflict_unresolved(plan: &Plan, held: &[String], target: &str) -> bool {
    let drops: Vec<&str> = plan
        .steps
        .iter()
        .filter(|step| step.op == StepOp::Delete)
        .map(|step| step.teaching_class_id.as_str())
        .collect();
    let mut saw_blocker = false;
    for node in &plan.topology.nodes {
        if node.teaching_class_id == target {
            continue;
        }
        if !held.iter().any(|id| id == &node.teaching_class_id) {
            continue;
        }
        if !conflicts(plan, target, &node.teaching_class_id) {
            continue;
        }
        saw_blocker = true;
        if !drops.iter().any(|id| *id == node.teaching_class_id) {
            return true;
        }
    }
    if !saw_blocker {
        return !drops
            .iter()
            .any(|id| held.iter().any(|held_id| held_id == id));
    }
    false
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
            if !pace.rush() && SelectPhase::of(&session.student) == SelectPhase::Direct {
                wait_free(school, session, &step.teaching_class_id, pace)?;
            }
            if !pace.rush()
                && let Err(err) =
                    school.can_choose(&session.student, &session.token, &step.teaching_class_id)
                && err.contains("冲突")
            {
                return Err(err);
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
                recheck_before_delete(school, session, plan, &step.teaching_class_id)?;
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
    dropping: &str,
) -> Result<(), String> {
    if SelectPhase::of(&session.student) != SelectPhase::Direct {
        return Ok(());
    }
    let group = plan
        .topology
        .nodes
        .iter()
        .find(|node| node.teaching_class_id == dropping)
        .map(|node| node.group.clone())
        .unwrap_or_else(|| dropping.to_string());
    let grabs: Vec<String> = plan
        .target
        .iter()
        .filter(|id| {
            if role_of(plan, id) != Role::Grab {
                return false;
            }
            let same_group = plan
                .topology
                .nodes
                .iter()
                .any(|node| node.teaching_class_id == **id && node.group == group);
            same_group || conflicts(plan, dropping, id)
        })
        .cloned()
        .collect();
    if grabs.is_empty() {
        return Ok(());
    }
    for id in grabs {
        if let Ok(true) = class_free_retry(school, session, &id) {
            return Ok(());
        }
    }
    Err(format!("{dropping} 退课前待抢班已无空位"))
}

fn wait_free(
    school: &School,
    session: &Session,
    teaching_class_id: &str,
    pace: Pace,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match school.class_free(&session.student, &session.token, teaching_class_id) {
            Ok(true) => return Ok(()),
            Ok(false) if !pace.expired() && started.elapsed() < TRANSIENT_LIMIT => {
                thread::sleep(pace.retry_wait());
            }
            Ok(false) => return Err(format!("{teaching_class_id} 已满, 不能开始退课")),
            Err(err)
                if (api::retryable(&err) || api::inconclusive(&err))
                    && !pace.expired()
                    && started.elapsed() < TRANSIENT_LIMIT =>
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
        _ => return Err(format!("{teaching_class_id} 缺少课程类型, 请粘贴或填写")),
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
        let conflict_retry = plan.steps.iter().any(|step| step.op == StepOp::Delete);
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
    loop {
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
            Err(err) if api::already_held(&err) => return Ok(()),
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
    loop {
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
    } else {
        TRANSIENT_LIMIT
    }
}

fn start_budget(pace: Pace) -> Duration {
    if pace.rush() {
        Duration::from_millis(1500)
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
) -> Result<bool, String> {
    let started = Instant::now();
    loop {
        match school.class_free(&session.student, &session.token, teaching_class_id) {
            Ok(free) => return Ok(free),
            Err(err)
                if (api::retryable(&err) || api::inconclusive(&err))
                    && started.elapsed() < TRANSIENT_LIMIT =>
            {
                thread::sleep(RETRY_WAIT);
            }
            Err(err) => return Err(err),
        }
    }
}

fn keep_trying(err: &str, pace: Pace, started: Instant) -> bool {
    if api::fatal(err) {
        return false;
    }
    if pace.rush() {
        return !pace.expired();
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

fn conflicts(plan: &Plan, left: &str, right: &str) -> bool {
    plan.topology
        .conflicts
        .iter()
        .any(|(a, b)| (a == left && b == right) || (a == right && b == left))
}

fn local_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
