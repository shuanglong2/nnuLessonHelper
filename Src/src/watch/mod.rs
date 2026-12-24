use crate::kernel::{Plan, WatchSpec};
use crate::rush;
use crate::store::{Job, JobKind};

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "监视余量和冲突, 条件满足后把计划交给 Kernel"
}

pub fn enqueue(plan: Plan, spec: WatchSpec, open_at: Option<i64>) -> Job {
    rush::enqueue_job(JobKind::Watch, plan, Some(spec), open_at)
}
