use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::tag::Tag;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{AppView, HINT, LINE, ORANGE, PURPLE, RED, TEXT, filter_box};
use super::mission::MissionUi;
use crate::api::CourseKind;
use crate::kernel::CourseNode;
use crate::store::JobKind;

pub const NODE_W: f32 = 236.0;
pub const NODE_H: f32 = 198.0;
const MAX_PER_TAG: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortKind {
    Conflict,
    Replace,
}

#[derive(Clone, Debug)]
pub struct DragState {
    pub id: String,
    pub start_mouse_x: f32,
    pub start_mouse_y: f32,
    pub start_x: f32,
    pub start_y: f32,
}

impl AppView {
    pub(crate) fn solve_page(&mut self, kind: JobKind, cx: &mut Context<Self>) -> AnyElement {
        let phase = self.phase();
        div()
            .id(SharedString::from(format!("solve-{}", kind.label())))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .child(
                GroupBox::new()
                    .fill()
                    .title(format!("{}  拓扑求解", kind.label()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_color(rgb(HINT)).child(phase.hint()))
                            .child(div().text_color(rgb(HINT)).child(
                                "左口连跨类型时间冲突, 右口拉替换箭头. 同类型默认互斥. 优先级只在本替换链内有效",
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(div().w(px(200.)).child(Input::new(&self.mission.name)))
                                    .child(div().w(px(280.)).child(Input::new(&self.mission.open_at)))
                                    .child(
                                        Button::new("graph-add-node")
                                            .primary()
                                            .label("添加节点")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_graph_node(window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("graph-load-selected")
                                            .label("载入已选")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.load_selected_nodes(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("graph-sample")
                                            .label("载入换课示例")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.load_graph_sample(window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("graph-delete")
                                            .danger()
                                            .label("删除选中")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.delete_selected_node(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("graph-solve")
                                            .label("生成计划")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.solve_mission(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "graph-queue-{}",
                                            kind.label()
                                        )))
                                        .label("加入列队")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_current_plan(kind, cx)
                                        })),
                                    ),
                            )
                            .when(kind == JobKind::Watch, |this| {
                                this.child(self.watch_flags(cx))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .child(self.graph_board(cx))
                    .child(self.graph_side(cx)),
            )
            .child(div().text_color(rgb(HINT)).child(self.status.clone()))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.mission.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }

    fn graph_board(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let nodes = self.mission.topology.nodes.clone();
        let conflicts = self.mission.topology.conflicts.clone();
        let replaces = self.mission.topology.replace_edges.clone();
        let mut board = div()
            .id("graph-board")
            .relative()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(0x1b1c26))
            .overflow_hidden()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.drag_graph_node(event, cx);
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.mission.pending_port.take().is_some() {
                    this.status = "已取消连线".into();
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        paint_edges(bounds, &nodes, &conflicts, &replaces, window);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );

        if self.mission.topology.nodes.is_empty() {
            board = board.child(
                div()
                    .absolute()
                    .top(px(24.))
                    .left(px(24.))
                    .text_color(rgb(HINT))
                    .child("添加节点后, 拖动卡片排位置. 先点端口再点另一同类端口即可连线"),
            );
        }

        for node in &self.mission.topology.nodes {
            board = board.child(self.graph_node(node, cx));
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
                .child(
                    div()
                        .text_color(rgb(RED))
                        .child("红线: 跨类型时间冲突, 无箭头"),
                )
                .child(
                    div()
                        .text_color(rgb(HINT))
                        .child("蓝线: 替换, 箭头从旧班指向新班"),
                )
                .child(
                    div()
                        .text_color(rgb(ORANGE))
                        .child("同类型默认冲突, 不必画红线"),
                )
                .child(
                    div()
                        .text_color(rgb(PURPLE))
                        .child("一退可对多选, 多退换一会自动聚包"),
                ),
        )
    }

    fn graph_node(&self, node: &CourseNode, cx: &mut Context<Self>) -> impl IntoElement {
        let id = node.teaching_class_id.clone();
        let selected = self.mission.selected_id.as_deref() == Some(id.as_str());
        let pending_conflict =
            self.mission.pending_port.as_ref() == Some(&(id.clone(), PortKind::Conflict));
        let pending_replace =
            self.mission.pending_port.as_ref() == Some(&(id.clone(), PortKind::Replace));
        let intent = intent_of(node);
        let chrome = if selected { PURPLE } else { LINE };
        div()
            .id(SharedString::from(format!("gnode-{id}")))
            .absolute()
            .left(px(node.x))
            .top(px(node.y))
            .w(px(NODE_W))
            .h(px(NODE_H))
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
                        this.select_graph_node(&id, window, cx);
                        this.mission.drag = Some(DragState {
                            id: id.clone(),
                            start_mouse_x: f32::from(event.position.x),
                            start_mouse_y: f32::from(event.position.y),
                            start_x: this
                                .mission
                                .topology
                                .nodes
                                .iter()
                                .find(|node| node.teaching_class_id == id)
                                .map(|node| node.x)
                                .unwrap_or(0.0),
                            start_y: this
                                .mission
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
            .on_click(cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
            }))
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
                    .items_center()
                    .gap_2()
                    .child(div().text_color(rgb(HINT)).child("类型标签"))
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(rgb(tag_color(&node.group)))
                            .text_color(rgb(0x1e1f29))
                            .child(empty_tag(&node.group).to_string()),
                    )
                    .child(div().text_color(rgb(HINT)).child(format!(
                        "优先级 {}",
                        if node.rank > 0 {
                            node.rank.to_string()
                        } else {
                            "未设".to_string()
                        }
                    ))),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Checkbox::new(SharedString::from(format!("g-sel-{id}")))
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
                        Checkbox::new(SharedString::from(format!("g-tgt-{id}")))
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
            .child(
                div()
                    .flex()
                    .justify_between()
                    .mt_1()
                    .child(port_chip(
                        &id,
                        "冲突",
                        RED,
                        pending_conflict,
                        cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.click_port(&id, PortKind::Conflict, cx);
                            }
                        }),
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    ))
                    .child(port_chip(
                        &id,
                        "替换",
                        HINT,
                        pending_replace,
                        cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.click_port(&id, PortKind::Replace, cx);
                            }
                        }),
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    )),
            )
    }

    fn graph_side(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self
            .mission
            .selected_id
            .as_ref()
            .and_then(|id| {
                self.mission
                    .topology
                    .nodes
                    .iter()
                    .find(|node| node.teaching_class_id == *id)
            })
            .cloned();
        let mut steps = div().flex().flex_col().gap_1();
        if let Some(plan) = &self.mission.plan {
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
            .id("graph-side")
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
                        .child(Input::new(&self.mission.node_id))
                        .child(Input::new(&self.mission.node_label))
                        .child(Input::new(&self.mission.node_group))
                        .child(Input::new(&self.mission.node_rank))
                        .child(filter_box(&self.mission.node_kind, "类别: ", 200.))
                        .child(
                            Button::new("graph-apply-node")
                                .label("写入选中节点")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply_selected_fields(window, cx)
                                })),
                        )
                        .when_some(selected, |this, node| {
                            this.child(div().text_color(rgb(HINT)).child(format!(
                                "{}  组 {}  序 {}",
                                node.teaching_class_id, node.group, node.rank
                            )))
                        })
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(Input::new(&self.mission.allow_empty))
                                .child(
                                    Button::new("graph-allow-empty").label("允许空窗").on_click(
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
            .child(
                GroupBox::new().outline().title("查课加入").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(filter_box(&self.mission.quick_kind, "类别: ", 200.))
                        .child(Input::new(&self.mission.quick_search))
                        .child(
                            Button::new("graph-search")
                                .label("搜索")
                                .on_click(cx.listener(|this, _, _, cx| this.search_quick(cx))),
                        )
                        .child(self.graph_search_hits(cx)),
                ),
            )
            .child(
                GroupBox::new()
                    .fill()
                    .title("原子步骤")
                    .child(div().id("graph-steps").overflow_y_scroll().child(steps)),
            )
    }

    fn graph_search_hits(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("graph-hits")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(180.))
            .overflow_y_scroll();
        for (index, class) in self.mission.search_hits.iter().take(8).enumerate() {
            let class = class.clone();
            list = list.child(
                Button::new(SharedString::from(format!("graph-hit-{index}")))
                    .small()
                    .label(format!(
                        "[{}] {} {}",
                        class.course_number, class.course_name, class.course_index
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_graph_class(class.clone(), window, cx)
                    })),
            );
        }
        list
    }

    fn add_graph_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.mission.node_id.read(cx).value().to_string();
        let id = sanitize_id(&raw);
        let id = if id.is_empty() {
            format!("TC{:03}", self.mission.topology.nodes.len() + 1)
        } else {
            id
        };
        if self
            .mission
            .topology
            .nodes
            .iter()
            .any(|node| node.teaching_class_id == id)
        {
            self.status = format!("节点 {id} 已存在").into();
            cx.notify();
            return;
        }
        let label = nonempty_graph(self.mission.node_label.read(cx).value().as_ref(), "新课程");
        let group = nonempty_graph(self.mission.node_group.read(cx).value().as_ref(), "A");
        let rank = self
            .mission
            .node_rank
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        let (x, y) = next_pos(self.mission.topology.nodes.len());
        self.mission.topology.nodes.push(CourseNode {
            teaching_class_id: id.clone(),
            label,
            group,
            kind: self.mission.kind,
            rank,
            selected: false,
            target: true,
            x,
            y,
        });
        self.select_graph_node(&id, window, cx);
        self.status = format!("已添加 {id}. 左口连冲突, 右口连替换").into();
        cx.notify();
    }

    fn add_graph_class(
        &mut self,
        class: crate::api::TeachingClass,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = sanitize_id(&class.id);
        if id.is_empty() {
            self.status = "这个结果没有教学班编号".into();
            cx.notify();
            return;
        }
        if self
            .mission
            .topology
            .nodes
            .iter()
            .any(|node| node.teaching_class_id == id)
        {
            self.select_graph_node(&id, window, cx);
            self.status = format!("节点已存在, 已选中 {id}").into();
            cx.notify();
            return;
        }
        let (x, y) = next_pos(self.mission.topology.nodes.len());
        let group = if class.course_number.is_empty() {
            id.clone()
        } else {
            class.course_number.clone()
        };
        self.mission.topology.nodes.push(CourseNode {
            teaching_class_id: id.clone(),
            label: format!("[{}] {}", class.course_number, class.course_name),
            group,
            kind: self.mission.search_kind,
            rank: 1,
            selected: class.chosen,
            target: true,
            x,
            y,
        });
        self.select_graph_node(&id, window, cx);
        self.status = format!("已从查课加入 {id}").into();
        cx.notify();
    }

    pub(crate) fn load_selected_nodes(&mut self, cx: &mut Context<Self>) {
        for item in self.selected.clone() {
            if item.teaching_class_id.is_empty() {
                continue;
            }
            let id = sanitize_id(&item.teaching_class_id);
            if id.is_empty()
                || self
                    .mission
                    .topology
                    .nodes
                    .iter()
                    .any(|node| node.teaching_class_id == id)
            {
                continue;
            }
            let (x, y) = next_pos(self.mission.topology.nodes.len());
            self.mission.topology.nodes.push(CourseNode {
                teaching_class_id: id,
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
                x,
                y,
            });
        }
        self.status = format!("已载入 {} 个已选班", self.selected.len()).into();
        cx.notify();
    }

    fn load_graph_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mission.topology.nodes.clear();
        self.mission.topology.conflicts.clear();
        self.mission.topology.replace_edges.clear();
        self.mission.topology.bundles.clear();
        self.mission.plan = None;
        let sample = [
            ("E1", "选修", "选修·旧班", true, false, 3, 40.0, 40.0),
            ("M2", "必修", "必修·志愿1", false, true, 1, 40.0, 240.0),
            ("M3", "必修", "必修·志愿2", false, true, 2, 290.0, 240.0),
            ("M4", "必修", "必修·志愿4", false, true, 4, 540.0, 240.0),
            ("B1", "B", "课程B·旧", true, false, 2, 540.0, 40.0),
            ("B2", "B", "课程B·新", false, true, 1, 790.0, 40.0),
        ];
        for (id, group, label, selected, target, rank, x, y) in sample {
            self.mission.topology.nodes.push(CourseNode {
                teaching_class_id: id.to_string(),
                label: label.to_string(),
                group: group.to_string(),
                kind: CourseKind::Recommend,
                rank,
                selected,
                target,
                x,
                y,
            });
        }
        self.mission.topology.replace_edges = vec![
            ("E1".into(), "M2".into()),
            ("E1".into(), "M3".into()),
            ("E1".into(), "M4".into()),
            ("B1".into(), "B2".into()),
        ];
        self.mission.topology.conflicts = vec![("M2".into(), "B1".into())];
        self.mission.name.update(cx, |state, cx| {
            state.set_value("示例: 跨类型多志愿 + 冲突联动", window, cx);
        });
        self.select_graph_node("E1", window, cx);
        self.solve_mission(cx);
        if self.mission.plan.as_ref().is_some_and(|plan| plan.success) {
            self.status = "已载入换课示例并生成计划".into();
        }
    }

    fn delete_selected_node(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.mission.selected_id.clone() else {
            self.status = "请先选中节点".into();
            cx.notify();
            return;
        };
        self.mission
            .topology
            .nodes
            .retain(|node| node.teaching_class_id != id);
        self.mission
            .topology
            .conflicts
            .retain(|(a, b)| a != &id && b != &id);
        self.mission
            .topology
            .replace_edges
            .retain(|(a, b)| a != &id && b != &id);
        self.mission.selected_id = None;
        self.mission.pending_port = None;
        self.status = format!("已删除节点 {id}").into();
        cx.notify();
    }

    fn select_graph_node(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.mission.selected_id = Some(id.to_string());
        if let Some(node) = self
            .mission
            .topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
            .cloned()
        {
            self.mission.node_id.update(cx, |state, cx| {
                state.set_value(node.teaching_class_id.clone(), window, cx);
            });
            self.mission.node_label.update(cx, |state, cx| {
                state.set_value(node.label.clone(), window, cx);
            });
            self.mission.node_group.update(cx, |state, cx| {
                state.set_value(node.group.clone(), window, cx);
            });
            self.mission.node_rank.update(cx, |state, cx| {
                state.set_value(node.rank.to_string(), window, cx);
            });
            self.mission.kind = node.kind;
        }
        cx.notify();
    }

    fn apply_selected_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old_id) = self.mission.selected_id.clone() else {
            self.status = "请先选中节点".into();
            cx.notify();
            return;
        };
        let new_id = sanitize_id(self.mission.node_id.read(cx).value().as_ref());
        if new_id.is_empty() {
            self.status = "教学班编号仅允许数字与大写字母".into();
            cx.notify();
            return;
        }
        if new_id != old_id
            && self
                .mission
                .topology
                .nodes
                .iter()
                .any(|node| node.teaching_class_id == new_id)
        {
            self.status = format!("重复 TeachingClassId: {new_id}").into();
            cx.notify();
            return;
        }
        let label = nonempty_graph(self.mission.node_label.read(cx).value().as_ref(), &new_id);
        let group = nonempty_graph(self.mission.node_group.read(cx).value().as_ref(), &new_id);
        let rank = self
            .mission
            .node_rank
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .unwrap_or(0)
            .max(0);
        let kind = self.mission.kind;
        if let Some(node) = self.node_mut(&old_id) {
            node.teaching_class_id = new_id.clone();
            node.label = label;
            node.group = group;
            node.rank = rank;
            node.kind = kind;
        }
        if new_id != old_id {
            for (a, b) in &mut self.mission.topology.conflicts {
                if a == &old_id {
                    *a = new_id.clone();
                }
                if b == &old_id {
                    *b = new_id.clone();
                }
            }
            for (a, b) in &mut self.mission.topology.replace_edges {
                if a == &old_id {
                    *a = new_id.clone();
                }
                if b == &old_id {
                    *b = new_id.clone();
                }
            }
        }
        self.select_graph_node(&new_id, window, cx);
        self.status = format!("已更新节点 {new_id}").into();
        cx.notify();
    }

    fn click_port(&mut self, id: &str, kind: PortKind, cx: &mut Context<Self>) {
        match self.mission.pending_port.clone() {
            None => {
                self.mission.pending_port = Some((id.to_string(), kind));
                self.status = match kind {
                    PortKind::Conflict => format!("已选 {id} 冲突口, 再点另一节点冲突口").into(),
                    PortKind::Replace => format!("已选 {id} 替换口, 再点目标节点替换口").into(),
                };
            }
            Some((_, pending_kind)) if pending_kind != kind => {
                self.mission.pending_port = None;
                self.status = "不能将冲突口与替换口相连".into();
            }
            Some((from, _)) if from == id => {
                self.mission.pending_port = None;
                self.status = "已取消连线".into();
            }
            Some((from, PortKind::Conflict)) => {
                self.mission.pending_port = None;
                self.toggle_conflict(&from, id, cx);
                return;
            }
            Some((from, PortKind::Replace)) => {
                self.mission.pending_port = None;
                self.toggle_replace(&from, id, cx);
                return;
            }
        }
        cx.notify();
    }

    fn toggle_conflict(&mut self, left: &str, right: &str, cx: &mut Context<Self>) {
        let left_tag = self.group_of(left);
        let right_tag = self.group_of(right);
        if !left_tag.is_empty() && left_tag.eq_ignore_ascii_case(&right_tag) {
            self.status = format!("同类型「{left_tag}」默认冲突, 请用替换箭头表示换班").into();
            cx.notify();
            return;
        }
        if let Some(index) = self
            .mission
            .topology
            .conflicts
            .iter()
            .position(|(a, b)| (a == left && b == right) || (a == right && b == left))
        {
            self.mission.topology.conflicts.remove(index);
            self.status = format!("已删除冲突线 {left} — {right}").into();
        } else {
            self.mission
                .topology
                .conflicts
                .push((left.to_string(), right.to_string()));
            self.status = format!("时间冲突 {left} — {right}").into();
        }
        cx.notify();
    }

    fn toggle_replace(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        if let Some(index) = self
            .mission
            .topology
            .replace_edges
            .iter()
            .position(|(a, b)| a == from && b == to)
        {
            self.mission.topology.replace_edges.remove(index);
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
        self.mission
            .topology
            .replace_edges
            .push((from.to_string(), to.to_string()));
        self.refresh_default_ranks(from);
        let cross = if self.group_of(from).eq_ignore_ascii_case(&self.group_of(to)) {
            "同类型"
        } else {
            "跨类型"
        };
        self.status = format!("{cross}替换 {from} → {to}").into();
        cx.notify();
    }

    fn refresh_default_ranks(&mut self, from: &str) {
        let targets: Vec<String> = self
            .mission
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
        if self.node_rank(from) == rank {
            return true;
        }
        targets.iter().any(|id| self.node_rank(id) == rank)
    }

    fn node_rank(&self, id: &str) -> i32 {
        self.mission
            .topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
            .map(|node| node.rank)
            .unwrap_or(0)
    }

    fn drag_graph_node(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.mission.drag.clone() else {
            return;
        };
        if !event.dragging() {
            return;
        }
        let dx = f32::from(event.position.x) - drag.start_mouse_x;
        let dy = f32::from(event.position.y) - drag.start_mouse_y;
        if let Some(node) = self.node_mut(&drag.id) {
            node.x = (drag.start_x + dx).max(8.0);
            node.y = (drag.start_y + dy).max(8.0);
        }
        cx.notify();
    }

    fn node_mut(&mut self, id: &str) -> Option<&mut CourseNode> {
        self.mission
            .topology
            .nodes
            .iter_mut()
            .find(|node| node.teaching_class_id == id)
    }

    fn group_of(&self, id: &str) -> String {
        self.mission
            .topology
            .nodes
            .iter()
            .find(|node| node.teaching_class_id == id)
            .map(|node| node.group.clone())
            .unwrap_or_default()
    }

    pub(crate) fn apply_graph_for_solve(&mut self) -> Result<(), String> {
        for (from, to) in self.mission.topology.replace_edges.clone() {
            if let Some(node) = self.node_mut(&from) {
                node.selected = true;
                node.target = false;
            }
            if let Some(node) = self.node_mut(&to) {
                node.selected = false;
                node.target = true;
            }
        }
        validate_graph(&self.mission)
    }
}

