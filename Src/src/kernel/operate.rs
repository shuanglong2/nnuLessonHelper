use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::api::{self, CourseKind, School, Session};
use crate::backend;
use crate::phase;

static HELD: Mutex<HeldState> = Mutex::new(HeldState {
    ids: Vec::new(),
    ready: false,
    updated_ms: 0,
});
static POLLER: AtomicBool = AtomicBool::new(false);
static CLASS_LOCKS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
thread_local! {
    static JOB_STOP: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

pub fn with_job_stop<T>(flag: Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    JOB_STOP.with(|slot| *slot.borrow_mut() = Some(flag));
    let result = work();
    JOB_STOP.with(|slot| *slot.borrow_mut() = None);
    result
}

fn current_stop() -> Arc<AtomicBool> {
    JOB_STOP.with(|slot| {
        slot.borrow()
            .clone()
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)))
    })
}

struct HeldState {
    ids: Vec<String>,
    ready: bool,
    updated_ms: i64,
}

const HELD_FRESH_MS: i64 = 250;

pub fn start_poller() {
    if POLLER.swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(|| {
        while POLLER.load(Ordering::SeqCst) {
            if let Some((school, session)) = backend::live_pair() {
                match phase::held_ids(&school, &session.student, &session.token) {
                    Ok(ids) => {
                        if let Ok(mut held) = HELD.lock() {
                            held.ids = ids;
                            held.ready = true;
                            held.updated_ms = local_ms();
                        }
                    }
                    Err(_) => {}
                }
            }
            thread::sleep(Duration::from_millis(80));
        }
    });
}

pub fn stop_poller() {
    POLLER.store(false, Ordering::SeqCst);
}

pub fn cached_ids() -> Option<Vec<String>> {
    HELD.lock()
        .ok()
        .filter(|held| held.ready)
        .map(|held| held.ids.clone())
}

pub fn snapshot_ids(school: &School, session: &Session) -> Vec<String> {
    if let Some(ids) = fresh_held() {
        return ids;
    }
    for _ in 0..8 {
        match phase::held_ids(school, &session.student, &session.token) {
            Ok(ids) => {
                if let Ok(mut held) = HELD.lock() {
                    held.ids = ids.clone();
                    held.ready = true;
                    held.updated_ms = local_ms();
                }
                return ids;
            }
            Err(_) => thread::sleep(Duration::from_millis(80)),
        }
    }
    HELD.lock()
        .ok()
        .filter(|held| held.ready)
        .map(|held| held.ids.clone())
        .unwrap_or_default()
}

fn fresh_held() -> Option<Vec<String>> {
    let held = HELD.lock().ok()?;
    if held.ready && local_ms().saturating_sub(held.updated_ms) <= HELD_FRESH_MS {
        Some(held.ids.clone())
    } else {
        None
    }
}

pub fn operate(
    school: &School,
    session: &Session,
    add: bool,
    teaching_class_id: &str,
    kind: CourseKind,
    test_teaching_class_id: Option<&str>,
    deadline_ms: Option<i64>,
    offset_ms: i64,
    conflict_retry: bool,
) -> Result<(), String> {
    let stop = current_stop();
    operate_with_stop(
        school,
        session,
        add,
        teaching_class_id,
        kind,
        test_teaching_class_id,
        deadline_ms,
        offset_ms,
        stop,
        conflict_retry,
    )
}

