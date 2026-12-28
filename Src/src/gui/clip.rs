use crate::api::CourseKind;

#[derive(Clone, Debug, Default)]
pub struct ClassClip {
    pub course_number: String,
    pub kind: Option<CourseKind>,
    pub teaching_class_id: String,
}

pub fn format_class_clip(course_number: &str, kind: CourseKind, teaching_class_id: &str) -> String {
    format!(
        "课程编号: {course_number}\n课程类型: {}\n教学班编号: {teaching_class_id}",
        kind.short_label()
    )
}

pub fn parse_class_clip(raw: &str) -> ClassClip {
    let mut clip = ClassClip::default();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(value) = labeled_value(line, &["课程编号", "课号"]) {
            clip.course_number = value;
            continue;
        }
        if let Some(value) = labeled_value(line, &["课程类型", "类别", "课种"]) {
            clip.kind = kind_from_text(&value);
            continue;
        }
        if let Some(value) = labeled_value(line, &["教学班编号", "教学班"]) {
            clip.teaching_class_id = sanitize_clip_id(&value);
            continue;
        }
    }
    if clip.teaching_class_id.is_empty() {
        let compact = sanitize_clip_id(raw);
        if compact.len() >= 21 {
            clip.teaching_class_id = compact;
        }
    }
    clip
}

pub fn kind_from_text(raw: &str) -> Option<CourseKind> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    CourseKind::ALL.into_iter().find(|kind| {
        text.eq_ignore_ascii_case(kind.code())
            || text == kind.label()
            || text == kind.short_label()
            || text == kind.label().trim_end_matches("课程")
    })
}

fn labeled_value(line: &str, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(rest) = line.strip_prefix(key) {
            let value = rest
                .trim()
                .trim_start_matches([':', '：', '=', ' '])
                .trim()
                .to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

fn sanitize_clip_id(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}
