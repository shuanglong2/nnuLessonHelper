mod exec;
mod model;
mod operate;
mod solver;

pub use exec::{bind_plan_kinds, check_ready, execute, execute_rush, needs_kind_bind};
pub use model::{
    Bundle, CourseNode, ExecReport, PathCost, Plan, PlanStep, Role, StepOp, Topology, WatchSpec,
};
pub use operate::{
    cached_ids, operate, snapshot_ids, start_poller, stop_poller, with_job_stop, OperateReq,
};
pub use solver::{QuickClass, parse_meetings, quick_topologies, simple_plan, solve};

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "Kernel 负责求解、顺序执行、Failover 和 Rollback. 只有抢课和监视走这里"
}
