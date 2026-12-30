use std::sync::Mutex;

use crate::api::{School, Session};
use crate::auth;
use crate::health;
use crate::ipc::{DaemonRequest, DaemonResponse, Snapshot};
use crate::phase;
use crate::rush;
use crate::store::{self, JobKind};
use crate::sync;
use crate::watch;

static LIVE: Mutex<Option<(School, Session)>> = Mutex::new(None);
static LOGIN: Mutex<()> = Mutex::new(());

pub fn handle(request: DaemonRequest) -> DaemonResponse {
    match request {
        DaemonRequest::Ping => DaemonResponse::ok(),
        DaemonRequest::Health => {
            let mut response = DaemonResponse::ok();
            response.health = Some(health::current());
            response
        }
        DaemonRequest::Resume => match resume_live() {
            Ok(snapshot) => snapshot_ok(snapshot),
            Err(err) => DaemonResponse::err(err),
        },
        DaemonRequest::Login {
            username,
            password,
            remember_password,
            auto_login,
        } => match login_live(&username, &password, remember_password, auto_login) {
            Ok(snapshot) => snapshot_ok(snapshot),
            Err(err) => DaemonResponse::err(err),
        },
        DaemonRequest::Logout => {
            logout_live();
            rush::freeze_until_login("等待登录: 请登录");
            DaemonResponse::ok()
        }
        DaemonRequest::Snapshot => match current_snapshot() {
            Ok(snapshot) => snapshot_ok(snapshot),
            Err(err) => match cached_snapshot() {
                Ok(snapshot) => snapshot_ok(snapshot),
                Err(_) => DaemonResponse::err(err),
            },
        },
        DaemonRequest::Courses { query } => courses_or_cache(query),
        DaemonRequest::Selected => selected_or_cache(),
        DaemonRequest::Timetable => timetable_or_cache(),
        DaemonRequest::Unarranged => unarranged_or_cache(),
        DaemonRequest::Unsuccessful => unsuccessful_or_cache(),
        DaemonRequest::Cascade { kind } => cascade_or_cache(kind),
        DaemonRequest::TestClasses {
            kind,
            teaching_class_id,
        } => with_live(|school, session| {
            school
                .test_classes(&session.student, &session.token, kind, &teaching_class_id)
                .map(|classes| {
                    let mut response = DaemonResponse::ok();
                    response.classes = Some(classes);
                    response
                })
        }),
        DaemonRequest::ClassFree { teaching_class_id } => with_live(|school, session| {
            school
                .class_free(&session.student, &session.token, &teaching_class_id)
                .map(|free| {
                    let mut response = DaemonResponse::ok();
                    response.free = Some(free);
                    response
                })
        }),
        DaemonRequest::Choose {
            kind,
            teaching_class_id,
            volunteer,
            test_teaching_class_id,
        } => {
            if !health::online() {
                DaemonResponse::err("服务器离线, 不能选课")
            } else {
                with_live(|school, session| {
                    phase::choose(
                        school,
                        &session.student,
                        &session.token,
                        kind,
                        &teaching_class_id,
                        &volunteer,
                        test_teaching_class_id.as_deref(),
                    )
                    .map(|message| {
                        let mut response = DaemonResponse::ok();
                        response.message = Some(message);
                        response
                    })
                })
            }
        }
        DaemonRequest::Drop { teaching_class_id } => {
            if !health::online() {
                DaemonResponse::err("服务器离线, 不能退课")
            } else {
                with_live(|school, session| {
                    phase::drop_course(school, &session.student, &session.token, &teaching_class_id)
                        .map(|message| {
                            let mut response = DaemonResponse::ok();
                            response.message = Some(message);
                            response
                        })
                })
            }
        }
        DaemonRequest::ListJobs => {
            let mut response = DaemonResponse::ok();
            response.jobs = Some(store::list_jobs());
            response
        }
        DaemonRequest::Enqueue {
            kind,
            plan,
            watch,
            open_at,
        } => {
            let job = match kind {
                JobKind::Rush => rush::enqueue(plan, open_at),
                JobKind::Watch => watch::enqueue(plan, watch.unwrap_or_default(), open_at),
            };
            if store::get_job(&job.id).is_none() {
                DaemonResponse::err("任务写入失败")
            } else {
                let mut response = DaemonResponse::ok();
                response.job = Some(job);
                response
            }
        }
        DaemonRequest::StartJob { id } => done(store::start_job(&id)),
        DaemonRequest::PauseJob { id } => done(store::pause_job(&id)),
        DaemonRequest::DeleteJob { id } => done(store::delete_job(&id)),
        DaemonRequest::Shutdown => {
            rush::request_stop();
            DaemonResponse::ok()
        }
    }
}

