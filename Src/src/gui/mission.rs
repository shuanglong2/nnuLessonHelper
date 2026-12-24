use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{SearchableVec, SelectEvent};
use gpui_kit::component::tag::Tag;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{
    AppView, FilterOption, FilterSelect, HINT, LINE, ORANGE, PURPLE, RED, TEXT, filter_box,
    filter_select,
};
use crate::api::{CourseKind, CourseQuery, TeachingClass};
use crate::kernel::{self, Bundle, CourseNode, Plan, Topology, WatchSpec};
use crate::rush;
use crate::store::{self, JobKind, JobStatus};
use crate::watch;

pub struct MissionUi {
    pub name: Entity<InputState>,
    pub open_at: Entity<InputState>,
    pub node_id: Entity<InputState>,
    pub node_label: Entity<InputState>,
    pub node_group: Entity<InputState>,
    pub node_rank: Entity<InputState>,
    pub conflict_a: Entity<InputState>,
    pub conflict_b: Entity<InputState>,
    pub bundle_from: Entity<InputState>,
    pub bundle_to: Entity<InputState>,
    pub allow_empty: Entity<InputState>,
    pub quick_search: Entity<InputState>,
    pub node_kind: FilterSelect,
    pub quick_kind: FilterSelect,
    pub kind: CourseKind,
    pub search_kind: CourseKind,
    pub topology: Topology,
    pub plan: Option<Plan>,
    pub quick_rows: Vec<CourseNode>,
    pub search_hits: Vec<TeachingClass>,
    pub watch_capacity: bool,
    pub watch_conflict: bool,
    pub jobs: Vec<store::Job>,
    pub daemon_running: bool,
}

