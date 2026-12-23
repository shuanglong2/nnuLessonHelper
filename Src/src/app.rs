use std::fs;

use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::component::{
    ActiveTheme, Disableable, TitleBar,
    button::{Button, ButtonVariants},
    label::Label,
    scroll::ScrollableElement,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::client::{
    Course, CourseKind, CoursePage, CourseQuery, School, Session, Student, VolunteerItem,
};
use crate::cred;
use crate::paths;

const BLUE: u32 = 0x2655c8;
const BLUE_ACTIVE: u32 = 0x047adc;
const HEAD_BG: u32 = 0xe6f0fc;
const PAGE_BG: u32 = 0xeef3fa;
const TEXT: u32 = 0x3f4752;
const LINE: u32 = 0xe6eaf0;
const WHITE: u32 = 0xffffff;
const MUTED: u32 = 0x8a93a0;
const DANGER: u32 = 0xcc0000;

struct AppView {
    username: Entity<InputState>,
    password: Entity<InputState>,
    search: Entity<InputState>,
    status: SharedString,
    busy: bool,
    captcha: Option<SharedString>,
    captcha_path: Option<std::path::PathBuf>,
    school: Option<School>,
    session: Option<Session>,
    page: Page,
    kind: CourseKind,
    query: CourseQuery,
    course_page: CoursePage,
    expanded: Option<usize>,
    volunteers: Vec<VolunteerItem>,
    unsuccessful: Vec<String>,
    sidebar: Sidebar,
    confirm: Option<ConfirmAction>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Login,
    Elective,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sidebar {
    None,
    Info,
    Timetable,
    Unsuccessful,
    Volunteers,
}

#[derive(Clone)]
enum ConfirmAction {
    Add {
        class_id: String,
        title: String,
    },
    Delete {
        class_id: String,
        title: String,
    },
}

impl AppView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let loaded = cred::load(&paths::cred_path()).ok();
        let username = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("用户名 (学号)");
            if let Some(cred) = &loaded {
                state = state.default_value(cred.username.clone());
            }
            state
        });
        let password = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("密码").masked(true);
            if let Some(cred) = &loaded {
                state = state.default_value(cred.password.clone());
            }
            state
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("请输入关键字"));
        let status = if loaded.is_some() {
            "已填入 Res/cred.env, 点击登录"
        } else {
            "没有读到 Res/cred.env"
        };
        Self {
            username,
            password,
            search,
            status: status.into(),
            busy: false,
            captcha: None,
            captcha_path: None,
            school: None,
            session: None,
            page: Page::Login,
            kind: CourseKind::Recommend,
            query: CourseQuery {
                kind: CourseKind::Recommend,
                conflict: "2".to_string(),
                ..CourseQuery::default()
            },
            course_page: CoursePage {
                total: 0,
                page: 0,
                courses: Vec::new(),
            },
            expanded: None,
            volunteers: Vec::new(),
            unsuccessful: Vec::new(),
            sidebar: Sidebar::None,
            confirm: None,
        }
    }

    fn login(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let username = self.username.read(cx).value().to_string();
        let password = self.password.read(cx).value().to_string();
        if username.trim().is_empty() || password.is_empty() {
            self.status = "请填写学号和密码".into();
            cx.notify();
            return;
        }
        self.busy = true;
        self.status = "正在识别验证码并登录...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let school = School::new()?;
                    let session = school.login(username.trim(), &password)?;
                    let query = CourseQuery {
                        kind: CourseKind::Recommend,
                        conflict: "2".to_string(),
                        ..CourseQuery::default()
                    };
                    let courses = school.courses(&session.student, &session.token, &query)?;
                    let volunteers = school
                        .volunteers(&session.student, &session.token)
                        .unwrap_or_default();
                    Ok::<_, String>((school, session, courses, volunteers))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((school, session, courses, volunteers)) => {
                        this.status = format!("已登录 {}", session.student.batch_name).into();
                        this.school = Some(school);
                        this.session = Some(session);
                        this.kind = CourseKind::Recommend;
                        this.query = CourseQuery {
                            kind: CourseKind::Recommend,
                            conflict: "2".to_string(),
                            ..CourseQuery::default()
                        };
                        this.course_page = courses;
                        this.volunteers = volunteers;
                        this.expanded = None;
                        this.sidebar = Sidebar::None;
                        this.page = Page::Elective;
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_captcha(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = "正在刷新验证码...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let school = School::new()?;
                    school.captcha()
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(captcha) => {
                        let path = paths::captcha_cache_path();
                        if let Some(parent) = path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        match fs::write(&path, &captcha.image) {
                            Ok(()) => {
                                this.captcha_path = Some(path);
                                this.captcha = Some(captcha.text.into());
                                this.status = "验证码已刷新, 登录时会重新识别".into();
                            }
                            Err(err) => this.status = format!("保存验证码失败: {err}").into(),
                        }
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reload_courses(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.query.keyword = self.search.read(cx).value().to_string();
        self.query.kind = self.kind;
        let query = self.query.clone();
        self.busy = true;
        self.status = "正在加载课程...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let courses = school.courses(&session.student, &session.token, &query)?;
                    let volunteers = school
                        .volunteers(&session.student, &session.token)
                        .unwrap_or_default();
                    Ok::<_, String>((courses, volunteers))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((courses, volunteers)) => {
                        this.status = format!(
                            "{}  共 {} 门",
                            this.kind.label(),
                            courses.total
                        )
                        .into();
                        this.course_page = courses;
                        this.volunteers = volunteers;
                        this.expanded = None;
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn load_unsuccessful(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    school.unsuccessful(&session.student, &session.token)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Ok(items) = result {
                    this.unsuccessful = items;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let kind = self.kind;
        self.confirm = None;
        self.busy = true;
        self.status = "正在提交...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    match action {
                        ConfirmAction::Add { class_id, .. } => school.add_volunteer(
                            &session.student,
                            &session.token,
                            kind,
                            &class_id,
                            "1",
                        ),
                        ConfirmAction::Delete { class_id, .. } => {
                            school.delete_volunteer(&session.student, &session.token, &class_id)
                        }
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(message) => this.status = message.into(),
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
                this.reload_courses(cx);
            })
            .ok();
        })
        .detach();
    }

    fn logout(&mut self, cx: &mut Context<Self>) {
        if let (Some(school), Some(session)) = (self.school.clone(), self.session.clone()) {
            let _ = school.logout(&session.token);
        }
        self.school = None;
        self.session = None;
        self.course_page.courses.clear();
        self.volunteers.clear();
        self.page = Page::Login;
        self.status = "已退出".into();
        cx.notify();
    }

    fn login_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let captcha = self.captcha_path.clone();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(rgb(PAGE_BG))
            .child(
                div()
                    .w(px(420.))
                    .p_6()
                    .bg(rgb(WHITE))
                    .rounded_md()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_color(rgb(BLUE))
                            .text_xl()
                            .child("登录选课系统"),
                    )
                    .child(Input::new(&self.username))
                    .child(
                        Input::new(&self.password)
                            .content_type(InputContentType::Password)
                            .mask_toggle(),
                    )
                    .when_some(captcha, |this, path| {
                        this.child(img(path).id("captcha").w(px(140.)).h(px(48.)))
                    })
                    .when_some(self.captcha.clone(), |this, text| {
                        this.child(Label::new(format!("预览识别: {text}")))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("login")
                                    .primary()
                                    .label(if self.busy { "请稍候" } else { "登录" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.login(cx))),
                            )
                            .child(
                                Button::new("captcha")
                                    .label("刷新验证码")
                                    .disabled(self.busy)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.refresh_captcha(cx)),
                                    ),
                            ),
                    )
                    .child(Label::new(self.status.clone())),
            )
    }

    fn elective_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .bg(rgb(PAGE_BG))
            .child(self.header(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .child(self.main_panel(cx))
                    .child(self.sidebar_panel(cx)),
            )
            .when_some(self.confirm.clone(), |this, action| {
                this.child(self.confirm_bar(action, cx))
            })
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = div().flex().items_center().gap_1().flex_1();
        for kind in CourseKind::ALL {
            let active = self.kind == kind;
            let enabled = kind.enabled();
            tabs = tabs.child(
                div()
                    .id(kind.code())
                    .px_2()
                    .py_1()
                    .text_color(if enabled {
                        rgb(WHITE)
                    } else {
                        rgb(0x9bb0e0)
                    })
                    .when(active, |this| this.border_b_2().border_color(rgb(WHITE)))
                    .when(enabled, |this| {
                        this.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.kind != kind {
                                    this.kind = kind;
                                    this.query.page = 0;
                                    this.reload_courses(cx);
                                }
                            }))
                    })
                    .child(kind.label()),
            );
        }
        div()
            .h(px(60.))
            .px_4()
            .flex()
            .items_center()
            .gap_3()
            .bg(rgb(BLUE))
            .text_color(rgb(WHITE))
            .child(div().text_lg().child("选课"))
            .child(tabs)
            .child(
                div()
                    .id("logout")
                    .cursor_pointer()
                    .child("退出")
                    .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
            )
    }

    fn main_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let student = self.session.as_ref().map(|session| session.student.clone());
        let total_pages = self.course_page.total.div_ceil(10).max(1);
        let current = self.course_page.page + 1;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .bg(rgb(WHITE))
            .child(self.filter_bar(student.as_ref(), cx))
            .child(self.table_head())
            .child(
                div()
                    .id("course-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .children(self.course_rows(cx))
                    .overflow_y_scrollbar(),
            )
            .child(
                div()
                    .h(px(42.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .text_color(rgb(BLUE_ACTIVE))
                    .child(
                        div()
                            .id("prev-page")
                            .cursor_pointer()
                            .child("上一页")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.query.page > 0 {
                                    this.query.page -= 1;
                                    this.reload_courses(cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(format!("共{total_pages}页数据, 当前第{current}页.")),
                    )
                    .child(
                        div()
                            .id("next-page")
                            .cursor_pointer()
                            .child("下一页")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.query.page + 1 < total_pages {
                                    this.query.page += 1;
                                    this.reload_courses(cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .text_color(rgb(MUTED))
                    .child(self.status.clone()),
            )
    }

    fn filter_bar(&self, student: Option<&Student>, cx: &mut Context<Self>) -> impl IntoElement {
        let caption = student
            .map(|item| item.term_label.clone())
            .unwrap_or_default();
        div()
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_color(rgb(MUTED)).child(caption))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.filter_chip(
                        "conflict",
                        format!("是否冲突: {}", conflict_label(&self.query.conflict)),
                        cx,
                        |this| {
                            this.query.conflict = match this.query.conflict.as_str() {
                                "2" => "1".to_string(),
                                "1" => "0".to_string(),
                                _ => "2".to_string(),
                            };
                        },
                    ))
                    .child(self.filter_chip(
                        "nature",
                        format!("课程性质: {}", nature_label(&self.query.nature)),
                        cx,
                        |this| {
                            this.query.nature = match this.query.nature.as_str() {
                                "" => "1".to_string(),
                                "1" => "2".to_string(),
                                _ => String::new(),
                            };
                        },
                    ))
                    .child(self.filter_chip(
                        "category",
                        format!("课程类别: {}", category_label(&self.query.category)),
                        cx,
                        |this| {
                            this.query.category = next_category(&this.query.category);
                        },
                    ))
                    .child(div().w(px(220.)).child(Input::new(&self.search)))
                    .child(
                        Button::new("search")
                            .label("查询")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.query.page = 0;
                                this.reload_courses(cx);
                            })),
                    ),
            )
    }

    fn filter_chip(
        &self,
        id: &'static str,
        label: String,
        cx: &mut Context<Self>,
        change: fn(&mut Self),
    ) -> impl IntoElement {
        div()
            .id(id)
            .px_2()
            .py_1()
            .border_1()
            .border_color(rgb(LINE))
            .rounded_sm()
            .cursor_pointer()
            .text_color(rgb(TEXT))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                change(this);
                this.query.page = 0;
                this.reload_courses(cx);
            }))
    }

    fn table_head(&self) -> impl IntoElement {
        if self.kind.class_rows() {
            head_row(&[
                ("课程号", 140.),
                ("课程名称", 220.),
                ("教师", 120.),
                ("上课时间地点", 280.),
                ("课容量", 80.),
                ("学分", 60.),
            ])
        } else {
            head_row(&[
                ("课程号", 160.),
                ("课程名称", 260.),
                ("可选班级数", 100.),
                ("课程类别", 140.),
                ("课程性质", 100.),
                ("开课单位", 180.),
                ("学分", 60.),
            ])
        }
    }

    fn course_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if self.course_page.courses.is_empty() {
            rows.push(
                div()
                    .p_4()
                    .text_color(rgb(MUTED))
                    .child(if self.busy {
                        "正在加载课程..."
                    } else {
                        "没有数据"
                    })
                    .into_any_element(),
            );
            return rows;
        }
        for (index, course) in self.course_page.courses.iter().enumerate() {
            rows.push(self.course_row(index, course, cx).into_any_element());
            if self.expanded == Some(index) {
                for class in &course.classes {
                    rows.push(self.class_card(class, cx).into_any_element());
                }
            }
        }
        rows
    }

    fn course_row(
        &self,
        index: usize,
        course: &Course,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = course.selected;
        if self.kind.class_rows() {
            let class = course.classes.first();
            div()
                .id(SharedString::from(format!("class-row-{index}")))
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(rgb(LINE))
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.expanded = if this.expanded == Some(index) {
                        None
                    } else {
                        Some(index)
                    };
                    cx.notify();
                }))
                .child(cell(&course.number, 140.))
                .child(cell(&course.name, 220.))
                .child(cell(
                    class.map(|item| item.teacher.as_str()).unwrap_or(""),
                    120.,
                ))
                .child(cell(
                    class.map(|item| item.place.as_str()).unwrap_or(""),
                    280.,
                ))
                .child(cell(
                    class.map(|item| item.capacity.as_str()).unwrap_or(""),
                    80.,
                ))
                .child(cell(&course.credit, 60.))
        } else {
            div()
                .id(SharedString::from(format!("course-row-{index}")))
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(rgb(LINE))
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.expanded = if this.expanded == Some(index) {
                        None
                    } else {
                        Some(index)
                    };
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(160.))
                        .flex()
                        .flex_col()
                        .child(div().text_color(rgb(TEXT)).child(course.number.clone()))
                        .child(
                            div()
                                .text_color(rgb(BLUE_ACTIVE))
                                .child(if selected { "已选" } else { "课程详情" }),
                        ),
                )
                .child(cell(&course.name, 260.))
                .child(cell(&course.class_count, 100.))
                .child(cell(&course.category, 140.))
                .child(cell(&course.nature, 100.))
                .child(cell(&course.department, 180.))
                .child(cell(&course.credit, 60.))
        }
    }

    fn class_card(
        &self,
        class: &crate::client::TeachingClass,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let class_id = class.id.clone();
        let title = format!("{} {}", class.course_name, class.teacher);
        let chosen = class.chosen;
        div()
            .mx_4()
            .mb_2()
            .p_3()
            .bg(rgb(PAGE_BG))
            .rounded_sm()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(rgb(TEXT))
                    .child(format!(
                        "{}[{}]  {}",
                        class.course_number, class.course_index, class.teacher
                    )),
            )
            .when(class.conflict, |this| {
                this.child(
                    div()
                        .text_color(rgb(DANGER))
                        .child(format!("冲突  {}", class.conflict_desc)),
                )
            })
            .child(div().text_color(rgb(TEXT)).child(class.place.clone()))
            .child(
                div().text_color(rgb(MUTED)).child(format!(
                    "课容量: {}人    已报第一志愿: {}人    已选中: {}",
                    empty_zero(&class.capacity),
                    empty_zero(&class.first_volunteer),
                    empty_zero(&class.selected_count)
                )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(!chosen, |this| {
                        this.child(
                            Button::new(SharedString::from(format!("add-{}", class.id)))
                                .primary()
                                .label("选为第一志愿")
                                .disabled(self.busy || !class.can_operate)
                                .on_click(cx.listener({
                                    let class_id = class_id.clone();
                                    let title = title.clone();
                                    move |this, _, _, cx| {
                                        this.confirm = Some(ConfirmAction::Add {
                                            class_id: class_id.clone(),
                                            title: title.clone(),
                                        });
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(chosen, |this| {
                        this.child(
                            Button::new(SharedString::from(format!("del-{}", class.id)))
                                .label("退选")
                                .disabled(self.busy)
                                .on_click(cx.listener({
                                    let class_id = class_id.clone();
                                    let title = title.clone();
                                    move |this, _, _, cx| {
                                        this.confirm = Some(ConfirmAction::Delete {
                                            class_id: class_id.clone(),
                                            title: title.clone(),
                                        });
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
    }

    fn sidebar_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.volunteers.len();
        div()
            .w(px(if self.sidebar == Sidebar::None { 56. } else { 320. }))
            .bg(rgb(0x2f3540))
            .text_color(rgb(WHITE))
            .flex()
            .child(
                div()
                    .w(px(56.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .py_3()
                    .child(self.side_icon("info", "我的信息", Sidebar::Info, cx))
                    .child(self.side_icon("table", "我的课表", Sidebar::Timetable, cx))
                    .child(self.side_icon("fail", "落选课程", Sidebar::Unsuccessful, cx))
                    .child(
                        div()
                            .id("volunteers")
                            .mt_4()
                            .w(px(44.))
                            .py_2()
                            .bg(rgb(BLUE_ACTIVE))
                            .rounded_sm()
                            .flex()
                            .flex_col()
                            .items_center()
                            .cursor_pointer()
                            .child(count.to_string())
                            .child("已选志愿")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar = if this.sidebar == Sidebar::Volunteers {
                                    Sidebar::None
                                } else {
                                    Sidebar::Volunteers
                                };
                                cx.notify();
                            })),
                    ),
            )
            .when(self.sidebar != Sidebar::None, |this| {
                this.child(self.sidebar_body())
            })
    }

    fn side_icon(
        &self,
        id: &'static str,
        label: &'static str,
        panel: Sidebar,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.sidebar == panel;
        div()
            .id(id)
            .w(px(48.))
            .py_2()
            .rounded_sm()
            .when(active, |this| this.bg(rgb(BLUE_ACTIVE)))
            .cursor_pointer()
            .text_xs()
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sidebar = if this.sidebar == panel {
                    Sidebar::None
                } else {
                    panel
                };
                if panel == Sidebar::Unsuccessful {
                    this.load_unsuccessful(cx);
                }
                cx.notify();
            }))
    }

    fn sidebar_body(&self) -> impl IntoElement {
        let mut body = div()
            .id("sidebar-body")
            .flex_1()
            .p_3()
            .bg(rgb(WHITE))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .gap_2();
        match self.sidebar {
            Sidebar::Info => {
                if let Some(session) = &self.session {
                    let student = &session.student;
                    body = body
                        .child(div().text_lg().child(student.name.clone()))
                        .child(student.number.clone())
                        .child(student.college.clone())
                        .child(student.department.clone())
                        .child(format!("{}级", student.grade))
                        .child(student.batch_name.clone())
                        .child(student.strategy.clone())
                        .child(student.campus_name.clone())
                        .child(if student.can_select {
                            "当前可选"
                        } else {
                            "当前不可选"
                        });
                }
            }
            Sidebar::Timetable | Sidebar::Volunteers => {
                body = body.child(div().text_lg().child("已选志愿"));
                if self.volunteers.is_empty() {
                    body = body.child("暂无已选志愿");
                } else {
                    for item in &self.volunteers {
                        body = body.child(
                            div()
                                .p_2()
                                .bg(rgb(PAGE_BG))
                                .child(item.course_name.clone())
                                .child(div().text_color(rgb(MUTED)).child(item.teacher.clone()))
                                .child(div().text_color(rgb(MUTED)).child(item.place.clone()))
                                .child(item.volunteer.clone()),
                        );
                    }
                }
            }
            Sidebar::Unsuccessful => {
                body = body.child(div().text_lg().child("落选课程"));
                if self.unsuccessful.is_empty() {
                    body = body.child("无落选课程");
                } else {
                    for item in &self.unsuccessful {
                        body = body.child(item.clone());
                    }
                }
            }
            Sidebar::None => {}
        }
        body.overflow_y_scrollbar()
    }

    fn confirm_bar(&self, action: ConfirmAction, cx: &mut Context<Self>) -> impl IntoElement {
        let text = match &action {
            ConfirmAction::Add { title, .. } => format!("确认将 {title} 选为第一志愿?"),
            ConfirmAction::Delete { title, .. } => format!("确认退选 {title}?"),
        };
        div()
            .absolute()
            .bottom_4()
            .left_4()
            .right_4()
            .p_3()
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(LINE))
            .rounded_md()
            .flex()
            .items_center()
            .gap_3()
            .child(div().flex_1().child(text))
            .child(
                Button::new("confirm-ok")
                    .primary()
                    .label("确认")
                    .on_click(cx.listener(|this, _, _, cx| this.run_confirm(cx))),
            )
            .child(
                Button::new("confirm-cancel")
                    .label("取消")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })),
            )
    }
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.page {
            Page::Login => self.login_page(cx).into_any_element(),
            Page::Elective => self.elective_page(cx).into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().child(Label::new("选课助手")))
            .child(body)
    }
}

pub fn run() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1320.), px(860.)),
                cx,
            )),
            ..TitleBar::window_options()
        };
        open_window(options, cx, |window, cx| {
            cx.new(|cx| AppView::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
}

fn head_row(cols: &[(&str, f32)]) -> impl IntoElement {
    let mut row = div()
        .h(px(28.))
        .px_4()
        .flex()
        .items_center()
        .bg(rgb(HEAD_BG))
        .text_color(rgb(TEXT));
    for (label, width) in cols {
        row = row.child(cell(label, *width));
    }
    row
}

fn cell(text: &str, width: f32) -> impl IntoElement {
    div()
        .w(px(width))
        .overflow_hidden()
        .child(text.to_string())
}

fn conflict_label(value: &str) -> &'static str {
    match value {
        "1" => "冲突",
        "0" => "不冲突",
        _ => "--请选择--",
    }
}

fn nature_label(value: &str) -> &'static str {
    match value {
        "1" => "必修课",
        "2" => "选修课",
        _ => "--请选择--",
    }
}

fn category_label(value: &str) -> &'static str {
    match value {
        "1" => "公共必修课程",
        "2" => "博雅教育课程",
        "3" => "自主发展课程",
        "5" => "专业基础课程",
        "6" => "专业主干课程",
        "7" => "学科基础课程",
        "8" => "教师教育课程",
        _ => "--请选择--",
    }
}

fn next_category(value: &str) -> String {
    match value {
        "" => "1",
        "1" => "2",
        "2" => "3",
        "3" => "5",
        "5" => "6",
        "6" => "7",
        "7" => "8",
        _ => "",
    }
    .to_string()
}

fn empty_zero(value: &str) -> &str {
    if value.is_empty() { "0" } else { value }
}