pub fn live_pair() -> Option<(School, Session)> {
    LIVE.lock().ok().and_then(|guard| guard.clone())
}

pub fn store_live_pair(school: School, session: Session) -> Result<(), String> {
    store_live(school, session)
}

pub fn clear_live() {
    if let Ok(mut guard) = LIVE.lock() {
        *guard = None;
    }
}

pub fn relogin() -> Result<(School, Session), String> {
    with_login(|| {
        clear_live();
        let (school, session) = auth::resume()?;
        store_live(school.clone(), session.clone())?;
        persist_live_cookies();
        Ok((school, session))
    })
}

pub fn persist_live_cookies() {
    if let Some((school, session)) = live_pair() {
        let _ = auth::store::refresh_session(&school, &session);
    }
}

fn snapshot_ok(snapshot: Snapshot) -> DaemonResponse {
    let mut response = DaemonResponse::ok();
    response.snapshot = Some(snapshot);
    response
}

fn done(flag: bool) -> DaemonResponse {
    let mut response = DaemonResponse::ok();
    response.done = Some(flag);
    if !flag {
        response.ok = false;
        response.error = Some("当前状态不能执行该操作".to_string());
    }
    response
}

fn with_live(
    op: impl FnOnce(&School, &Session) -> Result<DaemonResponse, String>,
) -> DaemonResponse {
    match ensure_live() {
        Ok((school, session)) => match op(&school, &session) {
            Ok(response) => response,
            Err(err) => DaemonResponse::err(err),
        },
        Err(err) => DaemonResponse::err(err),
    }
}

fn resume_live() -> Result<Snapshot, String> {
    with_login(|| {
        if live_pair().is_none() {
            let (school, session) = auth::resume()?;
            store_live(school, session)?;
        }
        Ok(())
    })?;
    if let Some((school, session)) = live_pair() {
        sync::sync_if_due(&school, &session);
    }
    current_snapshot()
}

fn login_live(
    username: &str,
    password: &str,
    remember_password: bool,
    auto_login: bool,
) -> Result<Snapshot, String> {
    with_login(|| {
        let school = auth::connect()?;
        let session = auth::login(&school, username.trim(), password)?;
        store_live(school.clone(), session.clone())?;
        if let Err(err) = auth::store::persist_login(
            username.trim(),
            password,
            remember_password,
            auto_login,
            &school,
            &session,
        ) {
            crate::log::write(&format!("登录已成功, 但保存登录信息失败: {err}"));
        }
        Ok(())
    })?;
    if let Some((school, session)) = live_pair() {
        sync::sync_if_due(&school, &session);
    }
    current_snapshot()
}

fn logout_live() {
    if let Some((school, session)) = live_pair() {
        let _ = school.logout(&session.token);
    }
    if let Ok(mut guard) = LIVE.lock() {
        *guard = None;
    }
}

fn ensure_live() -> Result<(School, Session), String> {
    if let Some(pair) = live_pair() {
        return Ok(pair);
    }
    with_login(|| {
        if let Some(pair) = live_pair() {
            return Ok(pair);
        }
        let (school, session) = auth::resume()?;
        store_live(school.clone(), session.clone())?;
        Ok((school, session))
    })
}

fn with_login<T>(op: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let _guard = LOGIN.lock().map_err(|_| "Daemon 登录锁失败".to_string())?;
    op()
}

