use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{AppView, HINT, LINE, ORANGE, PURPLE, RED, TEXT};
use super::clip::{kind_from_text, parse_class_clip};
use super::when::TimePickView;
use crate::api::{
    CourseKind, CourseQuery, School, Session, TeachingClass, TimetableSlot, VolunteerItem,
};
use crate::kernel::{self, CourseNode, Plan, Topology, WatchSpec};
use crate::phase::SelectPhase;
use crate::rush;
use crate::store::JobKind;
use crate::watch;

pub const NODE_W: f32 = 248.0;
pub const NODE_H: f32 = 188.0;
const MAX_PER_TAG: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortKind {
    Conflict,
    Replace,
}

#[derive(Clone, Debug)]
struct NodeDrag {
    id: String,
    start_mouse_x: f32,
    start_mouse_y: f32,
    start_x: f32,
    start_y: f32,
}

#[derive(Clone, Debug)]
struct PanDrag {
    start_mouse_x: f32,
    start_mouse_y: f32,
    start_pan_x: f32,
    start_pan_y: f32,
}

#[derive(Clone, Debug)]
struct ConnectDrag {
    id: String,
    kind: PortKind,
    mouse_x: f32,
    mouse_y: f32,
}

pub struct SolveView {
    kind: JobKind,
    host: WeakEntity<AppView>,
    school: Option<School>,
    session: Option<Session>,
    selected: Vec<VolunteerItem>,
    timetable: Vec<TimetableSlot>,
    name: Entity<InputState>,
    when: Entity<TimePickView>,
    node_id: Entity<InputState>,
    node_course: Entity<InputState>,
    node_kind: Entity<InputState>,
    node_label: Entity<InputState>,
    node_rank: Entity<InputState>,
    allow_empty: Entity<InputState>,
    search: Entity<InputState>,
    topology: Topology,
    plan: Option<Plan>,
    selected_id: Option<String>,
    node_drag: Option<NodeDrag>,
    pan_drag: Option<PanDrag>,
    connect: Option<ConnectDrag>,
    pan_x: f32,
    pan_y: f32,
    search_hits: Vec<TeachingClass>,
    watch_capacity: bool,
    watch_conflict: bool,
    status: SharedString,
}

impl SolveView {
    pub fn new(
        kind: JobKind,
        host: WeakEntity<AppView>,
        school: Option<School>,
        session: Option<Session>,
        selected: Vec<VolunteerItem>,
        timetable: Vec<TimetableSlot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let begin_time = session
            .as_ref()
            .map(|session| session.student.begin_time.clone())
            .unwrap_or_default();
        Self {
            kind,
            host,
            school,
            session,
            selected,
            timetable,
            name: input(window, cx, "任务名称"),
            when: cx.new(|cx| TimePickView::new(&begin_time, window, cx)),
            node_id: input(window, cx, "教学班编号"),
            node_course: input(window, cx, "课程编号"),
            node_kind: input(window, cx, "课程类型, 如博雅或XGXK"),
            node_label: input(window, cx, "课程名或备注"),
            node_rank: input(window, cx, "志愿序, 越小越高"),
            allow_empty: input(window, cx, "允许空窗的课程编号"),
            search: input(window, cx, "课程名, 课号或老师"),
            topology: Topology {
                name: "求解任务".to_string(),
                ..Topology::default()
            },
            plan: None,
            selected_id: None,
            node_drag: None,
            pan_drag: None,
            connect: None,
            pan_x: 0.0,
            pan_y: 0.0,
            search_hits: Vec::new(),
            watch_capacity: true,
            watch_conflict: true,
            status: "拖动卡片排位置. 从左口拖冲突线, 从右口拖替换箭头".into(),
        }
    }

    fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_color(rgb(HINT)).child(
                "同课不同老师只能留一个. 时间有重叠只能留一个. 抢课不能选已满班. 选新课前须先退冲突旧课",
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().w(px(200.)).child(Input::new(&self.name)))
                    .child(
                        Button::new("solve-add")
                            .primary()
                            .label("添加节点")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_blank_node(window, cx)
                            })),
                    )
                    .child(
                        Button::new("solve-load")
                            .label("载入已选")
                            .on_click(cx.listener(|this, _, _, cx| this.load_selected(cx))),
                    )
                    .child(
                        Button::new("solve-sample")
                            .label("载入换课示例")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.load_sample(window, cx)
                            })),
                    )
                    .child(
                        Button::new("solve-delete")
                            .danger()
                            .label("删除选中")
                            .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
                    )
                    .child(
                        Button::new("solve-run")
                            .label("生成计划")
                            .on_click(cx.listener(|this, _, _, cx| this.generate(cx))),
                    )
                    .child(
                        Button::new("solve-queue")
                            .label("加入列队")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.enqueue(window, cx)
                            })),
                    ),
            )
            .child(self.when.clone())
            .when(self.kind == JobKind::Watch, |this| {
                this.child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            Checkbox::new("solve-watch-capacity")
                                .label("监视余量")
                                .checked(self.watch_capacity)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.watch_capacity = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("solve-watch-conflict")
                                .label("监视冲突")
                                .checked(self.watch_conflict)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.watch_conflict = *checked;
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    fn board(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let nodes = self.topology.nodes.clone();
        let conflicts = self.topology.conflicts.clone();
        let replaces = self.topology.replace_edges.clone();
        let pan_x = self.pan_x;
        let pan_y = self.pan_y;
        let connect = self.connect.clone();
        let mut board = div()
            .id("solve-board")
            .relative()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(0x1b1c26))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.pan_drag = Some(PanDrag {
                        start_mouse_x: f32::from(event.position.x),
                        start_mouse_y: f32::from(event.position.y),
                        start_pan_x: this.pan_x,
                        start_pan_y: this.pan_y,
                    });
                    this.selected_id = None;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.on_board_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.node_drag = None;
                    this.pan_drag = None;
                    if this.connect.take().is_some() {
                        this.status = "已取消连线".into();
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        paint_edges(
                            bounds, pan_x, pan_y, &nodes, &conflicts, &replaces, &connect, window,
                        );
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );

        if self.topology.nodes.is_empty() {
            board = board.child(
                div()
                    .absolute()
                    .top(px(24.))
                    .left(px(24.))
                    .text_color(rgb(HINT))
                    .child("添加节点后拖动卡片. 从端口拖到另一同类端口即可连线. 空白处拖动画布"),
            );
        }

        for node in &self.topology.nodes {
            board = board.child(self.node_card(node, cx));
        }

        board.child(
            div()
                .absolute()
                .left(px(10.))
                .bottom(px(10.))
                .p_2()
                .rounded_md()
                .bg(rgb(0x21222c))
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_color(rgb(TEXT)).child("图例"))
                .child(div().text_color(rgb(RED)).child("红线: 时间冲突, 无箭头"))
                .child(
                    div()
                        .text_color(rgb(HINT))
                        .child("蓝箭头: 替换, 旧班指向新班"),
                )
                .child(
                    div()
                        .text_color(rgb(ORANGE))
                        .child("同课默认互斥, 不必画红线"),
                )
                .child(
                    div()
                        .text_color(rgb(PURPLE))
                        .child("退多选一 / 退一选多 / 退多选多会自动聚包"),
                ),
        )
    }

    fn node_card(&self, node: &CourseNode, cx: &mut Context<Self>) -> impl IntoElement {
        let id = node.teaching_class_id.clone();
        let selected = self.selected_id.as_deref() == Some(id.as_str());
        let intent = intent_of(node);
        let chrome = if selected { PURPLE } else { LINE };
        let left = node.x + self.pan_x;
        let top = node.y + self.pan_y;
        div()
            .id(SharedString::from(format!("snode-{id}")))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(NODE_W))
            .h(px(NODE_H))
            .child(port_dot(
                &id,
                PortKind::Conflict,
                RED,
                true,
                cx.listener({
                    let id = id.clone();
                    move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.begin_connect(&id, PortKind::Conflict, event, cx);
                    }
                }),
                cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.finish_connect(&id, PortKind::Conflict, cx);
                    }
                }),
            ))
            .child(port_dot(
                &id,
                PortKind::Replace,
                HINT,
                false,
                cx.listener({
                    let id = id.clone();
                    move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.begin_connect(&id, PortKind::Replace, event, cx);
                    }
                }),
                cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.finish_connect(&id, PortKind::Replace, cx);
                    }
                }),
            ))
            .child(
                div()
                    .absolute()
                    .left(px(14.))
                    .right(px(14.))
                    .top(px(8.))
                    .bottom(px(8.))
                    .rounded_lg()
                    .border_2()
                    .border_color(rgb(chrome))
                    .bg(rgb(0x282a36))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener({
                            let id = id.clone();
                            move |this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.select_node(&id, window, cx);
                                this.node_drag = Some(NodeDrag {
                                    id: id.clone(),
                                    start_mouse_x: f32::from(event.position.x),
                                    start_mouse_y: f32::from(event.position.y),
                                    start_x: this
                                        .topology
                                        .nodes
                                        .iter()
                                        .find(|node| node.teaching_class_id == id)
                                        .map(|node| node.x)
                                        .unwrap_or(0.0),
                                    start_y: this
                                        .topology
                                        .nodes
                                        .iter()
                                        .find(|node| node.teaching_class_id == id)
                                        .map(|node| node.y)
                                        .unwrap_or(0.0),
                                });
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(div().text_color(rgb(TEXT)).child(format!(
                                "[{}] {}",
                                empty_tag(&node.group),
                                node.label
                            )))
                            .child(Tag::secondary().child(if node.rank > 0 {
                                format!("P{}", node.rank)
                            } else {
                                "P-".to_string()
                            })),
                    )
                    .child(
                        div()
                            .text_color(rgb(HINT))
                            .child(node.teaching_class_id.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Checkbox::new(SharedString::from(format!("s-sel-{id}")))
                                    .label("当前已选")
                                    .checked(node.selected)
                                    .on_click(cx.listener({
                                        let id = id.clone();
                                        move |this, checked: &bool, _, cx| {
                                            if let Some(node) = this.node_mut(&id) {
                                                node.selected = *checked;
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Checkbox::new(SharedString::from(format!("s-tgt-{id}")))
                                    .label("目标持有")
                                    .checked(node.target)
                                    .on_click(cx.listener({
                                        let id = id.clone();
                                        move |this, checked: &bool, _, cx| {
                                            if let Some(node) = this.node_mut(&id) {
                                                node.target = *checked;
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(div().text_color(rgb(intent.1)).child(intent.0))
                    .when(node.full, |this| {
                        this.child(div().text_color(rgb(RED)).child("已满, 抢课不能选入"))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(div().text_color(rgb(RED)).child("冲突"))
                            .child(div().text_color(rgb(HINT)).child("替换")),
                    ),
            )
    }

    fn side(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected_id.as_ref().and_then(|id| {
            self.topology
                .nodes
                .iter()
                .find(|node| node.teaching_class_id == *id)
                .cloned()
        });
        let mut steps = div().flex().flex_col().gap_1();
        if let Some(plan) = &self.plan {
            if plan.success {
                steps = steps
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
                    steps = steps.child(div().text_color(rgb(ORANGE)).child(warning.clone()));
                }
                for bundle in &plan.topology.bundles {
                    steps = steps.child(div().text_color(rgb(PURPLE)).child(format!(
                        "替换包 {} → {}",
                        bundle.from.join(","),
                        bundle.to.join(",")
                    )));
                }
                for (index, step) in plan.steps.iter().enumerate() {
                    steps = steps.child(div().text_color(rgb(TEXT)).child(format!(
                        "{}. {}  {}",
                        index + 1,
                        step.op.label(),
                        step.note
                    )));
                    for alt in &step.failover {
                        steps = steps.child(
                            div()
                                .pl_3()
                                .text_color(rgb(HINT))
                                .child(format!("Failover  {}", alt.note)),
                        );
                    }
                }
            } else {
                steps = steps.child(div().text_color(rgb(RED)).child(plan.error.clone()));
            }
        } else {
            steps = steps.child(
                div()
                    .text_color(rgb(HINT))
                    .child("生成计划后这里显示目标、路径、Failover 和告警"),
            );
        }

        div()
            .id("solve-side")
            .w(px(340.))
            .flex()
            .flex_col()
            .gap_3()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                GroupBox::new().outline().title("选中节点").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(div().flex_1().child(Input::new(&self.node_id)))
                                .child(Button::new("solve-paste").label("粘贴").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.paste_clip(window, cx)
                                    }),
                                )),
                        )
                        .child(Input::new(&self.node_course))
                        .child(Input::new(&self.node_kind))
                        .child(Input::new(&self.node_label))
                        .child(Input::new(&self.node_rank))
                        .child(Button::new("solve-apply").label("写入选中节点").on_click(
                            cx.listener(|this, _, window, cx| this.apply_fields(window, cx)),
                        ))
                        .when_some(selected, |this, node| {
                            this.child(div().text_color(rgb(HINT)).child(format!(
                                "{}  课号 {}  序 {}",
                                node.teaching_class_id, node.group, node.rank
                            )))
                        })
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(Input::new(&self.allow_empty))
                                .child(Button::new("solve-empty").label("允许空窗").on_click(
                                    cx.listener(|this, _, _, cx| this.add_allow_empty(cx)),
                                )),
                        )
                        .child(div().text_color(rgb(HINT)).child(format!(
                            "允许空窗: {}",
                            self.topology.allow_empty.join(", ")
                        ))),
                ),
            )
            .child(
                GroupBox::new().outline().title("查课加入").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Input::new(&self.search))
                        .child(
                            Button::new("solve-search")
                                .label("搜索")
                                .on_click(cx.listener(|this, _, _, cx| this.search_courses(cx))),
                        )
                        .child(self.search_hits(cx)),
                ),
            )
            .child(
                GroupBox::new()
                    .fill()
                    .title("原子步骤")
                    .child(div().id("solve-steps").overflow_y_scroll().child(steps)),
            )
    }

    fn search_hits(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("solve-hits")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(180.))
            .overflow_y_scroll();
        for (index, class) in self.search_hits.iter().take(8).enumerate() {
            let class = class.clone();
            list = list.child(
                Button::new(SharedString::from(format!("solve-hit-{index}")))
                    .small()
                    .label(format!(
                        "[{}] {} {}",
                        class.course_number, class.course_name, class.course_index
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_class(class.clone(), window, cx)
                    })),
            );
        }
        list
    }

    fn on_board_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(drag) = self.node_drag.clone() {
            if event.dragging() {
                let dx = f32::from(event.position.x) - drag.start_mouse_x;
                let dy = f32::from(event.position.y) - drag.start_mouse_y;
                if let Some(node) = self.node_mut(&drag.id) {
                    node.x = drag.start_x + dx;
                    node.y = drag.start_y + dy;
                }
                cx.notify();
            }
            return;
        }
        if let Some(drag) = self.pan_drag.clone() {
            if event.dragging() {
                self.pan_x = drag.start_pan_x + f32::from(event.position.x) - drag.start_mouse_x;
                self.pan_y = drag.start_pan_y + f32::from(event.position.y) - drag.start_mouse_y;
                cx.notify();
            }
            return;
        }
        if let Some(connect) = &mut self.connect {
            connect.mouse_x = f32::from(event.position.x);
            connect.mouse_y = f32::from(event.position.y);
            cx.notify();
        }
    }

    fn begin_connect(
        &mut self,
        id: &str,
        kind: PortKind,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.connect = Some(ConnectDrag {
            id: id.to_string(),
            kind,
            mouse_x: f32::from(event.position.x),
            mouse_y: f32::from(event.position.y),
        });
        self.status = match kind {
            PortKind::Conflict => format!("从 {id} 拖出冲突线, 放到另一节点冲突口").into(),
            PortKind::Replace => format!("从 {id} 拖出替换箭头, 放到目标节点替换口").into(),
        };
        cx.notify();
    }

    fn finish_connect(&mut self, id: &str, kind: PortKind, cx: &mut Context<Self>) {
        let Some(connect) = self.connect.take() else {
            return;
        };
        if connect.kind != kind {
            self.status = "不能将冲突口与替换口相连".into();
            cx.notify();
            return;
        }
        if connect.id == id {
            self.status = "已取消连线".into();
            cx.notify();
            return;
        }
        match kind {
            PortKind::Conflict => self.toggle_conflict(&connect.id, id, cx),
            PortKind::Replace => self.toggle_replace(&connect.id, id, cx),
        }
    }

    fn add_blank_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.node_id.read(cx).value().to_string();
        let id = sanitize_id(&raw);
        if id.is_empty() {
            self.status = "请填写教学班编号".into();
            cx.notify();
            return;
        }
        let course_number = self.node_course.read(cx).value().trim().to_string();
        if course_number.is_empty() {
            self.status = "请填写课程编号, 或先粘贴课程信息".into();
            cx.notify();
            return;
        }
        let kind = kind_from_text(self.node_kind.read(cx).value().as_ref());
        let Some(kind) = kind.filter(|kind| kind.can_add()) else {
            self.status = "请填写可提交的课程类型, 如博雅或XGXK".into();
            cx.notify();
            return;
        };
        if self
            .topology
            .nodes
            .iter()
            .any(|node| node.teaching_class_id == id)
        {
            self.status = format!("节点 {id} 已存在").into();
            cx.notify();
            return;
        }
        let (x, y) = next_pos(self.topology.nodes.len());
        self.topology.nodes.push(CourseNode {
            teaching_class_id: id.clone(),
            label: nonempty(self.node_label.read(cx).value().as_ref(), &course_number),
            group: course_number.clone(),
            kind,
            kind_resolved: true,
            rank: self.node_rank.read(cx).value().trim().parse().unwrap_or(0),
            selected: false,
            target: true,
            x,
            y,
            course_number,
            ..CourseNode::default()
        });
        self.refresh_auto_conflicts();
        self.select_node(&id, window, cx);
        self.status = format!("已添加 {id}").into();
        cx.notify();
    }

    fn add_class(&mut self, class: TeachingClass, window: &mut Window, cx: &mut Context<Self>) {
        let id = sanitize_id(&class.id);
        if id.is_empty() {
            self.status = "这个结果没有教学班编号".into();
            cx.notify();
            return;
        }
        if self
            .topology
            .nodes
            .iter()
            .any(|node| node.teaching_class_id == id)
        {
            self.select_node(&id, window, cx);
            return;
        }
        let (x, y) = next_pos(self.topology.nodes.len());
        let course_number = if class.course_number.trim().is_empty() {
            self.node_course.read(cx).value().trim().to_string()
        } else {
            class.course_number.clone()
        };
        if course_number.is_empty() {
            self.status = "这个结果没有课程编号".into();
            cx.notify();
            return;
        }
        let kind = kind_from_text(self.node_kind.read(cx).value().as_ref());
        let full = class_is_full(&class);
        let mut node = CourseNode {
            teaching_class_id: id.clone(),
            label: format!("[{}] {}", course_number, class.course_name),
            group: course_number.clone(),
            kind: kind.unwrap_or(CourseKind::Recommend),
            kind_resolved: kind.is_some_and(CourseKind::can_add),
            rank: 1,
            selected: class.chosen,
            target: true,
            x,
            y,
            course_number,
            full,
            has_test: class.has_test,
            ..CourseNode::default()
        };
        fill_schedule(&mut node, &self.timetable, &class.place);
        self.topology.nodes.push(node);
        self.refresh_auto_conflicts();
        self.select_node(&id, window, cx);
        self.status = if kind.is_some_and(CourseKind::can_add) {
            format!("已加入 {id}").into()
        } else {
            format!("已加入 {id}, 请粘贴或填写课程类型").into()
        };
        cx.notify();
    }

    fn load_selected(&mut self, cx: &mut Context<Self>) {
        for item in self.selected.clone() {
            let id = sanitize_id(&item.teaching_class_id);
            if item.is_test
                || id.is_empty()
                || self
                    .topology
                    .nodes
                    .iter()
                    .any(|node| node.teaching_class_id == id)
            {
                continue;
            }
            let (x, y) = next_pos(self.topology.nodes.len());
            let course_number = if item.course_number.trim().is_empty() {
                id.clone()
            } else {
                item.course_number.clone()
            };
            let mut node = CourseNode {
                teaching_class_id: id,
                label: format!("[{}] {}", course_number, item.course_name),
                group: course_number.clone(),
                rank: 900,
                selected: true,
                target: false,
                x,
                y,
                course_number,
                ..CourseNode::default()
            };
            fill_schedule(&mut node, &self.timetable, &item.place);
            self.topology.nodes.push(node);
        }
        self.refresh_auto_conflicts();
        self.status = format!("已载入 {} 个已选班", self.selected.len()).into();
        cx.notify();
    }

    fn load_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.topology = Topology {
            name: "示例: 跨类型多志愿 + 冲突联动".to_string(),
            ..Topology::default()
        };
        self.plan = None;
        let sample = [
            (
                "2026202721100000010101",
                "1000000101",
                "选修·旧班",
                true,
                false,
                3,
                40.0,
                40.0,
                1,
                1,
                2,
            ),
            (
                "2026202721100000020101",
                "1000000201",
                "必修·志愿1",
                false,
                true,
                1,
                40.0,
                250.0,
                1,
                1,
                2,
            ),
            (
                "2026202721100000020102",
                "1000000201",
                "必修·志愿2",
                false,
                true,
                2,
                310.0,
                250.0,
                2,
                3,
                4,
            ),
            (
                "2026202721100000020104",
                "1000000201",
                "必修·志愿4",
                false,
                true,
                4,
                580.0,
                250.0,
                3,
                5,
                6,
            ),
            (
                "2026202721100000030101",
                "1000000301",
                "课程B·旧",
                true,
                false,
                2,
                580.0,
                40.0,
                1,
                1,
                2,
            ),
            (
                "2026202721100000030102",
                "1000000301",
                "课程B·新",
                false,
                true,
                1,
                850.0,
                40.0,
                2,
                3,
                4,
            ),
        ];
        for (id, course, label, selected, target, rank, x, y, day, begin, end) in sample {
            self.topology.nodes.push(CourseNode {
                teaching_class_id: id.to_string(),
                label: label.to_string(),
                group: course.to_string(),
                course_number: course.to_string(),
                rank,
                selected,
                target,
                kind: CourseKind::Recommend,
                kind_resolved: true,
                x,
                y,
                day,
                begin_section: begin,
                end_section: end,
                slots: vec![(day, begin, end)],
                ..CourseNode::default()
            });
        }
        self.topology.replace_edges = vec![
            (
                "2026202721100000010101".into(),
                "2026202721100000020101".into(),
            ),
            (
                "2026202721100000010101".into(),
                "2026202721100000020102".into(),
            ),
            (
                "2026202721100000010101".into(),
                "2026202721100000020104".into(),
            ),
            (
                "2026202721100000030101".into(),
                "2026202721100000030102".into(),
            ),
        ];
        self.topology.conflicts = vec![(
            "2026202721100000020101".into(),
            "2026202721100000030101".into(),
        )];
        self.name.update(cx, |state, cx| {
            state.set_value("示例: 跨类型多志愿 + 冲突联动", window, cx);
        });
        self.select_node("2026202721100000010101", window, cx);
        self.generate(cx);
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id.clone() else {
            self.status = "请先选中节点".into();
            cx.notify();
            return;
        };
        self.topology
            .nodes
            .retain(|node| node.teaching_class_id != id);
        self.topology
            .conflicts
            .retain(|(a, b)| a != &id && b != &id);
        self.topology
            .replace_edges
            .retain(|(a, b)| a != &id && b != &id);
        self.selected_id = None;
        self.status = format!("已删除 {id}").into();
        cx.notify();
    }

    fn select_node(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_id = Some(id.to_string());
        if let Some(node) = self
            .topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
            .cloned()
        {
            self.node_id.update(cx, |state, cx| {
                state.set_value(node.teaching_class_id.clone(), window, cx);
            });
            self.node_course.update(cx, |state, cx| {
                state.set_value(node.course_number.clone(), window, cx);
            });
            self.node_kind.update(cx, |state, cx| {
                state.set_value(
                    if node.kind_resolved {
                        node.kind.short_label().to_string()
                    } else {
                        String::new()
                    },
                    window,
                    cx,
                );
            });
            self.node_label.update(cx, |state, cx| {
                state.set_value(node.label.clone(), window, cx);
            });
            self.node_rank.update(cx, |state, cx| {
                state.set_value(node.rank.to_string(), window, cx);
            });
        }
        cx.notify();
    }

    fn apply_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old_id) = self.selected_id.clone() else {
            self.status = "请先选中节点".into();
            cx.notify();
            return;
        };
        let new_id = sanitize_id(self.node_id.read(cx).value().as_ref());
        if new_id.is_empty() {
            self.status = "教学班编号仅允许数字与大写字母".into();
            cx.notify();
            return;
        }
        let course_number = self.node_course.read(cx).value().trim().to_string();
        if course_number.is_empty() {
            self.status = "请填写课程编号".into();
            cx.notify();
            return;
        }
        let kind = kind_from_text(self.node_kind.read(cx).value().as_ref());
        if new_id != old_id
            && self
                .topology
                .nodes
                .iter()
                .any(|node| node.teaching_class_id == new_id)
        {
            self.status = format!("重复 TeachingClassId: {new_id}").into();
            cx.notify();
            return;
        }
        let label = nonempty(self.node_label.read(cx).value().as_ref(), &course_number);
        let rank = self
            .node_rank
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .unwrap_or(0)
            .max(0);
        if let Some(node) = self.node_mut(&old_id) {
            node.teaching_class_id = new_id.clone();
            node.label = label;
            node.group = course_number.clone();
            node.course_number = course_number;
            if let Some(kind) = kind {
                node.kind = kind;
                node.kind_resolved = kind.can_add();
            }
            node.rank = rank;
        }
        if new_id != old_id {
            for (a, b) in &mut self.topology.conflicts {
                if a == &old_id {
                    *a = new_id.clone();
                }
                if b == &old_id {
                    *b = new_id.clone();
                }
            }
            for (a, b) in &mut self.topology.replace_edges {
                if a == &old_id {
                    *a = new_id.clone();
                }
                if b == &old_id {
                    *b = new_id.clone();
                }
            }
        }
        self.refresh_auto_conflicts();
        self.select_node(&new_id, window, cx);
        self.status = format!("已更新 {new_id}").into();
        cx.notify();
    }

    fn paste_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.status = "剪贴板是空的".into();
            cx.notify();
            return;
        };
        let Some(text) = item.text() else {
            self.status = "剪贴板里没有文本".into();
            cx.notify();
            return;
        };
        let clip = parse_class_clip(&text);
        if clip.teaching_class_id.is_empty()
            && clip.course_number.is_empty()
            && clip.kind.is_none()
        {
            self.status = "剪贴板里没有可粘贴的课程信息".into();
            cx.notify();
            return;
        }
        if !clip.teaching_class_id.is_empty() {
            self.node_id.update(cx, |state, cx| {
                state.set_value(clip.teaching_class_id.clone(), window, cx);
            });
        }
        if !clip.course_number.is_empty() {
            self.node_course.update(cx, |state, cx| {
                state.set_value(clip.course_number.clone(), window, cx);
            });
        }
        if let Some(kind) = clip.kind {
            self.node_kind.update(cx, |state, cx| {
                state.set_value(kind.short_label().to_string(), window, cx);
            });
        }
        self.status = "已粘贴课程信息, 可再手动调整".into();
        cx.notify();
    }

    fn add_allow_empty(&mut self, cx: &mut Context<Self>) {
        let group = self.allow_empty.read(cx).value().trim().to_string();
        if group.is_empty() {
            return;
        }
        if !self.topology.allow_empty.iter().any(|item| item == &group) {
            self.topology.allow_empty.push(group);
        }
        cx.notify();
    }

    fn toggle_conflict(&mut self, left: &str, right: &str, cx: &mut Context<Self>) {
        if self.group_of(left) == self.group_of(right) {
            self.status = format!(
                "同课「{}」默认互斥, 请用替换箭头表示换老师或换班",
                self.group_of(left)
            )
            .into();
            cx.notify();
            return;
        }
        if let Some(index) = self
            .topology
            .conflicts
            .iter()
            .position(|(a, b)| (a == left && b == right) || (a == right && b == left))
        {
            self.topology.conflicts.remove(index);
            self.status = format!("已删除冲突线 {left} — {right}").into();
        } else {
            self.topology
                .conflicts
                .push((left.to_string(), right.to_string()));
            self.status = format!("时间冲突 {left} — {right}").into();
        }
        cx.notify();
    }

    fn toggle_replace(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        if let Some(index) = self
            .topology
            .replace_edges
            .iter()
            .position(|(a, b)| a == from && b == to)
        {
            self.topology.replace_edges.remove(index);
            self.status = format!("已删除替换线 {from} → {to}").into();
            cx.notify();
            return;
        }
        if let Some(node) = self.node_mut(from) {
            node.selected = true;
            node.target = false;
        }
        if let Some(node) = self.node_mut(to) {
            node.selected = false;
            node.target = true;
        }
        self.topology
            .replace_edges
            .push((from.to_string(), to.to_string()));
        self.refresh_default_ranks(from);
        self.status = format!("替换 {from} → {to}").into();
        cx.notify();
    }

    fn refresh_default_ranks(&mut self, from: &str) {
        let targets: Vec<String> = self
            .topology
            .replace_edges
            .iter()
            .filter(|(src, _)| src == from)
            .map(|(_, dst)| dst.clone())
            .collect();
        let mut next = 1;
        for id in &targets {
            if self.node_rank(id) <= 0 {
                while self.rank_taken(from, &targets, next) {
                    next += 1;
                }
                if let Some(node) = self.node_mut(id) {
                    node.rank = next;
                }
                next += 1;
            }
        }
        if self.node_rank(from) <= 0 {
            let max = targets
                .iter()
                .map(|id| self.node_rank(id))
                .max()
                .unwrap_or(0);
            if let Some(node) = self.node_mut(from) {
                node.rank = max + 1;
            }
        }
    }

    fn rank_taken(&self, from: &str, targets: &[String], rank: i32) -> bool {
        self.node_rank(from) == rank || targets.iter().any(|id| self.node_rank(id) == rank)
    }

    fn node_rank(&self, id: &str) -> i32 {
        self.topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
            .map(|node| node.rank)
            .unwrap_or(0)
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        self.topology.name = nonempty(self.name.read(cx).value().as_ref(), "求解任务");
        self.refresh_auto_conflicts();
        if let Err(err) = validate_graph(&self.topology) {
            self.status = err.clone().into();
            self.plan = Some(Plan::failed(
                self.topology.name.clone(),
                err,
                self.topology.clone(),
            ));
            cx.notify();
            return;
        }
        if self.kind == JobKind::Rush {
            if let Some(full) = self
                .topology
                .nodes
                .iter()
                .find(|node| node.full && node.target && !node.selected)
            {
                let err = format!("{} 当前已满, 抢课不能选入", full.teaching_class_id);
                self.status = err.clone().into();
                self.plan = Some(Plan::failed(
                    self.topology.name.clone(),
                    err,
                    self.topology.clone(),
                ));
                cx.notify();
                return;
            }
        }
        let plan = kernel::solve(&self.topology);
        self.status = if plan.success {
            format!("求解成功, {} 步", plan.steps.len()).into()
        } else {
            plan.error.clone().into()
        };
        self.plan = Some(plan);
        cx.notify();
    }

    fn enqueue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plan.as_ref().is_none_or(|plan| !plan.success) {
            self.generate(cx);
        }
        let Some(plan) = self.plan.clone() else {
            return;
        };
        if !plan.success {
            return;
        }
        let check_capacity = self.kind == JobKind::Rush
            && self
                .session
                .as_ref()
                .is_some_and(|session| SelectPhase::of(&session.student) == SelectPhase::Direct);
        if let (Some(school), Some(session)) = (self.school.clone(), self.session.clone()) {
            let ids: Vec<String> = plan
                .target
                .iter()
                .filter(|id| {
                    !plan
                        .topology
                        .nodes
                        .iter()
                        .any(|node| node.teaching_class_id == **id && node.selected)
                })
                .cloned()
                .collect();
            let mut plan = plan;
            if let Err(err) = kernel::bind_plan_kinds(&mut plan) {
                self.status = err.into();
                cx.notify();
                return;
            }
            if !check_capacity {
                self.finish_enqueue(plan, window, cx);
                return;
            }
            cx.spawn_in(window, async move |this, cx| {
                let prepared = cx
                    .background_spawn(async move {
                        if check_capacity {
                            for id in ids {
                                if !school.class_free(&session.student, &session.token, &id)? {
                                    return Ok::<_, String>((plan, Some(id)));
                                }
                            }
                        }
                        Ok((plan, None))
                    })
                    .await;
                this.update_in(cx, |this, window, cx| match prepared {
                    Ok((_, Some(id))) => {
                        this.status = format!("{id} 当前已满, 抢课不能选入").into();
                        cx.notify();
                    }
                    Ok((plan, None)) => this.finish_enqueue(plan, window, cx),
                    Err(err) => {
                        this.status = err.into();
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let mut plan = plan;
        if let Err(err) = kernel::bind_plan_kinds(&mut plan) {
            self.status = err.into();
            cx.notify();
            return;
        }
        self.finish_enqueue(plan, window, cx);
    }

    fn finish_enqueue(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        let open_at = match self.when.read(cx).open_at(cx) {
            Ok(stamp) => Some(stamp),
            Err(err) => {
                self.status = err.into();
                cx.notify();
                return;
            }
        };
        match self.kind {
            JobKind::Rush => {
                rush::enqueue(plan, open_at);
            }
            JobKind::Watch => {
                watch::enqueue(
                    plan,
                    WatchSpec {
                        require_capacity: self.watch_capacity,
                        require_conflict: self.watch_conflict,
                        interval_ms: 2000,
                    },
                    open_at,
                );
            }
        }
        if let Some(host) = self.host.upgrade() {
            host.update(cx, |this, cx| {
                this.refresh_mission();
                this.status = "求解任务已入队, 请在列队中启动".into();
                cx.notify();
            });
        }
        window.remove_window();
    }

    fn search_courses(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let query = CourseQuery {
            kind: CourseKind::School,
            keyword: self.search.read(cx).value().to_string(),
            conflict: "2".to_string(),
            capacity: "2".to_string(),
            page: 0,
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
                                    chosen: course.selected,
                                    credit: course.credit,
                                    ..TeachingClass::default()
                                });
                            } else {
                                hits.extend(course.classes);
                            }
                        }
                        this.search_hits = hits;
                        this.status = format!("找到 {} 个教学班", this.search_hits.len()).into();
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_auto_conflicts(&mut self) {
        bind_topology_courses(&mut self.topology);
        let nodes = self.topology.nodes.clone();
        for i in 0..nodes.len() {
            for j in (i + 1)..nodes.len() {
                if !time_overlap(&nodes[i], &nodes[j]) {
                    continue;
                }
                if nodes[i].group.trim() == nodes[j].group.trim() {
                    continue;
                }
                let left = nodes[i].teaching_class_id.clone();
                let right = nodes[j].teaching_class_id.clone();
                let exists = self
                    .topology
                    .conflicts
                    .iter()
                    .any(|(a, b)| (a == &left && b == &right) || (a == &right && b == &left));
                if !exists {
                    self.topology.conflicts.push((left, right));
                }
            }
        }
    }

    fn node_mut(&mut self, id: &str) -> Option<&mut CourseNode> {
        self.topology
            .nodes
            .iter_mut()
            .find(|node| node.teaching_class_id == id)
    }

    fn group_of(&self, id: &str) -> String {
        self.topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
            .map(|node| node.group.clone())
            .unwrap_or_default()
    }
}

impl Render for SolveView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x282a36))
            .text_color(rgb(TEXT))
            .child(TitleBar::new().child(format!("{}  求解任务", self.kind.label())))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_3()
                    .child(self.toolbar(cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .gap_3()
                            .child(self.board(cx))
                            .child(self.side(cx)),
                    )
                    .child(div().text_color(rgb(HINT)).child(self.status.clone())),
            )
    }
}

