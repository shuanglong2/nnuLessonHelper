use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{AppView, GREEN, HINT, LINE, RED, TEXT};
use super::blind::BlindView;
use super::graph::{SolveOpen, SolveView};
use super::quick::QuickView;
use crate::kernel::StepOp;
use crate::link;
use crate::rush;
use crate::store::{Job, JobKind, JobStatus, OpStatus};

pub struct MissionUi {
    pub jobs: Vec<Job>,
    pub daemon_running: bool,
    pub expanded: Vec<String>,
}

impl MissionUi {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {
            jobs: Vec::new(),
            daemon_running: false,
            expanded: Vec::new(),
        }
    }
}

impl AppView {
    pub(crate) fn refresh_queue_async(&mut self, cx: &mut Context<Self>) {
        if self.mission_refreshing {
            return;
        }
        self.mission_refreshing = true;
        cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_spawn(async move { (link::list_jobs(), rush::daemon_running()) })
                .await;
            this.update(cx, |this, cx| {
                this.mission_refreshing = false;
                if let Ok(jobs) = snapshot.0 {
                    this.mission.jobs = jobs;
                }
                this.mission.daemon_running = snapshot.1;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn start_daemon_async(&mut self, cx: &mut Context<Self>) {
        self.status = "正在启动 Daemon".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { rush::start_daemon() })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.status = "已启动 Daemon".into(),
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
            this.update(cx, |this, cx| this.refresh_queue_async(cx))
                .ok();
        })
        .detach();
    }

