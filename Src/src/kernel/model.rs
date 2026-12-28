use serde::{Deserialize, Serialize};

use crate::api::CourseKind;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CourseNode {
    pub teaching_class_id: String,
    pub label: String,
    pub group: String,
    pub kind: CourseKind,
    pub rank: i32,
    pub selected: bool,
    pub target: bool,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub course_number: String,
    #[serde(default)]
    pub day: u32,
    #[serde(default)]
    pub begin_section: u32,
    #[serde(default)]
    pub end_section: u32,
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub has_test: bool,
    #[serde(default)]
    pub test_teaching_class_id: String,
    #[serde(default)]
    pub slots: Vec<(u32, u32, u32)>,
    #[serde(default)]
    pub kind_resolved: bool,
}

impl Default for CourseNode {
    fn default() -> Self {
        Self {
            teaching_class_id: String::new(),
            label: String::new(),
            group: String::new(),
            kind: CourseKind::Recommend,
            rank: 0,
            selected: false,
            target: false,
            x: 0.0,
            y: 0.0,
            course_number: String::new(),
            day: 0,
            begin_section: 0,
            end_section: 0,
            full: false,
            has_test: false,
            test_teaching_class_id: String::new(),
            slots: Vec::new(),
            kind_resolved: false,
        }
    }
}

impl CourseNode {
    pub fn meetings(&self) -> Vec<(u32, u32, u32)> {
        if !self.slots.is_empty() {
            return self.slots.clone();
        }
        if self.day != 0 && self.begin_section != 0 {
            vec![(
                self.day,
                self.begin_section,
                self.end_section.max(self.begin_section),
            )]
        } else {
            Vec::new()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bundle {
    pub id: String,
    pub from: Vec<String>,
    pub to: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Topology {
    pub name: String,
    pub nodes: Vec<CourseNode>,
    pub conflicts: Vec<(String, String)>,
    #[serde(default)]
    pub replace_edges: Vec<(String, String)>,
    pub bundles: Vec<Bundle>,
    pub allow_empty: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Grab,
    Restore,
    Fallback,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Grab => "待抢",
            Self::Restore => "原课",
            Self::Fallback => "回退",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepOp {
    Check,
    Delete,
    Add,
}

impl StepOp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "检查",
            Self::Delete => "退课",
            Self::Add => "选课",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanStep {
    pub op: StepOp,
    pub teaching_class_id: String,
    pub note: String,
    pub failover: Vec<PlanStep>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathCost {
    pub max_empty: i32,
    pub empty_time: i32,
    pub risky_deletes: i32,
    pub length: i32,
}

impl PathCost {
    pub fn label(&self) -> String {
        format!(
            "k={}  T={}  R={}  L={}",
            self.max_empty, self.empty_time, self.risky_deletes, self.length
        )
    }
}

impl PartialOrd for PathCost {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PathCost {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.max_empty
            .cmp(&other.max_empty)
            .then(self.empty_time.cmp(&other.empty_time))
            .then(self.risky_deletes.cmp(&other.risky_deletes))
            .then(self.length.cmp(&other.length))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub name: String,
    pub success: bool,
    pub error: String,
    pub sequential_only: bool,
    pub steps: Vec<PlanStep>,
    pub target: Vec<String>,
    pub theoretical: Vec<String>,
    pub warnings: Vec<String>,
    pub cost: PathCost,
    pub topology: Topology,
}

impl Plan {
    pub fn failed(name: impl Into<String>, error: impl Into<String>, topology: Topology) -> Self {
        Self {
            name: name.into(),
            success: false,
            error: error.into(),
            sequential_only: true,
            steps: Vec::new(),
            target: Vec::new(),
            theoretical: Vec::new(),
            warnings: Vec::new(),
            cost: PathCost::default(),
            topology,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecReport {
    pub ok: bool,
    pub message: String,
    pub log: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlindWatch {
    #[serde(default = "default_boya_kind")]
    pub kind: String,
    pub category: String,
    pub label: String,
    #[serde(default = "default_true")]
    pub allow_untagged: bool,
    #[serde(default)]
    pub tags: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_boya_kind() -> String {
    "博雅".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchSpec {
    pub require_capacity: bool,
    pub require_conflict: bool,
    pub interval_ms: u64,
    #[serde(default)]
    pub blind: Option<BlindWatch>,
}

impl Default for WatchSpec {
    fn default() -> Self {
        Self {
            require_capacity: true,
            require_conflict: true,
            interval_ms: 2000,
            blind: None,
        }
    }
}
