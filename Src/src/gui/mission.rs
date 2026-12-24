use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::*;

use super::app::{AppView, HINT, LINE, TEXT};
use super::graph::SolveView;
use super::quick::QuickView;
use crate::rush;
use crate::store::{self, JobKind, JobStatus};

pub struct MissionUi {
    pub jobs: Vec<store::Job>,
    pub daemon_running: bool,
}

impl MissionUi {
    pub fn new(_window: &mut Window, _cx: &mut Context<AppView>) -> Self {
        Self {
            jobs: store::list_jobs(),
            daemon_running: rush::daemon_running(),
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
            let id = job.id.clone();
            let mut card = div()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(rgb(LINE))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(div().text_color(rgb(TEXT)).child(job.name.clone()))
                        .child(Tag::secondary().child(job.status.label())),
                )
                .child(div().text_color(rgb(HINT)).child(job.message.clone()))
                .child(
                    div()
                        .text_color(rgb(HINT))
                        .child(format!("目标 [{}]", job.plan.target.join(", "))),
                );
            for line in job.log.iter().rev().take(4).rev() {
                card = card.child(div().text_color(rgb(TEXT)).child(line.clone()));
            }
            if job.status.active() && job.status != JobStatus::Running {
                card = card.child(
                    Button::new(SharedString::from(format!("cancel-{id}")))
                        .small()
                        .danger()
                        .label("取消")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            store::cancel_job(&id);
                            this.refresh_mission();
                            cx.notify();
                        })),
                );
            }
            list = list.child(card);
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
                                    "Daemon 正在运行. 快速和求解都在独立窗口里完成"
                                } else {
                                    "Daemon 未运行, 入队后需要启动后台"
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
                                    .child(
                                        Button::new("daemon-start").label("启动 Daemon").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                match rush::start_daemon() {
                                                    Ok(()) => {
                                                        this.status = "已请求启动 Daemon".into()
                                                    }
                                                    Err(err) => this.status = err.into(),
                                                }
                                                this.refresh_mission();
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new("daemon-stop").label("停止 Daemon").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                rush::stop_daemon();
                                                this.status = "已请求停止 Daemon".into();
                                                this.refresh_mission();
                                                cx.notify();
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