    pub(crate) fn stop_daemon_async(&mut self, cx: &mut Context<Self>) {
        self.status = "正在关闭 Daemon".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move { rush::stop_daemon() })
                .await;
            this.update(cx, |this, cx| {
                this.status = "已关闭 Daemon".into();
                cx.notify();
            })
            .ok();
            this.update(cx, |this, cx| this.refresh_queue_async(cx))
                .ok();
        })
        .detach();
    }

    pub(crate) fn queue_page(&mut self, kind: JobKind, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap_2();
        let jobs: Vec<_> = self
            .mission
            .jobs
            .iter()
            .filter(|job| job.kind == kind)
            .cloned()
            .collect();
        if jobs.is_empty() {
            list = list.child(
                div()
                    .text_color(rgb(HINT))
                    .child("还没有任务. 用快速添加简单退选, 或用求解画关系图"),
            );
        }
        for job in jobs {
            let expanded = self.mission.expanded.iter().any(|id| id == &job.id);
            list = list.child(Self::job_card(
                job,
                expanded,
                self.mission.daemon_running,
                self.server_health.logged_in,
                cx,
            ));
        }

        div()
            .id(SharedString::from(format!("queue-{}", kind.label())))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll()
            .child(
                GroupBox::new()
                    .fill()
                    .title(format!("{}  列队", kind.label()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_color(rgb(HINT)).child(
                                if !self.server_health.logged_in {
                                    "请先登录. 登录前抢课和监视保持冻结"
                                } else if self.mission.daemon_running {
                                    "后台正在运行. 新任务入队后是暂停, 在卡片上启动才会执行"
                                } else {
                                    "后台未运行. 任务可在这里管理, Daemon 请到高级启动"
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "queue-quick-{}",
                                            kind.label()
                                        )))
                                        .primary()
                                        .label("快速")
                                        .disabled(!self.server_health.logged_in)
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_quick_window(kind, cx)
                                            }),
                                        ),
                                    )
                                    .when(kind == JobKind::Watch, |this| {
                                        this.child(
                                            Button::new("queue-blind")
                                                .label("盲抢")
                                                .disabled(!self.server_health.logged_in)
                                                .on_click(
                                                    cx.listener(|this, _, _, cx| {
                                                        this.open_blind_window(cx)
                                                    }),
                                                ),
                                        )
                                    })
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "queue-solve-{}",
                                            kind.label()
                                        )))
                                        .label("求解")
                                        .disabled(!self.server_health.logged_in)
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_solve_window(kind, cx)
                                            }),
                                        ),
                                    )
                                    .child(Button::new("queue-refresh").label("刷新").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.refresh_queue_async(cx);
                                        }),
                                    )),
                            ),
                    ),
            )
            .child(list)
            .child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn job_card(
        job: Job,
        expanded: bool,
        daemon_running: bool,
        logged_in: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = job.id.clone();
        let pause_id = id.clone();
        let start_id = id.clone();
        let delete_id = id.clone();
        let expand_id = id.clone();
        let mut steps = div().flex().flex_col().gap_1();
        if job.is_blind() {
            let label = job
                .watch
                .as_ref()
                .and_then(|spec| spec.blind.as_ref())
                .map(|item| item.label.clone())
                .unwrap_or_else(|| "博雅".to_string());
            steps = steps.child(div().text_color(rgb(HINT)).child(format!(
                "监视博雅 {label}, 新开放或变空闲且不冲突就选, 满 3 门或 7 学分停止"
            )));
            if let Some(blind) = job.watch.as_ref().and_then(|spec| spec.blind.as_ref()) {
                let mut tags = Vec::new();
                if blind.allow_untagged {
                    tags.push("无tag".to_string());
                }
                tags.extend(blind.tags.iter().cloned());
                let tag_text = if tags.is_empty() {
                    "未勾选标签".to_string()
                } else {
                    tags.join(", ")
                };
                steps = steps.child(
                    div()
                        .text_color(rgb(HINT))
                        .child(format!("标签 [{tag_text}]")),
                );
            }
        } else if job.is_quick() && !job.ops.is_empty() {
            for op in &job.ops {
                let title = match op.op {
                    StepOp::Delete => "退课",
                    StepOp::Add => "选课",
                    StepOp::Check => "检查",
                };
                let info = [
                    op.teaching_class_id.clone(),
                    op.course_number.clone(),
                    op.kind_label.clone(),
                ]
                .into_iter()
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
                .join("  ");
                steps = steps.child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_color(rgb(TEXT))
                                .child(format!("{title}  {info}")),
                        )
                        .child(
                            div()
                                .text_color(rgb(op_color(op.status)))
                                .child(op.status.label()),
                        ),
                );
                if !op.message.is_empty() && op.status == OpStatus::Failed {
                    steps = steps.child(div().text_color(rgb(HINT)).child(op.message.clone()));
                }
            }
        } else {
            let step_limit = if expanded {
                job.plan.steps.len()
            } else {
                job.plan.steps.len().min(4)
            };
            for (index, step) in job.plan.steps.iter().take(step_limit).enumerate() {
                steps = steps.child(div().text_color(rgb(TEXT)).child(format!(
                    "{}. {}  {}  {}",
                    index + 1,
                    step.op.label(),
                    step.teaching_class_id,
                    step.note
                )));
            }
            if !expanded && job.plan.steps.len() > 4 {
                steps = steps.child(
                    div()
                        .text_color(rgb(HINT))
                        .child(format!("还有 {} 步, 展开后查看", job.plan.steps.len() - 4)),
                );
            }
            if matches!(job.status, JobStatus::Succeeded | JobStatus::Failed) {
                if !job.path.is_empty() {
                    steps = steps.child(div().text_color(rgb(HINT)).child("实际路径"));
                    for line in &job.path {
                        steps = steps.child(div().text_color(rgb(TEXT)).child(line.clone()));
                    }
                }
                steps = steps.child(div().text_color(rgb(HINT)).child(format!(
                    "开始 [{}]    结束 [{}]",
                    job.before.join(", "),
                    job.after.join(", ")
                )));
                if !job.added.is_empty() || !job.dropped.is_empty() {
                    steps = steps.child(div().text_color(rgb(TEXT)).child(format!(
                        "新增 [{}]    去掉 [{}]",
                        job.added.join(", "),
                        job.dropped.join(", ")
                    )));
                }
                if job.used_fallback {
                    steps = steps.child(div().text_color(rgb(HINT)).child("已使用回退路径"));
                }
            }
        }
        let mut logs = div().flex().flex_col().gap_1();
        let log_iter: Vec<_> = if expanded {
            job.log.clone()
        } else {
            job.log.iter().rev().take(3).rev().cloned().collect()
        };
        for line in log_iter {
            logs = logs.child(div().text_color(rgb(HINT)).child(line));
        }

        div()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(div().text_color(rgb(TEXT)).child(job.name.clone()))
                    .child(status_tag(job.status)),
            )
            .child(div().text_color(rgb(HINT)).child(job.message.clone()))
            .child(div().text_color(rgb(HINT)).child(if job.is_blind() {
                job_time_label(&job)
            } else {
                format!(
                    "目标 [{}]    {}    {} 步",
                    job.plan.target.join(", "),
                    job_time_label(&job),
                    job.plan.steps.len()
                )
            }))
            .child(steps)
            .when(!job.log.is_empty(), |this| this.child(logs))
            .when(job.status == JobStatus::Running, |this| {
                this.child(
                    div()
                        .text_color(rgb(HINT))
                        .child("执行中不能暂停或删除, 等本轮结束后再管理"),
                )
            })
            .when(job.status == JobStatus::Queued && !daemon_running, |this| {
                this.child(
                    div()
                        .text_color(rgb(HINT))
                        .child("任务已启动, 但后台未运行, 请到高级启动 Daemon"),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("start-{id}")))
                            .primary()
                            .label("启动")
                            .disabled(!job.status.can_start() || !logged_in)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = start_id.clone();
                                this.status = "正在启动任务".into();
                                cx.notify();
                                cx.spawn(async move |this, cx| {
                                    let started = cx
                                        .background_spawn(async move { link::start_job(&id) })
                                        .await;
                                    this.update(cx, |this, cx| {
                                        this.status = if started {
                                            if this.mission.daemon_running {
                                                "任务已启动".into()
                                            } else {
                                                "任务已启动, 请到高级启动 Daemon".into()
                                            }
                                        } else {
                                            "当前状态不能启动".into()
                                        };
                                        cx.notify();
                                    })
                                    .ok();
                                    this.update(cx, |this, cx| this.refresh_queue_async(cx))
                                        .ok();
                                })
                                .detach();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("pause-{id}")))
                            .label("暂停")
                            .disabled(!job.status.can_pause())
                            .on_click(cx.listener(move |_this, _, _, cx| {
                                let id = pause_id.clone();
                                cx.spawn(async move |this, cx| {
                                    let paused = cx
                                        .background_spawn(async move { link::pause_job(&id) })
                                        .await;
                                    this.update(cx, |this, cx| {
                                        this.status = if paused {
                                            "任务已暂停".into()
                                        } else {
                                            "当前状态不能暂停".into()
                                        };
                                        cx.notify();
                                    })
                                    .ok();
                                    this.update(cx, |this, cx| this.refresh_queue_async(cx))
                                        .ok();
                                })
                                .detach();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("delete-{id}")))
                            .danger()
                            .label("删除")
                            .disabled(!job.status.can_delete())
                            .on_click(cx.listener(move |_this, _, _, cx| {
                                let id = delete_id.clone();
                                cx.spawn(async move |this, cx| {
                                    let job_id = id.clone();
                                    let deleted = cx
                                        .background_spawn(async move { link::delete_job(&job_id) })
                                        .await;
                                    this.update(cx, |this, cx| {
                                        if deleted {
                                            this.mission.expanded.retain(|item| item != &id);
                                            this.status = "任务已删除".into();
                                        } else {
                                            this.status = "执行中的任务不能删除".into();
                                        }
                                        cx.notify();
                                    })
                                    .ok();
                                    this.update(cx, |this, cx| this.refresh_queue_async(cx))
                                        .ok();
                                })
                                .detach();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("expand-{id}")))
                            .label(if expanded { "收起" } else { "展开" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(index) = this
                                    .mission
                                    .expanded
                                    .iter()
                                    .position(|item| item == &expand_id)
                                {
                                    this.mission.expanded.remove(index);
                                } else {
                                    this.mission.expanded.push(expand_id.clone());
                                }
                                cx.notify();
                            })),
                    ),
            )
    }

    fn open_blind_window(&mut self, cx: &mut Context<Self>) {
        let host = cx.entity().downgrade();
        let options = task_window_options("监视  盲抢".to_string(), 560., 620., &mut *cx);
        gpui_kit::open_window(options, &mut *cx, move |window, cx| {
            cx.new(|cx| BlindView::new(host, window, cx))
        })
        .detach();
    }

    fn open_quick_window(&mut self, kind: JobKind, cx: &mut Context<Self>) {
        let host = cx.entity().downgrade();
        let student = self.session.as_ref().map(|session| session.student.clone());
        let title = format!("{}  快速任务", kind.label());
        let options = task_window_options(title, 640., 620., &mut *cx);
        gpui_kit::open_window(options, &mut *cx, move |window, cx| {
            cx.new(|cx| QuickView::new(kind, host, student, window, cx))
        })
        .detach();
    }

    fn open_solve_window(&mut self, kind: JobKind, cx: &mut Context<Self>) {
        let host = cx.entity().downgrade();
        let student = self.session.as_ref().map(|session| session.student.clone());
        let selected = self.selected.clone();
        let timetable = self.timetable.clone();
        let title = format!("{}  求解任务", kind.label());
        let options = task_window_options(title, 1280., 820., &mut *cx);
        gpui_kit::open_window(options, &mut *cx, move |window, cx| {
            cx.new(|cx| {
                SolveView::new(
                    SolveOpen {
                        kind,
                        host,
                        student,
                        selected,
                        timetable,
                    },
                    window,
                    cx,
                )
            })
        })
        .detach();
    }
}

