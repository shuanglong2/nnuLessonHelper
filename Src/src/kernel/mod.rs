mod exec;
mod model;
mod solver;

pub use exec::{check_ready, execute, execute_rush};
pub use model::{
    Bundle, CourseNode, ExecReport, PathCost, Plan, PlanStep, Role, StepOp, Topology, WatchSpec,
    course_number_from_class_id,
};
pub use solver::{parse_meetings, quick_topologies, simple_plan, solve};

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "Kernel 负责求解、顺序执行、Failover 和 Rollback. 只有抢课和监视走这里"
}
