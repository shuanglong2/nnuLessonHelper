use std::fs;

use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::component::{
    ActiveTheme, Disableable, TitleBar,
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::analyse;
use crate::api::{
    Course, CourseKind, CoursePage, CourseQuery, School, Session, Student, TeachingClass,
    VolunteerItem,
};
use crate::auth::{self, cred};
use crate::kernel;
use crate::paths;
use crate::phase::{self, SelectPhase};
use crate::rush;
use crate::store;
use crate::watch;

const BLUE: u32 = 0x2655c8;
const BLUE_ACTIVE: u32 = 0x047adc;
const HEAD_BG: u32 = 0xe6f0fc;
const PAGE_BG: u32 = 0xeef3fa;
const TEXT: u32 = 0x3f4752;
const LINE: u32 = 0xe6eaf0;
const WHITE: u32 = 0xffffff;
const MUTED: u32 = 0x8a93a0;
const DANGER: u32 = 0xcc0000;
const TREE_BG: u32 = 0x243044;
const TREE_ACTIVE: u32 = 0x1d4f9a;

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
    nav: Nav,
    open_manual: bool,
    open_query: bool,
    open_rush: bool,
    open_watch: bool,
    open_analyse: bool,
    kind: CourseKind,
    query: CourseQuery,
    course_page: CoursePage,
    expanded: Option<usize>,
    selected: Vec<VolunteerItem>,
    unsuccessful: Vec<String>,
    sidebar: Sidebar,
    confirm: Option<ConfirmAction>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Login,
    Shell,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nav {
    Home,
    Manual(CourseKind),
    Query(QueryPage),
    Timetable,
    Rush(TaskPage),
    Watch(TaskPage),
    Analyse(AnalysePage),
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueryPage {
    Name,
    Teacher,
    Time,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskPage {
    Add,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnalysePage {
    Timetable,
    Preselect,
    Plan,
    Study,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sidebar {
    None,
    Info,
    Unsuccessful,
    Selected,
}

#[derive(Clone)]
enum ConfirmAction {
    Add { class_id: String, title: String },
    Delete { class_id: String, title: String },
}

impl QueryPage {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "名称查询",
            Self::Teacher => "老师查询",
            Self::Time => "时间查询",
        }
    }
}

impl TaskPage {
    fn label(self) -> &'static str {
        match self {
            Self::Add => "添加",
            Self::Queue => "列队",
        }
    }
}

impl AnalysePage {
    fn label(self) -> &'static str {
        match self {
            Self::Timetable => "课表分析",
            Self::Preselect => "预选分析",
            Self::Plan => "方案分析",
            Self::Study => "学业分析",
        }
    }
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
            nav: Nav::Home,
            open_manual: false,
            open_query: false,
            open_rush: false,
            open_watch: false,
            open_analyse: false,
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
            selected: Vec::new(),
            unsuccessful: Vec::new(),
            sidebar: Sidebar::None,
            confirm: None,
        }
    }

    fn phase(&self) -> SelectPhase {
        self.session
            .as_ref()
            .map(|session| SelectPhase::of(&session.student))
            .unwrap_or(SelectPhase::Preselect)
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
                    let school = auth::connect()?;
                    let session = auth::login(&school, username.trim(), &password)?;
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    Ok::<_, String>((school, session, selected))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((school, session, selected)) => {
                        let phase = SelectPhase::of(&session.student);
                        this.status =
                            format!("已登录 {}  {}", session.student.batch_name, phase.label())
                                .into();
                        this.school = Some(school);
                        this.session = Some(session);
                        this.selected = selected;
                        this.nav = Nav::Home;
                        this.page = Page::Shell;
                        this.sidebar = Sidebar::None;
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
                    let school = auth::connect()?;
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

    fn open_nav(&mut self, nav: Nav, cx: &mut Context<Self>) {
        self.nav = nav;
        self.confirm = None;
        if let Nav::Manual(kind) = nav {
            self.kind = kind;
            self.query.kind = kind;
            self.query.page = 0;
            self.reload_courses(cx);
        } else {
            cx.notify();
        }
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
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    Ok::<_, String>((courses, selected))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((courses, selected)) => {
                        this.status =
                            format!("{}  共 {} 门", this.kind.label(), courses.total).into();
                        this.course_page = courses;
                        this.selected = selected;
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
                .background_spawn(
                    async move { school.unsuccessful(&session.student, &session.token) },
                )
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
                        ConfirmAction::Add { class_id, .. } => phase::choose(
                            &school,
                            &session.student,
                            &session.token,
                            kind,
                            &class_id,
                            "1",
                        ),
                        ConfirmAction::Delete { class_id, .. } => {
                            phase::drop_course(&school, &session.student, &session.token, &class_id)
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
        self.selected.clear();
        self.page = Page::Login;
        self.nav = Nav::Home;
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
                    .child(div().text_color(rgb(BLUE)).text_xl().child("登录选课系统"))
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

    fn shell(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(self.nav_tree(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.top_bar(cx))
                    .child(self.main_page(cx)),
            )
            .when_some(self.confirm.clone(), |this, action| {
                this.child(self.confirm_bar(action, cx))
            })
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let student = self.session.as_ref().map(|session| session.student.clone());
        let title = student
            .as_ref()
            .map(|item| format!("{}  {}", item.name, item.batch_name))
            .unwrap_or_else(|| "选课助手".to_string());
        div()
            .h(px(48.))
            .px_4()
            .flex()
            .items_center()
            .gap_3()
            .bg(rgb(BLUE))
            .text_color(rgb(WHITE))
            .child(div().flex_1().child(title))
            .child(div().child(self.phase().label()))
            .child(
                div()
                    .id("logout")
                    .cursor_pointer()
                    .child("退出")
                    .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
            )
    }

    fn nav_tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tree = div()
            .id("nav-tree")
            .w(px(196.))
            .h_full()
            .bg(rgb(TREE_BG))
            .text_color(rgb(WHITE))
            .flex()
            .flex_col()
            .py_2()
            .overflow_y_scroll();
        tree = tree.child(self.nav_item(
            "home",
            "主页",
            0,
            self.nav == Nav::Home,
            true,
            cx,
            |this, cx| {
                this.open_nav(Nav::Home, cx);
            },
        ));
        tree = tree.child(self.nav_item(
            "manual",
            "手动",
            0,
            matches!(self.nav, Nav::Manual(_)),
            true,
            cx,
            |this, cx| {
                this.open_manual = true;
                this.open_nav(Nav::Manual(CourseKind::Recommend), cx);
            },
        ));
        if self.open_manual {
            for kind in CourseKind::ALL {
                if kind == CourseKind::School {
                    continue;
                }
                let enabled = kind.enabled();
                tree = tree.child(self.nav_item(
                    kind.code(),
                    kind.short_label(),
                    1,
                    self.nav == Nav::Manual(kind),
                    enabled,
                    cx,
                    move |this, cx| {
                        if kind.enabled() {
                            this.open_nav(Nav::Manual(kind), cx);
                        }
                    },
                ));
            }
        }
        tree = tree.child(self.nav_item(
            "query",
            "查询",
            0,
            matches!(self.nav, Nav::Query(_)),
            true,
            cx,
            |this, cx| {
                this.open_query = true;
                this.open_nav(Nav::Query(QueryPage::Name), cx);
            },
        ));
        if self.open_query {
            for page in [QueryPage::Name, QueryPage::Teacher, QueryPage::Time] {
                tree = tree.child(self.nav_item(
                    page.label(),
                    page.label(),
                    1,
                    self.nav == Nav::Query(page),
                    true,
                    cx,
                    move |this, cx| this.open_nav(Nav::Query(page), cx),
                ));
            }
        }
        tree = tree.child(self.nav_item(
            "timetable",
            "课表",
            0,
            self.nav == Nav::Timetable,
            true,
            cx,
            |this, cx| this.open_nav(Nav::Timetable, cx),
        ));
        tree = tree.child(self.nav_item(
            "rush",
            "抢课",
            0,
            matches!(self.nav, Nav::Rush(_)),
            true,
            cx,
            |this, cx| {
                this.open_rush = true;
                this.open_nav(Nav::Rush(TaskPage::Add), cx);
            },
        ));
        if self.open_rush {
            for page in [TaskPage::Add, TaskPage::Queue] {
                tree = tree.child(self.nav_item(
                    &format!("rush-{}", page.label()),
                    page.label(),
                    1,
                    self.nav == Nav::Rush(page),
                    true,
                    cx,
                    move |this, cx| this.open_nav(Nav::Rush(page), cx),
                ));
            }
        }
        tree = tree.child(self.nav_item(
            "watch",
            "监视",
            0,
            matches!(self.nav, Nav::Watch(_)),
            true,
            cx,
            |this, cx| {
                this.open_watch = true;
                this.open_nav(Nav::Watch(TaskPage::Add), cx);
            },
        ));
        if self.open_watch {
            for page in [TaskPage::Add, TaskPage::Queue] {
                tree = tree.child(self.nav_item(
                    &format!("watch-{}", page.label()),
                    page.label(),
                    1,
                    self.nav == Nav::Watch(page),
                    true,
                    cx,
                    move |this, cx| this.open_nav(Nav::Watch(page), cx),
                ));
            }
        }
        tree = tree.child(self.nav_item(
            "analyse",
            "分析",
            0,
            matches!(self.nav, Nav::Analyse(_)),
            true,
            cx,
            |this, cx| {
                this.open_analyse = true;
                this.open_nav(Nav::Analyse(AnalysePage::Timetable), cx);
            },
        ));
        if self.open_analyse {
            for page in [
                AnalysePage::Timetable,
                AnalysePage::Preselect,
                AnalysePage::Plan,
                AnalysePage::Study,
            ] {
                tree = tree.child(self.nav_item(
                    page.label(),
                    page.label(),
                    1,
                    self.nav == Nav::Analyse(page),
                    true,
                    cx,
                    move |this, cx| this.open_nav(Nav::Analyse(page), cx),
                ));
            }
        }
        tree.child(self.nav_item(
            "settings",
            "高级",
            0,
            self.nav == Nav::Settings,
            true,
            cx,
            |this, cx| this.open_nav(Nav::Settings, cx),
        ))
    }

    fn nav_item(
        &self,
        id: &str,
        label: &str,
        depth: u8,
        active: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(id.to_string()))
            .pl(px(12. + f32::from(depth) * 16.))
            .pr_2()
            .py_1()
            .text_color(if enabled { rgb(WHITE) } else { rgb(0x8ea0c4) })
            .when(active, |this| this.bg(rgb(TREE_ACTIVE)))
            .when(enabled, |this| {
                this.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| click(this, cx)))
            })
            .child(label.to_string())
    }

    fn main_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        match self.nav {
            Nav::Home => self.home_page().into_any_element(),
            Nav::Manual(_) => self.manual_page(cx).into_any_element(),
            Nav::Query(page) => self
                .placeholder_page("查询", page.label(), analyse::note())
                .into_any_element(),
            Nav::Timetable => self
                .placeholder_page("课表", "课表", analyse::note())
                .into_any_element(),
            Nav::Rush(page) => self
                .placeholder_page("抢课", page.label(), rush::note())
                .into_any_element(),
            Nav::Watch(page) => self
                .placeholder_page("监视", page.label(), watch::note())
                .into_any_element(),
            Nav::Analyse(page) => self
                .placeholder_page("分析", page.label(), analyse::note())
                .into_any_element(),
            Nav::Settings => self.settings_page().into_any_element(),
        }
    }

    fn home_page(&self) -> impl IntoElement {
        let mut body = div()
            .id("home-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_6()
            .gap_3()
            .bg(rgb(PAGE_BG))
            .overflow_y_scroll()
            .child(div().text_xl().text_color(rgb(BLUE)).child("情况概览"));
        if let Some(session) = &self.session {
            let student = &session.student;
            let phase = SelectPhase::of(student);
            body = body
                .child(format!("{}  {}", student.name, student.number))
                .child(student.college.clone())
                .child(student.department.clone())
                .child(student.batch_name.clone())
                .child(format!("当前阶段: {}", phase.label()))
                .child(phase.hint())
                .child(if student.can_select {
                    "当前可选"
                } else {
                    "当前不可选"
                })
                .child(format!(
                    "{}: {}",
                    phase.selected_label(),
                    self.selected.len()
                ))
                .child(format!("Kernel: {}", kernel::note()))
                .child(format!("Rush: {}", rush::note()))
                .child(format!("Watch: {}", watch::note()))
                .child(format!("Store: {}", store::note()));
        }
        body.child(div().text_color(rgb(MUTED)).child(self.status.clone()))
    }

    fn settings_page(&self) -> impl IntoElement {
        div()
            .id("settings-page")
            .flex()
            .flex_col()
            .flex_1()
            .p_6()
            .gap_3()
            .bg(rgb(PAGE_BG))
            .child(div().text_xl().text_color(rgb(BLUE)).child("高级"))
            .child("GUI 负责管理和手动操作, Daemon 负责后台任务")
            .child(format!("凭据: {}", paths::cred_path().display()))
            .child(format!("数据库: {}", store::db_path().display()))
            .child(store::note())
            .child(kernel::note())
            .child("Daemon 启停下一阶段再接")
    }

    fn placeholder_page(
        &self,
        group: &'static str,
        title: &'static str,
        note: &'static str,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("placeholder-{group}-{title}")))
            .flex()
            .flex_col()
            .flex_1()
            .p_6()
            .gap_3()
            .bg(rgb(PAGE_BG))
            .child(
                div()
                    .text_xl()
                    .text_color(rgb(BLUE))
                    .child(format!("{group}  {title}")),
            )
            .child(note)
            .child("这一页先留着占位, 日后再做")
    }

    fn manual_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(rgb(PAGE_BG))
            .child(
                div()
                    .px_4()
                    .py_2()
                    .bg(rgb(WHITE))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "{}  {}  {}",
                        self.kind.label(),
                        self.phase().label(),
                        self.phase().hint()
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.main_panel(cx))
                    .child(self.sidebar_panel(cx)),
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
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(WHITE))
            .child(self.filter_bar(student.as_ref(), cx))
            .child(self.table_head())
            .child(
                div()
                    .id("course-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.course_rows(cx)),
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
                        .child(div().text_color(rgb(BLUE_ACTIVE)).child(if selected {
                            "已选"
                        } else {
                            "课程详情"
                        })),
                )
                .child(cell(&course.name, 260.))
                .child(cell(&course.class_count, 100.))
                .child(cell(&course.category, 140.))
                .child(cell(&course.nature, 100.))
                .child(cell(&course.department, 180.))
                .child(cell(&course.credit, 60.))
        }
    }

    fn class_card(&self, class: &TeachingClass, cx: &mut Context<Self>) -> impl IntoElement {
        let class_id = class.id.clone();
        let title = format!("{} {}", class.course_name, class.teacher);
        let chosen = class.chosen;
        let phase = self.phase();
        div()
            .mx_4()
            .mb_2()
            .p_3()
            .bg(rgb(PAGE_BG))
            .rounded_sm()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(rgb(TEXT)).child(format!(
                "{}[{}]  {}",
                class.course_number, class.course_index, class.teacher
            )))
            .when(class.conflict, |this| {
                this.child(
                    div()
                        .text_color(rgb(DANGER))
                        .child(format!("冲突  {}", class.conflict_desc)),
                )
            })
            .child(div().text_color(rgb(TEXT)).child(class.place.clone()))
            .child(div().text_color(rgb(MUTED)).child(format!(
                "课容量: {}人    已报第一志愿: {}人    已选中: {}",
                empty_zero(&class.capacity),
                empty_zero(&class.first_volunteer),
                empty_zero(&class.selected_count)
            )))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(!chosen, |this| {
                        this.child(
                            Button::new(SharedString::from(format!("add-{}", class.id)))
                                .primary()
                                .label(phase.choose_label())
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
                                .label(phase.drop_label())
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
        let count = self.selected.len();
        let selected_label = self.phase().selected_label();
        div()
            .w(px(if self.sidebar == Sidebar::None {
                72.
            } else {
                336.
            }))
            .bg(rgb(0x2f3540))
            .text_color(rgb(WHITE))
            .flex()
            .child(
                div()
                    .w(px(72.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .py_3()
                    .child(self.side_icon("info", "信息", Sidebar::Info, cx))
                    .child(self.side_icon("fail", "落选", Sidebar::Unsuccessful, cx))
                    .child(
                        div()
                            .id("selected")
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
                            .child(selected_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar = if this.sidebar == Sidebar::Selected {
                                    Sidebar::None
                                } else {
                                    Sidebar::Selected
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
            .w(px(64.))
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
                        .child(SelectPhase::of(student).label())
                        .child(if student.can_select {
                            "当前可选"
                        } else {
                            "当前不可选"
                        });
                }
            }
            Sidebar::Selected => {
                body = body.child(div().text_lg().child(self.phase().selected_label()));
                if self.selected.is_empty() {
                    body = body.child(format!("暂无{}", self.phase().selected_label()));
                } else {
                    for item in &self.selected {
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
        body.min_h_0().overflow_y_scroll()
    }

    fn confirm_bar(&self, action: ConfirmAction, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.phase();
        let text = match &action {
            ConfirmAction::Add { title, .. } => {
                format!("确认{} {title}?", phase.choose_label())
            }
            ConfirmAction::Delete { title, .. } => {
                format!("确认{} {title}?", phase.drop_label())
            }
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
            Page::Shell => self.shell(cx).into_any_element(),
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
            window_bounds: Some(WindowBounds::centered(None, size(px(1320.), px(860.)), cx)),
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
    div().w(px(width)).overflow_hidden().child(text.to_string())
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
