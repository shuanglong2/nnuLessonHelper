use std::collections::{HashMap, HashSet};

use crate::api::{
    self, Course, CourseKind, CourseQuery, School, Session, TeachingClass, VolunteerItem,
};
use crate::kernel::{BlindWatch, Plan, WatchSpec};
use crate::phase;
use crate::rush;
use crate::store::{self, Job, JobKind};

const BOYA_MAX_COURSES: usize = 3;
const BOYA_MAX_CREDIT_CENTS: i32 = 700;
pub const SISHI_CODE: &str = "sishi";

const BOYA_LABELS: &[&str] = &[
    "博雅",
    "人文与社会",
    "科技与社会",
    "科技与自然",
    "艺术与人生",
    "艺术与审美",
    "创新与创业",
    "国际视野",
    "身心健康",
    "数理基础",
    "人文经典",
    "艺术鉴赏",
    "文化根脉",
    "四史",
];

const SISHI_MARKS: &[&str] = &[
    "四史",
    "党史",
    "新中国史",
    "中华人民共和国史",
    "改革开放史",
    "社会主义发展史",
];

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "启用后持续检查目标是否空闲, 空闲后再退选或选课. 盲抢监视博雅小类, 有空闲且不冲突就选"
}

pub fn enqueue(plan: Plan, spec: WatchSpec, _open_at: Option<i64>) -> Job {
    rush::enqueue_job(JobKind::Watch, plan, Some(spec), None)
}

pub const UNTAGGED_LABEL: &str = "无tag";

const SEED_COURSE_TAGS: &[&str] = &["美育实践类课程", "劳动教育课程", "教师教育博雅"];

pub fn boya_kinds() -> Vec<(&'static str, &'static str)> {
    vec![("XGXK", "博雅")]
}

pub fn known_course_tags() -> Vec<String> {
    let mut tags: Vec<String> = SEED_COURSE_TAGS
        .iter()
        .map(|item| (*item).to_string())
        .collect();
    for tag in store::cached_course_tags() {
        if !tags.iter().any(|item| item == &tag) {
            tags.push(tag);
        }
    }
    for course in store::cached_catalog(CourseKind::Public) {
        for tag in course.tags {
            if !tags.iter().any(|item| item == &tag) {
                tags.push(tag);
            }
        }
    }
    tags
}

pub fn boya_subcategories() -> Vec<(&'static str, &'static str)> {
    vec![
        ("01", "人文与社会"),
        ("02", "科技与社会\\科技与自然"),
        ("03", "艺术与人生\\艺术与审美"),
        ("06", "创新与创业"),
        ("08", "国际视野与文明互鉴"),
        ("09", "身心健康与生命关怀"),
        ("10", "数理基础与科学技术"),
        ("11", "人文经典与社会研究"),
        ("12", "艺术鉴赏与审美体验"),
        ("13", "文化根脉与家国情怀"),
        (SISHI_CODE, "四史"),
    ]
}

#[derive(Clone, Debug)]
pub struct BlindTarget {
    pub teaching_class_id: String,
    pub course_number: String,
    pub course_name: String,
}

#[derive(Clone, Debug)]
pub enum BlindScan {
    Limit(String),
    Wait(String),
    Grab(BlindTarget),
}

pub fn scan_blind(
    school: &School,
    session: &Session,
    spec: &BlindWatch,
) -> Result<BlindScan, String> {
    if !phase::batch_started(&session.student) {
        return Ok(BlindScan::Wait("选课尚未开放".to_string()));
    }
    let selected = phase::selected(school, &session.student, &session.token)?;
    if let Some(message) = boya_limit_message(&selected) {
        return Ok(BlindScan::Limit(message));
    }
    let held_numbers: HashSet<String> = selected
        .iter()
        .filter(|item| !item.is_test)
        .map(|item| item.course_number.clone())
        .filter(|item| !item.is_empty())
        .collect();
    let held_ids: HashSet<String> = selected
        .iter()
        .map(|item| item.teaching_class_id.clone())
        .filter(|item| !item.is_empty())
        .collect();
    let query = CourseQuery {
        kind: CourseKind::Public,
        conflict: "0".to_string(),
        capacity: "0".to_string(),
        public_category: if spec.category == SISHI_CODE {
            String::new()
        } else {
            spec.category.clone()
        },
        ..CourseQuery::default()
    };
    let page = school.all_courses(&session.student, &session.token, &query)?;
    store::merge_catalog(CourseKind::Public, &page.courses);
    store::remember_course_tags(
        page.courses
            .iter()
            .flat_map(|course| course.tags.iter().cloned()),
    );
    let mut skipped_test = 0usize;
    for course in &page.courses {
        if !course_in_scope(course, spec) {
            continue;
        }
        if !tags_allowed(course, spec) {
            continue;
        }
        if course.selected || held_numbers.contains(&course.number) {
            continue;
        }
        for class in &course.classes {
            if class.is_test || class.has_test {
                skipped_test += 1;
                continue;
            }
            if class.id.is_empty()
                || class_full(class)
                || class.conflict
                || class.chosen
                || !class.can_operate
            {
                continue;
            }
            if held_ids.contains(&class.id) {
                continue;
            }
            if let Err(err) = school.can_choose(&session.student, &session.token, &class.id) {
                if api::session_expired(&err) {
                    return Err(err);
                }
                continue;
            }
            return Ok(BlindScan::Grab(BlindTarget {
                teaching_class_id: class.id.clone(),
                course_number: if class.course_number.is_empty() {
                    course.number.clone()
                } else {
                    class.course_number.clone()
                },
                course_name: if class.course_name.is_empty() {
                    course.name.clone()
                } else {
                    class.course_name.clone()
                },
            }));
        }
    }
    let wait = if skipped_test > 0 {
        format!("博雅 {} 暂无空闲且不冲突的课, 带实验的班先跳过", spec.label)
    } else {
        format!("博雅 {} 暂无空闲且不冲突的课", spec.label)
    };
    Ok(BlindScan::Wait(wait))
}