fn port_chip(
    node_id: &str,
    label: &'static str,
    color: u32,
    active: bool,
    listener: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("port-{node_id}-{label}")))
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(color))
        .bg(if active { rgb(color) } else { rgb(0x21222c) })
        .text_color(if active { rgb(0x282a36) } else { rgb(color) })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, down)
        .on_click(listener)
        .child(label)
}

fn paint_edges(
    bounds: Bounds<Pixels>,
    nodes: &[CourseNode],
    conflicts: &[(String, String)],
    replaces: &[(String, String)],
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
            a.x + 8.0,
            a.y + NODE_H * 0.5,
            b.x + 8.0,
            b.y + NODE_H * 0.5,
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
        let x1 = a.x + NODE_W - 8.0;
        let y1 = a.y + NODE_H * 0.5;
        let x2 = b.x + NODE_W - 8.0;
        let y2 = b.y + NODE_H * 0.5;
        stroke_line(window, origin, x1, y1, x2, y2, rgb(HINT));
        paint_arrow(window, origin, x1, y1, x2, y2, rgb(HINT));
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
    let tip_x = mx + ux * 8.0;
    let tip_y = my + uy * 8.0;
    let left_x = mx - ux * 6.0 + pxv * 5.0;
    let left_y = my - uy * 6.0 + pyv * 5.0;
    let right_x = mx - ux * 6.0 - pxv * 5.0;
    let right_y = my - uy * 6.0 - pyv * 5.0;
    let mut builder = PathBuilder::fill();
    builder.move_to(point(origin.x + px(tip_x), origin.y + px(tip_y)));
    builder.line_to(point(origin.x + px(left_x), origin.y + px(left_y)));
    builder.line_to(point(origin.x + px(right_x), origin.y + px(right_y)));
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
    (40.0 + col as f32 * 250.0, 36.0 + row as f32 * 196.0)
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

fn nonempty_graph(value: &str, fallback: &str) -> String {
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

fn tag_color(group: &str) -> u32 {
    let mut hash = 0u32;
    for ch in group.chars() {
        hash = hash.wrapping_add((ch as u32).wrapping_mul(37));
    }
    let r = 0x80 + (hash % 0x60);
    let g = 0x70 + ((hash.wrapping_mul(3)) % 0x70);
    let b = 0xc0 + ((hash.wrapping_mul(5)) % 0x3f);
    (r << 16) | (g << 8) | b
}

fn validate_graph(mission: &MissionUi) -> Result<(), String> {
    let nodes = &mission.topology.nodes;
    if nodes.is_empty() {
        return Err("请先加入教学班".to_string());
    }
    let mut ids = Vec::new();
    for node in nodes {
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
        if node.group.trim().is_empty() {
            return Err(format!("{} 缺少类型标签", node.teaching_class_id));
        }
    }
    let mut tags: Vec<String> = nodes
        .iter()
        .map(|node| node.group.trim().to_string())
        .collect();
    tags.sort();
    tags.dedup();
    for tag in tags {
        let count = nodes
            .iter()
            .filter(|node| node.group.trim().eq_ignore_ascii_case(&tag))
            .count();
        if count > MAX_PER_TAG {
            return Err(format!("类型标签「{tag}」最多 {MAX_PER_TAG} 个教学班"));
        }
    }
    if nodes.len() >= 2 && related_components(mission) > 1 {
        return Err("存在互不关联的课, 本任务只放有关联操作, 无关请拆任务".to_string());
    }
    Ok(())
}

fn related_components(mission: &MissionUi) -> usize {
    let ids: Vec<String> = mission
        .topology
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
    for i in 0..mission.topology.nodes.len() {
        for j in (i + 1)..mission.topology.nodes.len() {
            if mission.topology.nodes[i]
                .group
                .trim()
                .eq_ignore_ascii_case(mission.topology.nodes[j].group.trim())
            {
                union(&mut parent, i, j);
            }
        }
    }
    for (a, b) in &mission.topology.conflicts {
        if let (Some(i), Some(j)) = (index(a), index(b)) {
            union(&mut parent, i, j);
        }
    }
    for (a, b) in &mission.topology.replace_edges {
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