fn op_color(status: OpStatus) -> u32 {
    match status {
        OpStatus::Succeeded => GREEN,
        OpStatus::Failed => RED,
        OpStatus::Running => TEXT,
        OpStatus::Waiting => HINT,
    }
}

fn status_tag(status: JobStatus) -> Tag {
    match status {
        JobStatus::Queued | JobStatus::Waiting => Tag::info().child(status.label()),
        JobStatus::Running => Tag::primary().child(status.label()),
        JobStatus::Paused => Tag::warning().child(status.label()),
        JobStatus::Succeeded => Tag::success().child(status.label()),
        JobStatus::Failed => Tag::danger().child(status.label()),
        JobStatus::Cancelled => Tag::secondary().child(status.label()),
    }
}

fn job_time_label(job: &Job) -> String {
    if job.is_blind() {
        return "盲抢: 平时 5 秒, 整点半点前后 30 秒改为 1 秒".to_string();
    }
    if job.kind == JobKind::Watch {
        return "监视: 空闲后执行, 平时 5 秒, 整点半点前后 30 秒改为 1 秒".to_string();
    }
    open_at_label(job.open_at)
}

fn open_at_label(open_at: Option<i64>) -> String {
    let Some(stamp) = open_at else {
        return "开放时刻: 立即".to_string();
    };
    let local = stamp + 8 * 3600;
    let days = local.div_euclid(86400);
    let tod = local.rem_euclid(86400);
    let hour = tod / 3600;
    let minute = (tod % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("开放时刻: {year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u32, d as u32)
}

fn task_window_options(title: String, width: f32, height: f32, cx: &mut App) -> WindowOptions {
    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        )),
        ..gpui_kit::component::TitleBar::window_options()
    };
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.title = Some(title.into());
    }
    options
}