impl MissionUi {
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let node_kind = filter_select(
            kind_options(),
            CourseKind::Recommend.code(),
            true,
            window,
            cx,
        );
        let quick_kind = filter_select(
            kind_options(),
            CourseKind::Recommend.code(),
            true,
            window,
            cx,
        );
        cx.subscribe(
            &node_kind,
            |this, _, event: &SelectEvent<SearchableVec<FilterOption>>, cx| {
                if let SelectEvent::Confirm(Some(code)) = event {
                    this.mission.kind = kind_from_code(code);
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe(
            &quick_kind,
            |this, _, event: &SelectEvent<SearchableVec<FilterOption>>, cx| {
                if let SelectEvent::Confirm(Some(code)) = event {
                    this.mission.search_kind = kind_from_code(code);
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            name: input(window, cx, "任务名称"),
            open_at: input(
                window,
                cx,
                "开放时刻, 空则立即. 例 14:00 或 2026-12-24 14:00",
            ),
            node_id: input(window, cx, "教学班编号"),
            node_label: input(window, cx, "课程名或备注"),
            node_group: input(window, cx, "课种分组, 同组互斥"),
            node_rank: input(window, cx, "志愿序, 越小越高"),
            conflict_a: input(window, cx, "冲突班 A"),
            conflict_b: input(window, cx, "冲突班 B"),
            bundle_from: input(window, cx, "替换包 From, 逗号分隔"),
            bundle_to: input(window, cx, "替换包 To, 逗号分隔"),
            allow_empty: input(window, cx, "允许空窗的课种"),
            quick_search: input(window, cx, "课程名, 课号或老师"),
            node_kind,
            quick_kind,
            kind: CourseKind::Recommend,
            search_kind: CourseKind::Recommend,
            topology: Topology {
                name: "求解任务".to_string(),
                ..Topology::default()
            },
            plan: None,
            quick_rows: Vec::new(),
            search_hits: Vec::new(),
            watch_capacity: true,
            watch_conflict: true,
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

    pub(crate) fn rush_page(
        &mut self,
        page: super::app::RushPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match page {
            super::app::RushPage::Quick => self.quick_page(JobKind::Rush, cx).into_any_element(),
            super::app::RushPage::Solve => self.solve_page(JobKind::Rush, cx).into_any_element(),
            super::app::RushPage::Queue => self.queue_page(JobKind::Rush, cx).into_any_element(),
        }
    }

    pub(crate) fn watch_page(
        &mut self,
        page: super::app::WatchPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match page {
            super::app::WatchPage::Quick => self.quick_page(JobKind::Watch, cx).into_any_element(),
            super::app::WatchPage::Solve => self.solve_page(JobKind::Watch, cx).into_any_element(),
            super::app::WatchPage::Queue => self.queue_page(JobKind::Watch, cx).into_any_element(),
        }
    }

    fn solve_page(&mut self, kind: JobKind, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.phase();
        let mut nodes = div().flex().flex_col().gap_2();
        if self.mission.topology.nodes.is_empty() {
            nodes = nodes.child(empty_hint("先载入已选, 或手工加入教学班"));
        }
        for (index, node) in self.mission.topology.nodes.iter().enumerate() {
            let id = node.teaching_class_id.clone();
            nodes = nodes.child(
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
                            .text_color(rgb(TEXT))
                            .child(format!("[{}] {}", node.teaching_class_id, node.label)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(Tag::secondary().child(format!("组 {}", node.group)))
                            .child(Tag::info().child(format!("序 {}", node.rank)))
                            .child(Tag::secondary().child(node.kind.short_label()))
                            .when(node.selected, |this| {
                                this.child(Tag::success().child("已选"))
                            })
                            .when(node.target, |this| this.child(Tag::warning().child("目标"))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new(SharedString::from(format!("node-sel-{index}")))
                                    .small()
                                    .label(if node.selected {
                                        "取消已选"
                                    } else {
                                        "标为已选"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(node) =
                                            this.mission.topology.nodes.get_mut(index)
                                        {
                                            node.selected = !node.selected;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("node-tgt-{index}")))
                                    .small()
                                    .label(if node.target {
                                        "取消目标"
                                    } else {
                                        "标为目标"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(node) =
                                            this.mission.topology.nodes.get_mut(index)
                                        {
                                            node.target = !node.target;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("node-del-{index}")))
                                    .small()
                                    .danger()
                                    .label("移除")
                                    .on_click(cx.listener({
                                        let id = id.clone();
                                        move |this, _, _, cx| {
                                            this.mission
                                                .topology
                                                .nodes
                                                .retain(|node| node.teaching_class_id != id);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            );
        }

        let mut plan_box = div().flex().flex_col().gap_2();
        if let Some(plan) = &self.mission.plan {
            if plan.success {
                plan_box = plan_box
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(format!("用户目标 [{}]", plan.target.join(", "))),
                    )
                    .child(div().text_color(rgb(HINT)).child(format!(
                        "理论目标 [{}]  {}",
                        plan.theoretical.join(", "),
                        plan.cost.label()
                    )));
                for warning in &plan.warnings {
                    plan_box = plan_box.child(div().text_color(rgb(ORANGE)).child(warning.clone()));
                }
                for (index, step) in plan.steps.iter().enumerate() {
                    plan_box = plan_box.child(div().text_color(rgb(TEXT)).child(format!(
                        "{}. {}  {}",
                        index + 1,
                        step.op.label(),
                        step.note
                    )));
                    for alt in &step.failover {
                        plan_box = plan_box.child(
                            div()
                                .pl_4()
                                .text_color(rgb(HINT))
                                .child(format!("Failover  {}", alt.note)),
                        );
                    }
                }
            } else {
                plan_box = plan_box.child(div().text_color(rgb(RED)).child(plan.error.clone()));
            }
        } else {
            plan_box = plan_box.child(empty_hint("求解后这里显示目标、路径、Failover 和告警"));
        }

        div()
            .id(SharedString::from(format!("solve-{}", kind.label())))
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
                    .title(format!("{}  规划求解", kind.label()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_color(rgb(HINT)).child(phase.hint()))
                            .child(div().text_color(rgb(HINT)).child(
                                "先定用户志愿目标, 再求最小空窗路径. 理论稳妥方案只告警, 不改主选",
                            ))
                            .child(Input::new(&self.mission.name))
                            .child(Input::new(&self.mission.open_at))
                            .when(kind == JobKind::Watch, |this| {
                                this.child(self.watch_flags(cx))
                            }),
                    ),
            )
            .child(
                GroupBox::new().outline().title("教学班").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(div().w(px(180.)).child(Input::new(&self.mission.node_id)))
                                .child(
                                    div()
                                        .w(px(180.))
                                        .child(Input::new(&self.mission.node_label)),
                                )
                                .child(
                                    div()
                                        .w(px(140.))
                                        .child(Input::new(&self.mission.node_group)),
                                )
                                .child(div().w(px(120.)).child(Input::new(&self.mission.node_rank)))
                                .child(filter_box(&self.mission.node_kind, "类别: ", 160.)),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("mission-add-node")
                                        .primary()
                                        .label("加入节点")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.add_mission_node(cx)),
                                        ),
                                )
                                .child(
                                    Button::new("mission-load-selected")
                                        .label("载入已选")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.load_selected_nodes(cx)
                                        })),
                                )
                                .child(
                                    Button::new("mission-solve").label("求解").on_click(
                                        cx.listener(|this, _, _, cx| this.solve_mission(cx)),
                                    ),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "mission-queue-{}",
                                        kind.label()
                                    )))
                                    .label("加入列队")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.queue_current_plan(kind, cx)
                                    })),
                                ),
                        )
                        .child(nodes),
                ),
            )
            .child(
                GroupBox::new().outline().title("冲突、替换包、空窗").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(180.))
                                        .child(Input::new(&self.mission.conflict_a)),
                                )
                                .child(
                                    div()
                                        .w(px(180.))
                                        .child(Input::new(&self.mission.conflict_b)),
                                )
                                .child(
                                    Button::new("mission-add-conflict")
                                        .label("加入冲突")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.add_mission_conflict(cx)
                                        })),
                                ),
                        )
                        .child(conflict_list(&self.mission.topology))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(div().flex_1().child(Input::new(&self.mission.bundle_from)))
                                .child(div().flex_1().child(Input::new(&self.mission.bundle_to)))
                                .child(
                                    Button::new("mission-add-bundle")
                                        .label("加入替换包")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.add_mission_bundle(cx)
                                        })),
                                ),
                        )
                        .child(bundle_list(&self.mission.topology))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(220.))
                                        .child(Input::new(&self.mission.allow_empty)),
                                )
                                .child(
                                    Button::new("mission-allow-empty")
                                        .label("允许空窗")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.add_allow_empty(cx)),
                                        ),
                                ),
                        )
                        .child(div().text_color(rgb(HINT)).child(format!(
                            "允许空窗: {}",
                            self.mission.topology.allow_empty.join(", ")
                        ))),
                ),
            )
            .child(GroupBox::new().fill().title("求解结果").child(plan_box))
            .child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn quick_page(&mut self, kind: JobKind, cx: &mut Context<Self>) -> impl IntoElement {
        let mut hits = div().flex().flex_col().gap_2();
        if self.mission.search_hits.is_empty() {
            hits = hits.child(empty_hint("搜索后把教学班加入快速列表"));
        }
        for (index, class) in self.mission.search_hits.iter().enumerate() {
            let class = class.clone();
            hits = hits.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(rgb(TEXT)).child(format!(
                        "[{}] {}  {}",
                        class.course_number, class.course_name, class.course_index
                    )))
                    .child(div().text_color(rgb(HINT)).child(format!(
                        "{}  {}  容量 {}/{}",
                        class.teacher, class.place, class.selected_count, class.capacity
                    )))
                    .child(
                        Button::new(SharedString::from(format!("quick-add-{index}")))
                            .small()
                            .label("加入快速列表")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_quick_class(class.clone(), cx)
                            })),
                    ),
            );
        }

        let mut rows = div().flex().flex_col().gap_2();
        if self.mission.quick_rows.is_empty() {
            rows = rows.child(empty_hint("同一课种会收成一个 XOR 替换包"));
        }
        for (index, node) in self.mission.quick_rows.iter().enumerate() {
            rows = rows.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .justify_between()
                    .child(div().text_color(rgb(TEXT)).child(format!(
                        "[{}] {}  组 {}  序 {}",
                        node.teaching_class_id, node.label, node.group, node.rank
                    )))
                    .child(
                        Button::new(SharedString::from(format!("quick-del-{index}")))
                            .small()
                            .danger()
                            .label("移除")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mission.quick_rows.remove(index);
                                cx.notify();
                            })),
                    ),
            );
        }

        div()
            .id(SharedString::from(format!("quick-{}", kind.label())))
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
                    .title(format!("{}  快速", kind.label()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(rgb(HINT))
                                    .child("只填待抢班. 同课种互斥, 不同课种拆成多条任务"),
                            )
                            .child(Input::new(&self.mission.open_at))
                            .when(kind == JobKind::Watch, |this| {
                                this.child(self.watch_flags(cx))
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(filter_box(&self.mission.quick_kind, "类别: ", 180.))
                                    .child(
                                        div()
                                            .w(px(280.))
                                            .child(Input::new(&self.mission.quick_search)),
                                    )
                                    .child(
                                        Button::new("quick-search")
                                            .primary()
                                            .label("搜索")
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.search_quick(cx)),
                                            ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "quick-solve-{}",
                                            kind.label()
                                        )))
                                        .label("求解并入队")
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.queue_quick(kind, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
            .child(GroupBox::new().outline().title("搜索结果").child(hits))
            .child(GroupBox::new().outline().title("快速列表").child(rows))
            .child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn queue_page(&mut self, kind: JobKind, cx: &mut Context<Self>) -> impl IntoElement {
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
            list = list.child(empty_hint("还没有任务"));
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
                                    "Daemon 正在运行"
                                } else {
                                    "Daemon 未运行, 入队后需要启动后台"
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        Button::new("daemon-start")
                                            .primary()
                                            .label("启动 Daemon")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                match rush::start_daemon() {
                                                    Ok(()) => {
                                                        this.status = "已请求启动 Daemon".into()
                                                    }
                                                    Err(err) => this.status = err.into(),
                                                }
                                                this.refresh_mission();
                                                cx.notify();
                                            })),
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
    }

    fn watch_flags(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap_3()
            .child(
                Checkbox::new("watch-capacity")
                    .label("监视余量")
                    .checked(self.mission.watch_capacity)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.mission.watch_capacity = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("watch-conflict")
                    .label("监视冲突")
                    .checked(self.mission.watch_conflict)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.mission.watch_conflict = *checked;
                        cx.notify();
                    })),
            )
    }

    fn add_mission_node(&mut self, cx: &mut Context<Self>) {
        let id = self.mission.node_id.read(cx).value().trim().to_string();
        if id.is_empty() {
            self.status = "请填写教学班编号".into();
            cx.notify();
            return;
        }
        let label = nonempty(self.mission.node_label.read(cx).value().as_ref(), &id);
        let group = nonempty(self.mission.node_group.read(cx).value().as_ref(), &id);
        let rank = self
            .mission
            .node_rank
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        self.mission
            .topology
            .nodes
            .retain(|node| node.teaching_class_id != id);
        self.mission.topology.nodes.push(CourseNode {
            teaching_class_id: id,
            label,
            group,
            kind: self.mission.kind,
            rank,
            selected: false,
            target: true,
        });
        self.status = "已加入节点".into();
        cx.notify();
    }

    fn load_selected_nodes(&mut self, cx: &mut Context<Self>) {
        for item in &self.selected {
            if item.teaching_class_id.is_empty() {
                continue;
            }
            if self
                .mission
                .topology
                .nodes
                .iter()
                .any(|node| node.teaching_class_id == item.teaching_class_id)
            {
                continue;
            }
            self.mission.topology.nodes.push(CourseNode {
                teaching_class_id: item.teaching_class_id.clone(),
                label: format!("[{}] {}", item.course_number, item.course_name),
                group: if item.course_number.is_empty() {
                    item.teaching_class_id.clone()
                } else {
                    item.course_number.clone()
                },
                kind: CourseKind::Recommend,
                rank: 900,
                selected: true,
                target: false,
            });
        }
        self.status = format!("已载入 {} 个已选班", self.selected.len()).into();
        cx.notify();
    }

    fn add_mission_conflict(&mut self, cx: &mut Context<Self>) {
        let left = self.mission.conflict_a.read(cx).value().trim().to_string();
        let right = self.mission.conflict_b.read(cx).value().trim().to_string();
        if left.is_empty() || right.is_empty() || left == right {
            self.status = "冲突需要两个不同教学班".into();
            cx.notify();
            return;
        }
        self.mission.topology.conflicts.push((left, right));
        cx.notify();
    }

    fn add_mission_bundle(&mut self, cx: &mut Context<Self>) {
        let from = split_ids(self.mission.bundle_from.read(cx).value().as_ref());
        let to = split_ids(self.mission.bundle_to.read(cx).value().as_ref());
        if to.is_empty() {
            self.status = "替换包至少要有 To".into();
            cx.notify();
            return;
        }
        let id = format!("b{}", self.mission.topology.bundles.len() + 1);
        self.mission.topology.bundles.push(Bundle { id, from, to });
        cx.notify();
    }

    fn add_allow_empty(&mut self, cx: &mut Context<Self>) {
        let group = self.mission.allow_empty.read(cx).value().trim().to_string();
        if group.is_empty() {
            return;
        }
        if !self
            .mission
            .topology
            .allow_empty
            .iter()
            .any(|item| item == &group)
        {
            self.mission.topology.allow_empty.push(group);
        }
        cx.notify();
    }

    fn solve_mission(&mut self, cx: &mut Context<Self>) {
        self.mission.topology.name =
            nonempty(self.mission.name.read(cx).value().as_ref(), "求解任务");
        let plan = kernel::solve(&self.mission.topology);
        self.status = if plan.success {
            format!("求解成功, {} 步", plan.steps.len()).into()
        } else {
            plan.error.clone().into()
        };
        self.mission.plan = Some(plan);
        cx.notify();
    }

    fn queue_current_plan(&mut self, kind: JobKind, cx: &mut Context<Self>) {
        if self.mission.plan.as_ref().is_none_or(|plan| !plan.success) {
            self.solve_mission(cx);
        }
        let Some(plan) = self.mission.plan.clone() else {
            return;
        };
        if !plan.success {
            return;
        }
        self.enqueue_plan(kind, plan, cx);
    }

    fn queue_quick(&mut self, kind: JobKind, cx: &mut Context<Self>) {
        if self.mission.quick_rows.is_empty() {
            self.status = "请先加入待抢班".into();
            cx.notify();
            return;
        }
        let prefix = nonempty(self.mission.name.read(cx).value().as_ref(), "快速抢课");
        let topologies = kernel::quick_topologies(&prefix, &self.mission.quick_rows);
        let mut queued = 0;
        for topology in topologies {
            let plan = kernel::solve(&topology);
            if !plan.success {
                self.status = plan.error.into();
                cx.notify();
                return;
            }
            self.enqueue_plan(kind, plan, cx);
            queued += 1;
        }
        self.status = format!("已入队 {queued} 条任务").into();
        cx.notify();
    }

    fn enqueue_plan(&mut self, kind: JobKind, plan: Plan, cx: &mut Context<Self>) {
        let open_at = parse_open_at(self.mission.open_at.read(cx).value().as_ref());
        match kind {
            JobKind::Rush => {
                rush::enqueue(plan, open_at);
            }
            JobKind::Watch => {
                watch::enqueue(
                    plan,
                    WatchSpec {
                        require_capacity: self.mission.watch_capacity,
                        require_conflict: self.mission.watch_conflict,
                        interval_ms: 2000,
                    },
                    open_at,
                );
            }
        }
        let _ = rush::start_daemon();
        self.refresh_mission();
        self.status = "任务已入队".into();
        cx.notify();
    }

    fn search_quick(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let query = CourseQuery {
            kind: self.mission.search_kind,
            keyword: self.mission.quick_search.read(cx).value().to_string(),
            conflict: "2".to_string(),
            capacity: "2".to_string(),
            ..CourseQuery::default()
        };
        self.status = "正在搜索...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    school.courses(&session.student, &session.token, &query)
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(page) => {
                        let mut hits = Vec::new();
                        for course in page.courses {
                            if course.classes.is_empty() {
                                hits.push(TeachingClass {
                                    id: course.number.clone(),
                                    course_number: course.number,
                                    course_name: course.name,
                                    course_index: String::new(),
                                    teacher: String::new(),
                                    place: String::new(),
                                    capacity: String::new(),
                                    first_volunteer: String::new(),
                                    selected_count: String::new(),
                                    credit: course.credit,
                                    conflict: false,
                                    conflict_desc: String::new(),
                                    chosen: course.selected,
                                    volunteer: String::new(),
                                    can_operate: false,
                                    school_term: String::new(),
                                });
                            } else {
                                hits.extend(course.classes);
                            }
                        }
                        this.mission.search_hits = hits;
                        this.status =
                            format!("找到 {} 个教学班", this.mission.search_hits.len()).into();
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn add_quick_class(&mut self, class: TeachingClass, cx: &mut Context<Self>) {
        if class.id.trim().is_empty() {
            self.status = "这个结果没有教学班编号, 请到求解页手工填写".into();
            cx.notify();
            return;
        }
        if self
            .mission
            .quick_rows
            .iter()
            .any(|node| node.teaching_class_id == class.id)
        {
            return;
        }
        let rank = (self.mission.quick_rows.len() + 1) as i32;
        let group = if class.course_number.is_empty() {
            class.id.clone()
        } else {
            class.course_number.clone()
        };
        self.mission.quick_rows.push(CourseNode {
            teaching_class_id: class.id,
            label: format!("[{}] {}", class.course_number, class.course_name),
            group,
            kind: self.mission.search_kind,
            rank,
            selected: class.chosen,
            target: true,
        });
        cx.notify();
    }
}

fn input(
    window: &mut Window,
    cx: &mut Context<AppView>,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

fn kind_options() -> Vec<FilterOption> {
    CourseKind::ALL
        .into_iter()
        .map(|kind| FilterOption {
            code: kind.code().to_string(),
            label: kind.short_label().to_string(),
        })
        .collect()
}

fn kind_from_code(code: &str) -> CourseKind {
    CourseKind::ALL
        .into_iter()
        .find(|kind| kind.code() == code)
        .unwrap_or(CourseKind::Recommend)
}

fn nonempty(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn split_ids(value: &str) -> Vec<String> {
    value
        .split(|ch| ch == ',' || ch == '，' || ch == ' ')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn parse_open_at(value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(stamp) = value.parse::<i64>() {
        return Some(stamp);
    }
    let now = store::now_secs() + 8 * 3600;
    let today = now - now % 86400;
    if let Some((hour, minute)) = parse_hm(value) {
        return Some(today + hour * 3600 + minute * 60 - 8 * 3600);
    }
    let (date, time) = value.split_once(' ')?;
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    let (hour, minute) = parse_hm(time)?;
    Some(ymd_hms_to_unix(year, month, day, hour, minute) - 8 * 3600)
}

fn parse_hm(value: &str) -> Option<(i64, i64)> {
    let (hour, minute) = value.split_once(':')?;
    Some((hour.parse().ok()?, minute.parse().ok()?))
}

fn ymd_hms_to_unix(year: i32, month: u32, day: u32, hour: i64, minute: i64) -> i64 {
    let mut days = 0i64;
    for y in 1970..year {
        days += if is_leap(y) { 366 } else { 365 };
    }
    let mdays = [0, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    for m in 1..month {
        days += mdays[m as usize] as i64;
        if m == 2 && is_leap(year) {
            days += 1;
        }
    }
    days += day as i64 - 1;
    days * 86400 + hour * 3600 + minute * 60
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn empty_hint(text: &'static str) -> impl IntoElement {
    div().text_color(rgb(HINT)).child(text)
}

fn conflict_list(topology: &Topology) -> impl IntoElement {
    let mut list = div().flex().flex_col().gap_1();
    if topology.conflicts.is_empty() {
        return list.child(empty_hint("还没有冲突边"));
    }
    for (left, right) in &topology.conflicts {
        list = list.child(
            div()
                .text_color(rgb(RED))
                .child(format!("{left}  冲突  {right}")),
        );
    }
    list
}

fn bundle_list(topology: &Topology) -> impl IntoElement {
    let mut list = div().flex().flex_col().gap_1();
    if topology.bundles.is_empty() {
        return list.child(empty_hint(
            "未填替换包时, 求解器会按已选非目标和目标未选自动生成",
        ));
    }
    for bundle in &topology.bundles {
        list = list.child(div().text_color(rgb(PURPLE)).child(format!(
            "{}  {}  →  {}",
            bundle.id,
            bundle.from.join(","),
            bundle.to.join(",")
        )));
    }
    list
}
