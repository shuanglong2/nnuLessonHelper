use crate::api::{self, CourseKind, School, Student, VolunteerItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectPhase {
    Preselect,
    Direct,
}

impl SelectPhase {
    pub fn from_type_code(type_code: &str) -> Self {
        let code = type_code.trim();
        if code == "02" || code == "2" {
            Self::Direct
        } else {
            Self::Preselect
        }
    }

    pub fn of(student: &Student) -> Self {
        if !student.type_code.is_empty() {
            return Self::from_type_code(&student.type_code);
        }
        if student.type_name.contains("正选")
            || student.type_name.contains("补选")
            || student.batch_name.contains("正选")
            || student.batch_name.contains("补选")
        {
            return Self::Direct;
        }
        Self::Preselect
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Preselect => "预选",
            Self::Direct => "正选/补选",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Preselect => "预选只能添加志愿, 结束后统一抽签",
            Self::Direct => "正选和补选提交后立即得到结果",
        }
    }

    pub fn entry_page(self) -> &'static str {
        match self {
            Self::Preselect => "curriculavariable.do",
            Self::Direct => "grablessons.do",
        }
    }

    pub fn choose_label(self) -> &'static str {
        match self {
            Self::Preselect => "添加志愿",
            Self::Direct => "选课",
        }
    }

    pub fn drop_label(self) -> &'static str {
        match self {
            Self::Preselect => "退选志愿",
            Self::Direct => "退课",
        }
    }

    pub fn selected_label(self) -> &'static str {
        match self {
            Self::Preselect => "已选志愿",
            Self::Direct => "已选课程",
        }
    }

    pub fn choose_ok(self) -> &'static str {
        match self {
            Self::Preselect => "提交志愿成功",
            Self::Direct => "添加选课成功",
        }
    }

    pub fn drop_ok(self) -> &'static str {
        match self {
            Self::Preselect => "退选成功",
            Self::Direct => "删除选课成功",
        }
    }
}

pub fn batch_started(student: &Student) -> bool {
    if !student.can_select {
        return false;
    }
    match (
        api::parse_school_time(&student.current_time),
        api::parse_school_time(&student.begin_time),
    ) {
        (Some(now), Some(begin)) => now >= begin,
        _ => student.can_select,
    }
}

pub fn choose(
    school: &School,
    student: &Student,
    token: &str,
    kind: CourseKind,
    teaching_class_id: &str,
    volunteer: &str,
    test_teaching_class_id: Option<&str>,
) -> Result<String, String> {
    let phase = SelectPhase::of(student);
    retry_manual(|| {
        if school
            .holds_class(student, token, teaching_class_id)
            .unwrap_or(false)
        {
            return Ok(phase.choose_ok().to_string());
        }
        let result = match phase {
            SelectPhase::Preselect => school.add_volunteer(
                student,
                token,
                kind,
                teaching_class_id,
                volunteer,
                test_teaching_class_id,
            ),
            SelectPhase::Direct => school.add_course(
                student,
                token,
                kind,
                teaching_class_id,
                test_teaching_class_id,
                phase.choose_ok(),
            ),
        };
        match result {
            Ok(message) => match school.holds_class(student, token, teaching_class_id) {
                Ok(true) => Ok(message),
                Ok(false) => Err("选课结果未确认, 请核对该班是否已选".to_string()),
                Err(err) => Err(err),
            },
            Err(err) if api::already_held(&err) => {
                if school
                    .holds_class(student, token, teaching_class_id)
                    .unwrap_or(false)
                {
                    Ok(phase.choose_ok().to_string())
                } else {
                    Err("已选同课其他教学班, 请先退旧班".to_string())
                }
            }
            Err(_)
                if school
                    .holds_class(student, token, teaching_class_id)
                    .unwrap_or(false) =>
            {
                Ok(phase.choose_ok().to_string())
            }
            Err(err) => Err(err),
        }
    })
}

pub fn drop_course(
    school: &School,
    student: &Student,
    token: &str,
    teaching_class_id: &str,
) -> Result<String, String> {
    let phase = SelectPhase::of(student);
    retry_manual(|| {
        if school
            .holds_class(student, token, teaching_class_id)
            .map(|held| !held)
            .unwrap_or(false)
        {
            return Ok(phase.drop_ok().to_string());
        }
        match school.delete_volunteer(student, token, teaching_class_id, phase.drop_ok()) {
            Ok(message) => match school.holds_class(student, token, teaching_class_id) {
                Ok(false) => Ok(message),
                Ok(true) => Err("退课结果未确认, 请核对该班是否已退".to_string()),
                Err(err) => Err(err),
            },
            Err(err) if api::already_dropped(&err) => {
                match school.holds_class(student, token, teaching_class_id) {
                    Ok(false) => Ok(phase.drop_ok().to_string()),
                    Ok(true) => Err("退课结果未确认, 请核对该班是否已退".to_string()),
                    Err(err) => Err(err),
                }
            }
            Err(_)
                if school
                    .holds_class(student, token, teaching_class_id)
                    .map(|held| !held)
                    .unwrap_or(false) =>
            {
                Ok(phase.drop_ok().to_string())
            }
            Err(err) => Err(err),
        }
    })
}

fn retry_manual(mut op: impl FnMut() -> Result<String, String>) -> Result<String, String> {
    let started = std::time::Instant::now();
    loop {
        match op() {
            Ok(message) => return Ok(message),
            Err(err) if api::fatal(&err) || api::not_open(&err) => return Err(err),
            Err(err) if api::retryable(&err) || api::inconclusive(&err) => {
                if started.elapsed() >= std::time::Duration::from_secs(90) {
                    return Err(err);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(err) => return Err(err),
        }
    }
}

pub fn selected(
    school: &School,
    student: &Student,
    token: &str,
) -> Result<Vec<VolunteerItem>, String> {
    match SelectPhase::of(student) {
        SelectPhase::Preselect => school.volunteers(student, token),
        SelectPhase::Direct => school.course_results(student, token),
    }
}

pub fn held_ids(school: &School, student: &Student, token: &str) -> Result<Vec<String>, String> {
    selected(school, student, token).map(|items| {
        items
            .into_iter()
            .filter(|item| !item.is_test)
            .map(|item| item.teaching_class_id)
            .collect()
    })
}

pub fn selected_count(items: &[VolunteerItem]) -> usize {
    items.iter().filter(|item| !item.is_test).count()
}