fn port_dot(
    node_id: &str,
    kind: PortKind,
    color: u32,
    left: bool,
    down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    up: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let mut dot = div()
        .id(SharedString::from(format!(
            "port-{node_id}-{}",
            if kind == PortKind::Conflict { "c" } else { "r" }
        )))
        .absolute()
        .top(px(NODE_H * 0.5 - 7.0))
        .w(px(14.))
        .h(px(14.))
        .rounded_full()
        .bg(rgb(color))
        .border_1()
        .border_color(rgb(0x282a36))
        .on_mouse_down(MouseButton::Left, down)
        .on_mouse_up(MouseButton::Left, up);
    if left {
        dot = dot.left(px(0.));
    } else {
        dot = dot.right(px(0.));
    }
    dot
}

fn paint_edges(
    bounds: Bounds<Pixels>,
    pan_x: f32,
    pan_y: f32,
    nodes: &[CourseNode],
    conflicts: &[(String, String)],
    replaces: &[(String, String)],
    connect: &Option<ConnectDrag>,
    window: &mut Window,
) {
    let origin = bounds.origin;
    for (left, right) in conflicts {
        let Some(a) = nodes.iter().find(|node| node.teaching_class_id == *left) else {
            continue;
        };
        let Some(b) = nodes.iter().find(|node| node.teaching_class_id == *right) else {
            continue;
        };
        stroke_line(
            window,
            origin,
            a.x + pan_x,
            a.y + pan_y + NODE_H * 0.5,
            b.x + pan_x,
            b.y + pan_y + NODE_H * 0.5,
            rgb(RED),
        );
    }
    for (from, to) in replaces {
        let Some(a) = nodes.iter().find(|node| node.teaching_class_id == *from) else {
            continue;
        };
        let Some(b) = nodes.iter().find(|node| node.teaching_class_id == *to) else {
            continue;
        };
        let x1 = a.x + pan_x + NODE_W;
        let y1 = a.y + pan_y + NODE_H * 0.5;
        let x2 = b.x + pan_x + NODE_W;
        let y2 = b.y + pan_y + NODE_H * 0.5;
        stroke_line(window, origin, x1, y1, x2, y2, rgb(HINT));
        paint_arrow(window, origin, x1, y1, x2, y2, rgb(HINT));
    }
    if let Some(connect) = connect {
        if let Some(node) = nodes
            .iter()
            .find(|node| node.teaching_class_id == connect.id)
        {
            let x1 = if connect.kind == PortKind::Conflict {
                node.x + pan_x
            } else {
                node.x + pan_x + NODE_W
            };
            let y1 = node.y + pan_y + NODE_H * 0.5;
            let x2 = connect.mouse_x - f32::from(origin.x);
            let y2 = connect.mouse_y - f32::from(origin.y);
            let color = if connect.kind == PortKind::Conflict {
                rgb(RED)
            } else {
                rgb(HINT)
            };
            stroke_line(window, origin, x1, y1, x2, y2, color);
        }
    }
}

