use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use crate::api::{CourseKind, CourseQuery, School, Session};
use crate::phase;
use crate::store;

static SYNCING: AtomicBool = AtomicBool::new(false);
static LAST_SYNC: AtomicI64 = AtomicI64::new(0);

const SYNC_EVERY_SECS: i64 = 90;

pub fn sync_now(school: &School, session: &Session) {
    if SYNCING.swap(true, Ordering::SeqCst) {
        return;
    }
    let result = sync_all(school, session);
    LAST_SYNC.store(store::now_secs(), Ordering::SeqCst);
    SYNCING.store(false, Ordering::SeqCst);
    if let Err(err) = result {
        crate::log::write(&format!("同步缓存失败: {err}"));
    } else {
        crate::log::write("已同步课程缓存");
    }
}

pub fn sync_if_due(school: &School, session: &Session) {
    let last = LAST_SYNC.load(Ordering::SeqCst);
    if store::now_secs().saturating_sub(last) < SYNC_EVERY_SECS && store::catalog_ready() {
        return;
    }
    let school = school.clone();
    let session = session.clone();
    std::thread::spawn(move || sync_now(&school, &session));
}

fn sync_all(school: &School, session: &Session) -> Result<(), String> {
    store::put_student(&session.student);
    if let Ok(selected) = phase::selected(school, &session.student, &session.token) {
        store::put_selected(&selected);
    }
    if let Ok(slots) = school.timetable(&session.student, &session.token) {
        store::put_timetable(&slots);
    }
    if let Ok(slots) = school.unarranged(&session.student, &session.token) {
        store::put_unarranged(&slots);
    }
    if let Ok(items) = school.unsuccessful(&session.student, &session.token) {
        store::put_unsuccessful(&items);
    }
    for kind in CourseKind::ALL {
        if !kind.visible(&session.student) {
            continue;
        }
        if matches!(
            kind,
            CourseKind::UnProgram | CourseKind::Minor | CourseKind::Micro
        ) && let Ok(catalog) = school.cascade(&session.token, kind)
        {
            store::put_cascade(kind, &catalog);
        }
        let query = CourseQuery {
            kind,
            conflict: "2".to_string(),
            capacity: "2".to_string(),
            ..CourseQuery::default()
        };
        match school.all_courses(&session.student, &session.token, &query) {
            Ok(page) => store::put_catalog(kind, &page.courses),
            Err(err) => {
                crate::log::write(&format!("同步 {} 失败: {err}", kind.label()));
            }
        }
    }
    Ok(())
}
