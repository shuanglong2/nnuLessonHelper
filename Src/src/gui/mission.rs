use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{AppView, HINT, LINE, TEXT};
use super::graph::SolveView;
use super::quick::QuickView;
use crate::rush;
use crate::store::{self, Job, JobKind, JobStatus};

pub struct MissionUi {
    pub jobs: Vec<store::Job>,
    pub daemon_running: bool,
    pub expanded: Vec<String>,
}

impl MissionUi {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {
            jobs: store::list_jobs(),
            daemon_running: rush::daemon_running(),
            expanded: Vec::new(),
        }
    }
}

impl AppView {
    pub(crate) fn refresh_mission(&mut self) {
        self.mission.jobs = store::list_jobs();
        self.mission.daemon_running = rush::daemon_running();
    }

    pub(crate) fn queue_page(&mut self, kind: JobKind, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_mission();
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
            list = list.child(Self::job_card(job, expanded, cx));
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
                                if self.mission.daemon_running {
                                    "后台正在运行. 新任务入队后是暂停, 在卡片上启动才会执行"
                                } else {
                                    "后台未运行. 任务可在这里管理, Daemon 请到主页启动"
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
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_quick_window(kind, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "queue-solve-{}",
                                            kind.label()
                                        )))
                                        .label("求解")
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_solve_window(kind, cx)
                                            }),
                                        ),
                                    )
                                    .child(Button::new("queue-refresh").label("刷新").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.refresh_mission();
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    ),
            )
            .child(list)
            .child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn job_card(job: Job, expanded: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let id = job.id.clone();
        let pause_id = id.clone();
        let start_id = id.clone();
        let delete_id = id.clone();
        let expand_id = id.clone();
        let daemon_running = rush::daemon_running();
        let mut steps = div().flex().flex_col().gap_1();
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
        let mut logs = div().flex().flex_col().gap_1();
        let log_iter: Vec<_> = if expanded {
            job.log.clone()
        } else {
            job.log.iter().rev().take(3).rev().cloned().collect()
        };
        for line in log_iter {
            logs = logs.child(div().text_color(rgb(HINT)).child(line));
        }

        let card = div()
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
            .child(div().text_color(rgb(HINT)).child(format!(
                "目标 [{}]    {}    {} 步",
                job.plan.target.join(", "),
                open_at_label(job.open_at),
                job.plan.steps.len()
            )))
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
                        .child("任务已启动, 但后台未运行, 请到主页启动 Daemon"),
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
                            .disabled(!job.status.can_start())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if store::start_job(&start_id) {
                                    this.status = if rush::daemon_running() {
                                        "任务已启动".into()
                                    } else {
                                        "任务已启动, 请到主页启动 Daemon".into()
                                    };
                                } else {
                                    this.status = "当前状态不能启动".into();
                                }
                                this.refresh_mission();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("pause-{id}")))
                            .label("暂停")
                            .disabled(!job.status.can_pause())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if store::pause_job(&pause_id) {
                                    this.status = "任务已暂停".into();
                                } else {
                                    this.status = "当前状态不能暂停".into();
                                }
                                this.refresh_mission();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("delete-{id}")))
                            .danger()
                            .label("删除")
                            .disabled(!job.status.can_delete())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if store::delete_job(&delete_id) {
                                    this.mission.expanded.retain(|item| item != &delete_id);
                                    this.status = "任务已删除".into();
                                } else {
                                    this.status = "执行中的任务不能删除".into();
                                }
                                this.refresh_mission();
                                cx.notify();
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
            );
        card
    }

    fn open_quick_window(&mut self, kind: JobKind, cx: &mut Context<Self>) {
        let host = cx.entity().downgrade();
        let school = self.school.clone();
        let session = self.session.clone();
        let title = format!("{}  快速任务", kind.label());
        let options = task_window_options(title, 560., 420., &mut *cx);
        gpui_kit::open_window(options, &mut *cx, move |window, cx| {
            cx.new(|cx| QuickView::new(kind, host, school, session, window, cx))
        })
        .detach();
    }

    fn open_solve_window(&mut self, kind: JobKind, cx: &mut Context<Self>) {
        let host = cx.entity().downgrade();
        let school = self.school.clone();
        let session = self.session.clone();
        let selected = self.selected.clone();
        let timetable = self.timetable.clone();
        let title = format!("{}  求解任务", kind.label());
        let options = task_window_options(title, 1280., 820., &mut *cx);
        gpui_kit::open_window(options, &mut *cx, move |window, cx| {
            cx.new(|cx| {
                SolveView::new(kind, host, school, session, selected, timetable, window, cx)
            })
        })
        .detach();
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

pub(crate) fn parse_open_at(value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Some((hour, minute)) = value.split_once(':') {
        if !value.contains('-') && !value.contains(' ') {
            let hour = hour.trim().parse::<i64>().ok()?;
            let minute = minute.trim().parse::<i64>().ok()?;
            if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
                return None;
            }
            let now = store::now_secs();
            let day = now.div_euclid(86400) * 86400;
            let mut target = day + hour * 3600 + minute * 60 - 8 * 3600;
            if target <= now {
                target += 86400;
            }
            return Some(target);
        }
    }
    parse_datetime(value)
}

fn parse_datetime(value: &str) -> Option<i64> {
    let (date, time) = value.split_once(' ')?;
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    let (hour, minute) = time.split_once(':')?;
    let hour = hour.parse::<i64>().ok()?;
    let minute = minute.parse::<i64>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    let unix = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 - 8 * 3600;
    Some(unix)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let mut year = year as i64;
    let month = month as i64;
    if month <= 2 {
        year -= 1;
    }
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