pub fn choose_blind(
    school: &School,
    session: &Session,
    target: &BlindTarget,
) -> Result<BlindScan, String> {
    match phase::choose(
        school,
        &session.student,
        &session.token,
        CourseKind::Public,
        &target.teaching_class_id,
        "1",
        None,
    ) {
        Ok(message) => {
            let selected = phase::selected(school, &session.student, &session.token)?;
            if let Some(limit) = boya_limit_message(&selected) {
                return Ok(BlindScan::Limit(format!(
                    "已选 {} {}, {limit}",
                    target.course_number, target.course_name
                )));
            }
            Ok(BlindScan::Wait(format!(
                "已选 {} {}, 继续监视. {message}",
                target.course_number, target.course_name
            )))
        }
        Err(err) if boya_limit_error(&err) => Ok(BlindScan::Limit(err)),
        Err(err) if api::session_expired(&err) => Err(err),
        Err(err) => Ok(BlindScan::Wait(format!("{err}, 继续监视"))),
    }
}

pub fn boya_limit_error(message: &str) -> bool {
    message.contains("博雅课程限选")
        || message.contains("门数或学分")
        || (message.contains("限选") && (message.contains('门') || message.contains("学分")))
}

fn boya_limit_message(selected: &[VolunteerItem]) -> Option<String> {
    let (count, credit_cents) = boya_progress(selected);
    if count >= BOYA_MAX_COURSES || credit_cents >= BOYA_MAX_CREDIT_CENTS {
        Some(format!(
            "博雅已达限制: 已选 {count} 门, {} 学分, 最多 3 门或 7 学分",
            credit_label(credit_cents)
        ))
    } else {
        None
    }
}

fn boya_progress(selected: &[VolunteerItem]) -> (usize, i32) {
    let catalog: HashSet<String> = store::cached_catalog(CourseKind::Public)
        .into_iter()
        .map(|course| course.number)
        .filter(|item| !item.is_empty())
        .collect();
    let mut credits: HashMap<String, i32> = HashMap::new();
    for item in selected {
        if item.is_test || item.course_number.is_empty() {
            continue;
        }
        if !is_boya_item(item, &catalog) {
            continue;
        }
        credits
            .entry(item.course_number.clone())
            .or_insert_with(|| credit_cents(&item.credit));
    }
    let count = credits.len();
    let credit_cents = credits.values().copied().sum();
    (count, credit_cents)
}

fn is_boya_item(item: &VolunteerItem, catalog: &HashSet<String>) -> bool {
    if catalog.contains(&item.course_number) {
        return true;
    }
    BOYA_LABELS
        .iter()
        .any(|label| item.category.contains(label) || item.nature.contains(label))
}

fn tags_allowed(course: &Course, spec: &BlindWatch) -> bool {
    if course.tags.is_empty() {
        return spec.allow_untagged;
    }
    course
        .tags
        .iter()
        .all(|tag| spec.tags.iter().any(|item| item == tag))
}

fn course_in_scope(course: &Course, spec: &BlindWatch) -> bool {
    if spec.category == SISHI_CODE {
        return is_sishi(course);
    }
    label_matches(&course.category, &spec.label)
}

fn is_sishi(course: &Course) -> bool {
    let text = format!("{} {}", course.name, course.category);
    SISHI_MARKS.iter().any(|mark| text.contains(mark))
}

fn label_matches(category: &str, label: &str) -> bool {
    let category = category.trim();
    if category.is_empty() {
        return false;
    }
    if category.contains(label) || label.contains(category) {
        return true;
    }
    label.split(['\\', '/']).any(|part| {
        let part = part.trim();
        part.chars().count() >= 2 && category.contains(part)
    })
}

fn class_full(class: &TeachingClass) -> bool {
    if class.full {
        return true;
    }
    match (
        class.capacity.parse::<i32>(),
        class.selected_count.parse::<i32>(),
    ) {
        (Ok(capacity), Ok(selected)) if capacity > 0 && selected >= capacity => true,
        _ => false,
    }
}

fn credit_cents(text: &str) -> i32 {
    let text = text.trim();
    if text.is_empty() {
        return 0;
    }
    if let Some((whole, frac)) = text.split_once('.') {
        let whole = whole.parse::<i32>().unwrap_or(0);
        let mut frac = frac.chars().take(2).collect::<String>();
        if frac.len() == 1 {
            frac.push('0');
        }
        whole * 100 + frac.parse::<i32>().unwrap_or(0)
    } else {
        text.parse::<i32>().unwrap_or(0) * 100
    }
}

fn credit_label(cents: i32) -> String {
    if cents % 100 == 0 {
        format!("{}", cents / 100)
    } else if cents % 10 == 0 {
        format!("{:.1}", cents as f32 / 100.0)
    } else {
        format!("{:.2}", cents as f32 / 100.0)
    }
}
