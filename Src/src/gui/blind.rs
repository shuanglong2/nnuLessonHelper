use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, TitleBar};
use gpui_kit::*;

use super::app::{AppView, BG, FilterOption, HINT, TEXT};
use crate::kernel::{BlindWatch, PathCost, Plan, Topology, WatchSpec};
use crate::link;
use crate::watch;

pub struct BlindView {
    host: WeakEntity<AppView>,
    kind: Entity<SelectState<SearchableVec<FilterOption>>>,
    category: Entity<SelectState<SearchableVec<FilterOption>>>,
    kind_label: String,
    category_code: String,
    category_label: String,
    allow_untagged: bool,
    tag_options: Vec<String>,
    tag_checked: Vec<bool>,
    status: SharedString,
    busy: bool,
    close_after: bool,
}

impl BlindView {
    pub fn new(host: WeakEntity<AppView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind_options = kind_options();
        let first_kind_label = kind_options
            .first()
            .map(|item| item.label.clone())
            .unwrap_or_else(|| "博雅".to_string());
        let options = boya_options();
        let first = options.first().cloned().unwrap_or(FilterOption {
            code: "01".to_string(),
            label: "人文与社会".to_string(),
        });
        let kind = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(kind_options),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(false)
        });
        let category = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(options),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        cx.subscribe(
            &kind,
            |this, _, event: &SelectEvent<SearchableVec<FilterOption>>, cx| {
                if let SelectEvent::Confirm(Some(code)) = event {
                    this.kind_label = kind_label_of(code);
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe(
            &category,
            |this, _, event: &SelectEvent<SearchableVec<FilterOption>>, cx| {
                if let SelectEvent::Confirm(Some(code)) = event {
                    this.category_code = code.clone();
                    this.category_label = label_of(code);
                    cx.notify();
                }
            },
        )
        .detach();
        let tag_options = watch::known_course_tags();
        let tag_checked = vec![false; tag_options.len()];
        Self {
            host,
            kind,
            category,
            kind_label: first_kind_label,
            category_code: first.code,
            category_label: first.label,
            allow_untagged: true,
            tag_options,
            tag_checked,
            status: "选择博雅小类后入队. 有新课开放或空闲且不冲突就选, 满 3 门或 7 学分停止"
                .into(),
            busy: false,
            close_after: false,
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.category_code.trim().is_empty() {
            self.status = "请选择博雅小类".into();
            cx.notify();
            return;
        }
        let selected_tags: Vec<String> = self
            .tag_options
            .iter()
            .zip(self.tag_checked.iter())
            .filter(|(_, checked)| **checked)
            .map(|(tag, _)| tag.clone())
            .collect();
        if !self.allow_untagged && selected_tags.is_empty() {
            self.status = "请至少勾选无tag或一个课程标签".into();
            cx.notify();
            return;
        }
        let label = if self.category_label.trim().is_empty() {
            label_of(&self.category_code)
        } else {
            self.category_label.clone()
        };
        let kind_label = if self.kind_label.trim().is_empty() {
            "博雅".to_string()
        } else {
            self.kind_label.clone()
        };
        let plan = Plan {
            name: format!("盲抢 {kind_label} {label}"),
            success: true,
            error: String::new(),
            sequential_only: true,
            steps: Vec::new(),
            target: Vec::new(),
            theoretical: Vec::new(),
            warnings: Vec::new(),
            cost: PathCost::default(),
            topology: Topology::default(),
        };
        let watch = WatchSpec {
            require_capacity: true,
            require_conflict: true,
            interval_ms: 5000,
            blind: Some(BlindWatch {
                kind: kind_label,
                category: self.category_code.clone(),
                label,
                allow_untagged: self.allow_untagged,
                tags: selected_tags,
            }),
        };
        self.busy = true;
        self.status = "正在入队".into();
        cx.notify();
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    link::enqueue(crate::store::JobKind::Watch, plan, Some(watch), None)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        if let Some(host) = host.upgrade() {
                            host.update(cx, |host, cx| {
                                host.refresh_queue_async(cx);
                                host.status = "盲抢任务已入队, 请在列队中启动".into();
                                cx.notify();
                            });
                        }
                        this.status = "盲抢任务已入队".into();
                        this.close_after = true;
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for BlindView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.close_after {
            window.remove_window();
        }
        let mut tags = div().flex().flex_col().gap_2();
        tags = tags.child(
            Checkbox::new("blind-tag-none")
                .label(watch::UNTAGGED_LABEL)
                .checked(self.allow_untagged)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.allow_untagged = *checked;
                    cx.notify();
                })),
        );
        for (index, tag) in self.tag_options.iter().enumerate() {
            let checked = self.tag_checked.get(index).copied().unwrap_or(false);
            tags = tags.child(
                Checkbox::new(SharedString::from(format!("blind-tag-{index}")))
                    .label(tag.clone())
                    .checked(checked)
                    .on_click(cx.listener(move |this, value: &bool, _, cx| {
                        if let Some(item) = this.tag_checked.get_mut(index) {
                            *item = *value;
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(TitleBar::new().child("监视  盲抢"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .p_5()
                    .gap_4()
                    .child(div().text_color(rgb(HINT)).child(
                        "不知道何时有课、有什么课也可以. 先划定博雅小类, 启动后持续监视. 小类里有新开放或变空闲的课, 且与你不冲突, 就立即选课. 博雅满 3 门或 7 学分后停止. 带标签的课默认不选, 勾选对应标签后才会选. 只勾某个标签且不勾无tag, 就只选带该标签的课",
                    ))
                    .child(
                        div().w(px(320.)).child(
                            Select::new(&self.kind)
                                .title_prefix("大类: ")
                                .placeholder("选择大类"),
                        ),
                    )
                    .child(
                        div().w(px(320.)).child(
                            Select::new(&self.category)
                                .title_prefix("小类: ")
                                .placeholder("选择小类"),
                        ),
                    )
                    .child(div().text_color(rgb(HINT)).child("课程标签"))
                    .child(tags)
                    .child(div().text_color(rgb(HINT)).child(self.status.clone()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("blind-cancel")
                                    .label("取消")
                                    .on_click(cx.listener(|_, _, window, _| {
                                        window.remove_window();
                                    })),
                            )
                            .child(Button::new("blind-ok").primary().label("确认").on_click(
                                cx.listener(|this, _, _, cx| this.confirm(cx)),
                            )),
                    ),
            )
    }
}

fn kind_options() -> Vec<FilterOption> {
    watch::boya_kinds()
        .into_iter()
        .map(|(code, label)| FilterOption {
            code: code.to_string(),
            label: label.to_string(),
        })
        .collect()
}

fn boya_options() -> Vec<FilterOption> {
    watch::boya_subcategories()
        .into_iter()
        .map(|(code, label)| FilterOption {
            code: code.to_string(),
            label: label.to_string(),
        })
        .collect()
}

fn kind_label_of(code: &str) -> String {
    watch::boya_kinds()
        .into_iter()
        .find(|(item, _)| *item == code)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| code.to_string())
}

fn label_of(code: &str) -> String {
    watch::boya_subcategories()
        .into_iter()
        .find(|(item, _)| *item == code)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| code.to_string())
}