fn operate_with_stop(
    school: &School,
    session: &Session,
    add: bool,
    teaching_class_id: &str,
    kind: CourseKind,
    test_teaching_class_id: Option<&str>,
    deadline_ms: Option<i64>,
    offset_ms: i64,
    stop: Arc<AtomicBool>,
    conflict_retry: bool,
) -> Result<(), String> {
    let lock = class_lock(teaching_class_id);
    let _guard = lock.lock().unwrap_or_else(|err| err.into_inner());
    if confirmed(school, session, teaching_class_id, add) {
        return Ok(());
    }

    let done = AtomicBool::new(false);
    let failed = Mutex::new(None::<String>);
    let submit_stop = AtomicBool::new(false);

    thread::scope(|scope| {
        scope.spawn(|| {
            loop {
                if done.load(Ordering::SeqCst)
                    || submit_stop.load(Ordering::SeqCst)
                    || stop.load(Ordering::SeqCst)
                    || expired(deadline_ms, offset_ms)
                {
                    break;
                }
                let (school, session) = live_or(school, session);
                let result = if add {
                    school.fire_add(
                        &session.student,
                        &session.token,
                        kind,
                        teaching_class_id,
                        test_teaching_class_id,
                    )
                } else {
                    school.fire_drop(&session.student, &session.token, teaching_class_id)
                };
                match result {
                    Ok(()) => {}
                    Err(err) if api::already_held(&err) || api::already_dropped(&err) => {}
                    Err(err) if api::session_expired(&err) || hard_stop(&err) => {
                        set_fail(&failed, err);
                        break;
                    }
                    Err(err)
                        if api::fatal(&err)
                            && !(conflict_retry && err.contains("冲突"))
                            && !transient_rush(&err) =>
                    {
                        set_fail(&failed, err);
                        break;
                    }
                    Err(_) => {}
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
        scope.spawn(|| {
            loop {
                if stop.load(Ordering::SeqCst) || expired(deadline_ms, offset_ms) {
                    break;
                }
                if failed.lock().ok().and_then(|guard| guard.clone()).is_some() {
                    break;
                }
                let (school, session) = live_or(school, session);
                if confirmed(&school, &session, teaching_class_id, add) {
                    done.store(true, Ordering::SeqCst);
                    submit_stop.store(true, Ordering::SeqCst);
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
    });

    if done.load(Ordering::SeqCst) {
        return Ok(());
    }
    if let Some(err) = failed.lock().ok().and_then(|guard| guard.clone()) {
        return Err(err);
    }
    if stop.load(Ordering::SeqCst) {
        return Err("任务已停止".to_string());
    }
    if confirmed(school, session, teaching_class_id, add) {
        return Ok(());
    }
    Err(if add {
        format!("{teaching_class_id} 截止前仍未确认已选")
    } else {
        format!("{teaching_class_id} 截止前仍未确认已退")
    })
}

fn confirmed(school: &School, session: &Session, teaching_class_id: &str, add: bool) -> bool {
    if let Some(ids) = fresh_held() {
        let has = ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(teaching_class_id));
        return if add { has } else { !has };
    }
    school
        .holds_class_timeout(
            &session.student,
            &session.token,
            teaching_class_id,
            Duration::from_secs(2),
        )
        .map(|held| if add { held } else { !held })
        .unwrap_or(false)
}

fn hard_stop(message: &str) -> bool {
    message.contains("限选")
        || message.contains("门数或学分")
        || message.contains("教学班类型不合法")
        || message.contains("教学班类型不能为空")
}

fn transient_rush(message: &str) -> bool {
    message.contains("已满")
        || message.contains("冲突")
        || message.contains("不在可选教学班")
        || api::not_open(message)
}

fn live_or(school: &School, session: &Session) -> (School, Session) {
    backend::live_pair().unwrap_or_else(|| (school.clone(), session.clone()))
}

fn expired(deadline_ms: Option<i64>, offset_ms: i64) -> bool {
    let Some(deadline_ms) = deadline_ms else {
        return false;
    };
    local_ms() + offset_ms > deadline_ms
}

fn local_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn set_fail(slot: &Mutex<Option<String>>, err: String) {
    if let Ok(mut guard) = slot.lock()
        && guard.is_none()
    {
        *guard = Some(err);
    }
}

fn class_lock(teaching_class_id: &str) -> Arc<Mutex<()>> {
    let mut guard = CLASS_LOCKS.lock().unwrap_or_else(|err| err.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.entry(teaching_class_id.to_ascii_lowercase())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}
