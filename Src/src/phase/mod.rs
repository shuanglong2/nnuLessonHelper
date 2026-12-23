use crate::api::{CourseKind, School, Student, VolunteerItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectPhase {
    Preselect,
    Direct,
}

impl SelectPhase {
    pub fn from_batch_type(batch_type: &str) -> Self {
        if batch_type == "02" {
            Self::Direct
        } else {
            Self::Preselect
        }
    }

    pub fn of(student: &Student) -> Self {
        Self::from_batch_type(&student.batch_type)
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
            Self::Direct => "选课成功",
        }
    }

    pub fn drop_ok(self) -> &'static str {
        match self {
            Self::Preselect => "退选成功",
            Self::Direct => "退课成功",
        }
    }
}

pub fn choose(
    school: &School,
    student: &Student,
    token: &str,
    kind: CourseKind,
    teaching_class_id: &str,
    volunteer: &str,
) -> Result<String, String> {
    let phase = SelectPhase::of(student);
    match phase {
        SelectPhase::Preselect => school.add_volunteer(
            student,
            token,
            kind,
            teaching_class_id,
            volunteer,
            phase.choose_ok(),
        ),
        SelectPhase::Direct => school.add_volunteer(
            student,
            token,
            kind,
            teaching_class_id,
            "1",
            phase.choose_ok(),
        ),
    }
}

pub fn drop_course(
    school: &School,
    student: &Student,
    token: &str,
    teaching_class_id: &str,
) -> Result<String, String> {
    let phase = SelectPhase::of(student);
    school.delete_volunteer(student, token, teaching_class_id, phase.drop_ok())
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
