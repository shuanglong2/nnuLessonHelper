use crate::kernel::{Plan, WatchSpec};
use crate::rush;
use crate::store::{Job, JobKind};

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "启用后持续检查目标是否空闲, 空闲后再退选或选课"
}

pub fn enqueue(plan: Plan, spec: WatchSpec, _open_at: Option<i64>) -> Job {
    rush::enqueue_job(JobKind::Watch, plan, Some(spec), None)
}