fn store_live(school: School, session: Session) -> Result<(), String> {
    let mut guard = LIVE
        .lock()
        .map_err(|_| "Daemon 登录状态锁失败".to_string())?;
    *guard = Some((school, session));
    Ok(())
}

fn current_snapshot() -> Result<Snapshot, String> {
    if !health::online() {
        return cached_snapshot();
    }
    let (school, session) = ensure_live()?;
    store::put_student(&session.student);
    let selected = phase::selected(&school, &session.student, &session.token)
        .unwrap_or_else(|_| store::cached_selected());
    store::put_selected(&selected);
    let online = school.online_users().unwrap_or_else(|_| "--".to_string());
    Ok(Snapshot {
        student: session.student,
        selected,
        online,
    })
}

fn cached_snapshot() -> Result<Snapshot, String> {
    let student = store::cached_student().ok_or_else(|| "还没有缓存学籍".to_string())?;
    Ok(Snapshot {
        student,
        selected: store::cached_selected(),
        online: "--".to_string(),
    })
}

fn courses_or_cache(query: crate::api::CourseQuery) -> DaemonResponse {
    if health::online()
        && let Ok((school, session)) = ensure_live()
        && let Ok(courses) = school.courses(&session.student, &session.token, &query)
    {
        store::merge_catalog(query.kind, &courses.courses);
        store::put_student(&session.student);
        let mut response = DaemonResponse::ok();
        response.courses = Some(courses);
        return response;
    }
    let mut response = DaemonResponse::ok();
    response.courses = Some(store::query_catalog(&query));
    response
}

fn selected_or_cache() -> DaemonResponse {
    if health::online()
        && let Ok((school, session)) = ensure_live()
        && let Ok(selected) = phase::selected(&school, &session.student, &session.token)
    {
        store::put_selected(&selected);
        let mut response = DaemonResponse::ok();
        response.selected = Some(selected);
        return response;
    }
    let mut response = DaemonResponse::ok();
    response.selected = Some(store::cached_selected());
    response
}

fn timetable_or_cache() -> DaemonResponse {
    if health::online()
        && let Ok((school, session)) = ensure_live()
        && let Ok(timetable) = school.timetable(&session.student, &session.token)
    {
        store::put_timetable(&timetable);
        let mut response = DaemonResponse::ok();
        response.timetable = Some(timetable);
        return response;
    }
    let mut response = DaemonResponse::ok();
    response.timetable = Some(store::cached_timetable());
    response
}

fn unarranged_or_cache() -> DaemonResponse {
    if health::online()
        && let Ok((school, session)) = ensure_live()
        && let Ok(timetable) = school.unarranged(&session.student, &session.token)
    {
        store::put_unarranged(&timetable);
        let mut response = DaemonResponse::ok();
        response.timetable = Some(timetable);
        return response;
    }
    let mut response = DaemonResponse::ok();
    response.timetable = Some(store::cached_unarranged());
    response
}

fn unsuccessful_or_cache() -> DaemonResponse {
    if health::online()
        && let Ok((school, session)) = ensure_live()
        && let Ok(unsuccessful) = school.unsuccessful(&session.student, &session.token)
    {
        store::put_unsuccessful(&unsuccessful);
        let mut response = DaemonResponse::ok();
        response.unsuccessful = Some(unsuccessful);
        return response;
    }
    let mut response = DaemonResponse::ok();
    response.unsuccessful = Some(store::cached_unsuccessful());
    response
}

fn cascade_or_cache(kind: crate::api::CourseKind) -> DaemonResponse {
    if health::online()
        && let Ok((school, session)) = ensure_live()
        && let Ok(cascade) = school.cascade(&session.token, kind)
    {
        store::put_cascade(kind, &cascade);
        let mut response = DaemonResponse::ok();
        response.cascade = Some(cascade);
        return response;
    }
    match store::cached_cascade(kind) {
        Some(cascade) => {
            let mut response = DaemonResponse::ok();
            response.cascade = Some(cascade);
            response
        }
        None => DaemonResponse::err("还没有缓存筛选项"),
    }
}