fn stroke_line(
    window: &mut Window,
    origin: Point<Pixels>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color: Rgba,
) {
    let mut builder = PathBuilder::stroke(px(2.5));
    builder.move_to(point(origin.x + px(x1), origin.y + px(y1)));
    builder.line_to(point(origin.x + px(x2), origin.y + px(y2)));
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_arrow(
    window: &mut Window,
    origin: Point<Pixels>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color: Rgba,
) {
    let mx = (x1 + x2) * 0.5;
    let my = (y1 + y2) * 0.5;
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let pxv = -uy;
    let pyv = ux;
    let mut builder = PathBuilder::fill();
    builder.move_to(point(
        origin.x + px(mx + ux * 8.0),
        origin.y + px(my + uy * 8.0),
    ));
    builder.line_to(point(
        origin.x + px(mx - ux * 6.0 + pxv * 5.0),
        origin.y + px(my - uy * 6.0 + pyv * 5.0),
    ));
    builder.line_to(point(
        origin.x + px(mx - ux * 6.0 - pxv * 5.0),
        origin.y + px(my - uy * 6.0 - pyv * 5.0),
    ));
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn intent_of(node: &CourseNode) -> (String, u32) {
    let rank = if node.rank > 0 {
        format!(" P{}", node.rank)
    } else {
        String::new()
    };
    match (node.selected, node.target) {
        (true, true) => (format!("意图: 保留{rank}"), 0x50fa7b),
        (true, false) => (format!("意图: 退课/替换前{rank}"), RED),
        (false, true) => (format!("意图: 选入/替换后{rank}"), HINT),
        (false, false) => (format!("意图: 无关{rank}"), ORANGE),
    }
}

fn next_pos(count: usize) -> (f32, f32) {
    let col = count % 3;
    let row = count / 3;
    (36.0 + col as f32 * 270.0, 28.0 + row as f32 * 210.0)
}

pub fn sanitize_id(raw: &str) -> String {
    raw.chars()
        .filter_map(|ch| {
            if ch.is_ascii_alphanumeric() {
                Some(ch.to_ascii_uppercase())
            } else {
                None
            }
        })
        .collect()
}

fn nonempty(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn empty_tag(group: &str) -> &str {
    if group.trim().is_empty() { "?" } else { group }
}

fn fill_schedule(node: &mut CourseNode, timetable: &[TimetableSlot], place: &str) {
    let mut slots = Vec::new();
    for slot in timetable {
        if slot.teaching_class_id == node.teaching_class_id
            && slot.day != 0
            && slot.begin_section != 0
        {
            let item = (
                slot.day,
                slot.begin_section,
                slot.end_section.max(slot.begin_section),
            );
            if !slots.contains(&item) {
                slots.push(item);
            }
            if node.course_number.is_empty() {
                node.course_number = slot.course_number.clone();
            }
            if node.group.is_empty() && !node.course_number.is_empty() {
                node.group = node.course_number.clone();
            }
        }
    }
    if slots.is_empty() {
        slots = kernel::parse_meetings(place);
    }
    if let Some((day, begin, end)) = slots.first().copied() {
        node.day = day;
        node.begin_section = begin;
        node.end_section = end;
    }
    node.slots = slots;
}

fn class_is_full(class: &TeachingClass) -> bool {
    let cap = class.capacity.trim().parse::<i32>().unwrap_or(0);
    let selected = class.selected_count.trim().parse::<i32>().unwrap_or(0);
    cap > 0 && selected >= cap
}

fn time_overlap(left: &CourseNode, right: &CourseNode) -> bool {
    for (day, begin, end) in left.meetings() {
        for (other_day, other_begin, other_end) in right.meetings() {
            if day != 0
                && day == other_day
                && begin != 0
                && other_begin != 0
                && begin <= other_end.max(other_begin)
                && other_begin <= end.max(begin)
            {
                return true;
            }
        }
    }
    false
}

fn bind_topology_courses(topology: &mut Topology) {
    for node in &mut topology.nodes {
        if node.course_number.trim().is_empty() && !node.group.trim().is_empty() {
            node.course_number = node.group.trim().to_string();
        }
        if node.group.trim().is_empty() && !node.course_number.trim().is_empty() {
            node.group = node.course_number.trim().to_string();
        }
    }
}

fn validate_graph(topology: &Topology) -> Result<(), String> {
    if topology.nodes.is_empty() {
        return Err("请先加入教学班".to_string());
    }
    let mut ids = Vec::new();
    for node in &topology.nodes {
        if sanitize_id(&node.teaching_class_id) != node.teaching_class_id {
            return Err(format!(
                "TeachingClassId 仅允许数字与大写字母: {}",
                node.teaching_class_id
            ));
        }
        if ids.iter().any(|id| id == &node.teaching_class_id) {
            return Err(format!("重复 TeachingClassId: {}", node.teaching_class_id));
        }
        ids.push(node.teaching_class_id.clone());
        if node.course_number.trim().is_empty() && node.group.trim().is_empty() {
            return Err(format!("{} 缺少课程编号", node.teaching_class_id));
        }
        if node.target && !node.selected && (!node.kind_resolved || !node.kind.can_add()) {
            return Err(format!("{} 缺少课程类型", node.teaching_class_id));
        }
    }
    let mut groups: Vec<String> = topology
        .nodes
        .iter()
        .map(|node| node.group.trim().to_string())
        .collect();
    groups.sort();
    groups.dedup();
    for group in groups {
        let count = topology
            .nodes
            .iter()
            .filter(|node| node.group.trim() == group)
            .count();
        if count > MAX_PER_TAG {
            return Err(format!("课程「{group}」最多 {MAX_PER_TAG} 个教学班"));
        }
    }
    if topology.nodes.len() >= 2 && related_components(topology) > 1 {
        return Err("存在互不关联的课, 本任务只放有关联操作, 无关请拆任务".to_string());
    }
    Ok(())
}

fn related_components(topology: &Topology) -> usize {
    let ids: Vec<String> = topology
        .nodes
        .iter()
        .map(|node| node.teaching_class_id.clone())
        .collect();
    let mut parent: Vec<usize> = (0..ids.len()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    }
    let index = |id: &str| ids.iter().position(|item| item == id);
    for i in 0..topology.nodes.len() {
        for j in (i + 1)..topology.nodes.len() {
            if topology.nodes[i]
                .group
                .trim()
                .eq_ignore_ascii_case(topology.nodes[j].group.trim())
                || time_overlap(&topology.nodes[i], &topology.nodes[j])
            {
                union(&mut parent, i, j);
            }
        }
    }
    for (a, b) in &topology.conflicts {
        if let (Some(i), Some(j)) = (index(a), index(b)) {
            union(&mut parent, i, j);
        }
    }
    for (a, b) in &topology.replace_edges {
        if let (Some(i), Some(j)) = (index(a), index(b)) {
            union(&mut parent, i, j);
        }
    }
    let mut roots = Vec::new();
    for i in 0..ids.len() {
        let root = find(&mut parent, i);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots.len()
}

fn input(
    window: &mut Window,
    cx: &mut Context<SolveView>,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}
