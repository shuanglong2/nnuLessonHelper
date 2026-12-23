use std::fs;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::component::sidebar::{
    Sidebar, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Sizable as _, TitleBar, label::Label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::theme;
use crate::analyse;
use crate::api::{
    Course, CourseKind, CoursePage, CourseQuery, School, Session, TeachingClass, VolunteerItem,
};
use crate::auth::{self, cred};
use crate::kernel;
use crate::paths;
use crate::phase::{self, SelectPhase};
use crate::rush;
use crate::store;
use crate::watch;

const BG: u32 = 0x282a36;
const LINE: u32 = 0x44475a;
const TEXT: u32 = 0xf8f8f2;
const HINT: u32 = 0x8be9fd;
const PURPLE: u32 = 0xbd93f9;
const CYAN: u32 = 0x8be9fd;
const GREEN: u32 = 0x50fa7b;
const ORANGE: u32 = 0xffb86c;
const RED: u32 = 0xff5555;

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
    kind: CourseKind,
    query: CourseQuery,
    course_page: CoursePage,
    expanded: Option<usize>,
    selected: Vec<VolunteerItem>,
    unsuccessful: Vec<String>,
    confirm: Option<ConfirmAction>,
    latency_ms: Option<u128>,
    online_users: String,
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
    Personal(PersonalPage),
    Rush(RushPage),
    Watch(WatchPage),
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
enum PersonalPage {
    Selected,
    Unsuccessful,
    Timetable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RushPage {
    Quick,
    Solve,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WatchPage {
    Quick,
    Solve,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnalysePage {
    Timetable,
    Preselect,
    Plan,
    Study,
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

    fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "输入课程名称",
            Self::Teacher => "输入老师姓名",
            Self::Time => "输入上课时间",
        }
    }
}

impl PersonalPage {
    fn label(self) -> &'static str {
        match self {
            Self::Selected => "已选",
            Self::Unsuccessful => "落选",
            Self::Timetable => "课表",
        }
    }
}

impl RushPage {
    fn label(self) -> &'static str {
        match self {
            Self::Quick => "快速",
            Self::Solve => "求解",
            Self::Queue => "列队",
        }
    }
}

impl WatchPage {
    fn label(self) -> &'static str {
        match self {
            Self::Quick => "快速",
            Self::Solve => "求解",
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索课程"));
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
            confirm: None,
            latency_ms: None,
            online_users: "--".to_string(),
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
                    let started = Instant::now();
                    let school = auth::connect()?;
                    let session = auth::login(&school, username.trim(), &password)?;
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    let online = school.online_users().unwrap_or_else(|_| "--".to_string());
                    Ok::<_, String>((
                        school,
                        session,
                        selected,
                        online,
                        started.elapsed().as_millis(),
                    ))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((school, session, selected, online, latency)) => {
                        let phase = SelectPhase::of(&session.student);
                        this.status =
                            format!("已登录 {}  {}", session.student.batch_name, phase.label())
                                .into();
                        this.school = Some(school);
                        this.session = Some(session);
                        this.selected = selected;
                        this.online_users = online;
                        this.latency_ms = Some(latency);
                        this.nav = Nav::Home;
                        this.page = Page::Shell;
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
        match nav {
            Nav::Manual(kind) => {
                self.kind = kind;
                self.query.kind = kind;
                self.query.page = 0;
                self.reload_courses(cx);
            }
            Nav::Query(_) => {
                self.kind = CourseKind::School;
                self.query.kind = CourseKind::School;
                self.query.page = 0;
                self.reload_courses(cx);
            }
            Nav::Personal(PersonalPage::Unsuccessful) => {
                self.load_unsuccessful(cx);
                cx.notify();
            }
            Nav::Personal(PersonalPage::Selected) => {
                self.reload_selected(cx);
            }
            _ => cx.notify(),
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
                    let started = Instant::now();
                    let courses = school.all_courses(&session.student, &session.token, &query)?;
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    Ok::<_, String>((courses, selected, started.elapsed().as_millis()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((courses, selected, latency)) => {
                        let keep = this.expanded.and_then(|index| {
                            this.course_page
                                .courses
                                .get(index)
                                .map(|course| course.number.clone())
                        });
                        this.status =
                            format!("{}  共 {} 门", this.kind.label(), courses.total).into();
                        this.course_page = courses;
                        this.selected = selected;
                        this.latency_ms = Some(latency);
                        this.expanded = keep
                            .and_then(|number| {
                                this.course_page
                                    .courses
                                    .iter()
                                    .position(|course| course.number == number)
                            })
                            .or_else(|| {
                                if this.course_page.courses.is_empty() {
                                    None
                                } else {
                                    Some(0)
                                }
                            });
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reload_selected(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    phase::selected(&school, &session.student, &session.token)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Ok(items) = result {
                    this.selected = items;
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
        self.unsuccessful.clear();
        self.page = Page::Login;
        self.nav = Nav::Home;
        self.status = "已退出".into();
        cx.notify();
    }

    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = "已复制到剪贴板".into();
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
            .bg(rgb(BG))
            .child(
                GroupBox::new().fill().title("登录").w(px(420.)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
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
                        .child(div().text_color(rgb(HINT)).child(self.status.clone())),
                ),
            )
    }

    fn shell(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(BG))
            .child(self.nav_sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.main_page(cx)),
            )
            .when_some(self.confirm.clone(), |this, action| {
                this.child(self.confirm_bar(action, cx))
            })
    }

    fn nav_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let student = self
            .session
            .as_ref()
            .map(|session| format!("{}  {}", session.student.name, session.student.number))
            .unwrap_or_else(|| "未登录".to_string());
        Sidebar::new("nav")
            .w(px(248.))
            .collapsible(false)
            .header(SidebarHeader::new().child("选课助手"))
            .child(
                SidebarGroup::new("导航").child(
                    SidebarMenu::new()
                        .child(self.leaf_item(
                            "home",
                            "主页",
                            IconName::LayoutDashboard,
                            self.nav == Nav::Home,
                            Nav::Home,
                            entity.clone(),
                        ))
                        .child(
                            SidebarMenuItem::new("手动")
                                .id("manual")
                                .icon(IconName::BookOpen)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Manual(_)))
                                .children(
                                    CourseKind::ALL
                                        .into_iter()
                                        .filter(|kind| *kind != CourseKind::School)
                                        .map(|kind| {
                                            self.leaf_item(
                                                kind.code(),
                                                kind.short_label(),
                                                IconName::BookOpen,
                                                self.nav == Nav::Manual(kind),
                                                Nav::Manual(kind),
                                                entity.clone(),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            SidebarMenuItem::new("查询")
                                .id("query")
                                .icon(IconName::Search)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Query(_)))
                                .children(
                                    [QueryPage::Name, QueryPage::Teacher, QueryPage::Time].map(
                                        |page| {
                                            self.leaf_item(
                                                page.label(),
                                                page.label(),
                                                IconName::Search,
                                                self.nav == Nav::Query(page),
                                                Nav::Query(page),
                                                entity.clone(),
                                            )
                                        },
                                    ),
                                ),
                        )
                        .child(
                            SidebarMenuItem::new("个人")
                                .id("personal")
                                .icon(IconName::User)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Personal(_)))
                                .children(
                                    [
                                        PersonalPage::Selected,
                                        PersonalPage::Unsuccessful,
                                        PersonalPage::Timetable,
                                    ]
                                    .map(|page| {
                                        self.leaf_item(
                                            page.label(),
                                            page.label(),
                                            IconName::CircleUser,
                                            self.nav == Nav::Personal(page),
                                            Nav::Personal(page),
                                            entity.clone(),
                                        )
                                    }),
                                ),
                        )
                        .child(
                            SidebarMenuItem::new("抢课")
                                .id("rush")
                                .icon(IconName::Play)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Rush(_)))
                                .children([RushPage::Quick, RushPage::Solve, RushPage::Queue].map(
                                    |page| {
                                        self.leaf_item(
                                            &format!("rush-{}", page.label()),
                                            page.label(),
                                            IconName::Play,
                                            self.nav == Nav::Rush(page),
                                            Nav::Rush(page),
                                            entity.clone(),
                                        )
                                    },
                                )),
                        )
                        .child(
                            SidebarMenuItem::new("监视")
                                .id("watch")
                                .icon(IconName::Eye)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Watch(_)))
                                .children(
                                    [WatchPage::Quick, WatchPage::Solve, WatchPage::Queue].map(
                                        |page| {
                                            self.leaf_item(
                                                &format!("watch-{}", page.label()),
                                                page.label(),
                                                IconName::Eye,
                                                self.nav == Nav::Watch(page),
                                                Nav::Watch(page),
                                                entity.clone(),
                                            )
                                        },
                                    ),
                                ),
                        )
                        .child(
                            SidebarMenuItem::new("分析")
                                .id("analyse")
                                .icon(IconName::ChartPie)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Analyse(_)))
                                .children(
                                    [
                                        AnalysePage::Timetable,
                                        AnalysePage::Preselect,
                                        AnalysePage::Plan,
                                        AnalysePage::Study,
                                    ]
                                    .map(|page| {
                                        self.leaf_item(
                                            page.label(),
                                            page.label(),
                                            IconName::ChartPie,
                                            self.nav == Nav::Analyse(page),
                                            Nav::Analyse(page),
                                            entity.clone(),
                                        )
                                    }),
                                ),
                        )
                        .child(self.leaf_item(
                            "settings",
                            "高级",
                            IconName::Settings,
                            self.nav == Nav::Settings,
                            Nav::Settings,
                            entity,
                        )),
                ),
            )
            .footer(
                SidebarFooter::new().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_color(rgb(HINT)).child(student))
                        .child(
                            Button::new("logout")
                                .ghost()
                                .small()
                                .label("退出登录")
                                .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
                        ),
                ),
            )
    }

    fn leaf_item(
        &self,
        id: &str,
        label: &str,
        icon: IconName,
        active: bool,
        nav: Nav,
        entity: Entity<Self>,
    ) -> SidebarMenuItem {
        SidebarMenuItem::new(label.to_string())
            .id(id.to_string())
            .icon(icon)
            .active(active)
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| this.open_nav(nav, cx));
            })
    }

    fn main_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        match self.nav {
            Nav::Home => self.home_page().into_any_element(),
            Nav::Manual(_) => self.course_board(cx, true).into_any_element(),
            Nav::Query(page) => self.query_page(page, cx).into_any_element(),
            Nav::Personal(PersonalPage::Selected) => self.selected_page(cx).into_any_element(),
            Nav::Personal(PersonalPage::Unsuccessful) => {
                self.unsuccessful_page().into_any_element()
            }
            Nav::Personal(PersonalPage::Timetable) => self
                .placeholder_page("个人", "课表", "课表接口下一阶段再接")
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
        let latency = self
            .latency_ms
            .map(|value| format!("{value} ms"))
            .unwrap_or_else(|| "--".to_string());
        let queue = "0";
        let mut page = div()
            .id("home-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_4()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(metric_card("任务列队", queue, PURPLE))
                    .child(metric_card("延迟", &latency, CYAN))
                    .child(metric_card("时间", &clock_label(), ORANGE))
                    .child(metric_card("人数", &self.online_users, GREEN)),
            );
        if let Some(session) = &self.session {
            let student = &session.student;
            let phase = SelectPhase::of(student);
            page = page.child(
                GroupBox::new().fill().title("当前轮次").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(format!("{}  {}", student.name, student.number))
                        .child(student.college.clone())
                        .child(student.department.clone())
                        .child(student.batch_name.clone())
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(Tag::primary().child(phase.label()))
                                .child(if student.can_select {
                                    Tag::success().child("可选")
                                } else {
                                    Tag::warning().child("不可选")
                                }),
                        )
                        .child(div().text_color(rgb(HINT)).child(phase.hint()))
                        .child(format!(
                            "{}  {}",
                            phase.selected_label(),
                            self.selected.len()
                        )),
                ),
            );
        }
        page.child(
            GroupBox::new().outline().title("后台").child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_color(rgb(HINT))
                    .child(kernel::note())
                    .child(rush::note())
                    .child(watch::note())
                    .child(store::note()),
            ),
        )
        .child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn query_page(&self, page: QueryPage, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .text_color(rgb(HINT))
                    .child(page.placeholder()),
            )
            .child(self.course_board(cx, false))
    }

    fn selected_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("selected-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll();
        if self.selected.is_empty() {
            list = list.child(empty_card("暂无已选课程"));
        } else {
            for item in &self.selected {
                let class_id = item.teaching_class_id.clone();
                list = list.child(
                    GroupBox::new()
                        .fill()
                        .title(item.course_name.clone())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().text_color(rgb(HINT)).child(item.teacher.clone()))
                                .child(item.place.clone())
                                .when(!item.volunteer.is_empty(), |this| {
                                    this.child(Tag::info().child(item.volunteer.clone()))
                                })
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "copy-{}",
                                                item.teaching_class_id
                                            )))
                                            .ghost()
                                            .small()
                                            .label("复制编号")
                                            .on_click(cx.listener({
                                                let class_id = class_id.clone();
                                                move |this, _, _, cx| {
                                                    this.copy_text(class_id.clone(), cx)
                                                }
                                            })),
                                        )
                                        .when(!class_id.is_empty(), |this| {
                                            this.child(
                                                Button::new(SharedString::from(format!(
                                                    "drop-{}",
                                                    class_id
                                                )))
                                                .label(self.phase().drop_label())
                                                .disabled(self.busy)
                                                .on_click(cx.listener({
                                                    let class_id = class_id.clone();
                                                    let title = item.course_name.clone();
                                                    move |this, _, _, cx| {
                                                        this.confirm =
                                                            Some(ConfirmAction::Delete {
                                                                class_id: class_id.clone(),
                                                                title: title.clone(),
                                                            });
                                                        cx.notify();
                                                    }
                                                })),
                                            )
                                        }),
                                ),
                        ),
                );
            }
        }
        list
    }

    fn unsuccessful_page(&self) -> impl IntoElement {
        let mut list = div()
            .id("unsuccessful-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll();
        if self.unsuccessful.is_empty() {
            list = list.child(empty_card("无落选课程"));
        } else {
            for item in &self.unsuccessful {
                list = list.child(GroupBox::new().outline().child(item.clone()));
            }
        }
        list
    }

    fn settings_page(&self) -> impl IntoElement {
        div()
            .id("settings-page")
            .flex()
            .flex_col()
            .flex_1()
            .p_5()
            .gap_3()
            .child(
                GroupBox::new().fill().title("高级").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child("GUI 负责管理和手动操作, Daemon 负责后台任务")
                        .child(format!("凭据: {}", paths::cred_path().display()))
                        .child(format!("数据库: {}", store::db_path().display()))
                        .child(store::note())
                        .child(kernel::note())
                        .child("Daemon 启停下一阶段再接"),
                ),
            )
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
            .p_5()
            .child(
                GroupBox::new()
                    .fill()
                    .title(format!("{group}  {title}"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(note)
                            .child(div().text_color(rgb(HINT)).child("这一页先留着占位")),
                    ),
            )
    }

    fn course_board(&self, cx: &mut Context<Self>, operable: bool) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.filter_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("course-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .px_4()
                            .gap_3()
                            .border_r_1()
                            .border_color(rgb(LINE))
                            .overflow_y_scroll()
                            .children(self.course_cards(cx)),
                    )
                    .child(
                        div()
                            .id("class-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .px_4()
                            .gap_3()
                            .overflow_y_scroll()
                            .child(self.class_panel(cx, operable)),
                    ),
            )
            .child(
                div()
                    .px_5()
                    .py_3()
                    .child(div().text_color(rgb(HINT)).child(self.status.clone())),
            )
    }

    fn filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_5()
            .py_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(self.filter_chip(
                "conflict",
                format!("冲突 {}", conflict_label(&self.query.conflict)),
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
                format!("性质 {}", nature_label(&self.query.nature)),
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
                format!("类别 {}", category_label(&self.query.category)),
                cx,
                |this| {
                    this.query.category = next_category(&this.query.category);
                },
            ))
            .child(div().w(px(240.)).child(Input::new(&self.search)))
            .child(
                Button::new("search")
                    .primary()
                    .label("筛选")
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.query.page = 0;
                        this.reload_courses(cx);
                    })),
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
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(LINE))
            .text_color(rgb(TEXT))
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                change(this);
                this.query.page = 0;
                this.reload_courses(cx);
            }))
    }

    fn course_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if self.course_page.courses.is_empty() {
            rows.push(
                empty_card(if self.busy {
                    "正在加载课程..."
                } else {
                    "没有数据"
                })
                .into_any_element(),
            );
            return rows;
        }
        for (index, course) in self.course_page.courses.iter().enumerate() {
            rows.push(self.course_card(index, course, cx).into_any_element());
        }
        rows
    }

    fn course_card(
        &self,
        index: usize,
        course: &Course,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.expanded == Some(index);
        div()
            .id(SharedString::from(format!("course-{index}")))
            .cursor_pointer()
            .rounded_lg()
            .when(active, |this| this.border_2().border_color(rgb(PURPLE)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.expanded = Some(index);
                cx.notify();
            }))
            .child(
                GroupBox::new().fill().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_color(rgb(TEXT))
                                .child(format!("[{}] {}", course.number, course.name)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .when(!course.category.is_empty(), |this| {
                                    this.child(Tag::info().outline().child(course.category.clone()))
                                })
                                .when(!course.nature.is_empty(), |this| {
                                    this.child(
                                        Tag::warning().outline().child(course.nature.clone()),
                                    )
                                })
                                .when(!course.department.is_empty(), |this| {
                                    this.child(Tag::secondary().child(course.department.clone()))
                                })
                                .when(!course.credit.is_empty(), |this| {
                                    this.child(
                                        Tag::secondary()
                                            .outline()
                                            .child(format!("学分 {}", course.credit)),
                                    )
                                })
                                .when(!course.class_count.is_empty(), |this| {
                                    this.child(
                                        Tag::secondary()
                                            .outline()
                                            .child(format!("班级 {}", course.class_count)),
                                    )
                                })
                                .when(course.selected, |this| {
                                    this.child(Tag::success().child("已选"))
                                }),
                        ),
                ),
            )
    }

    fn class_panel(&self, cx: &mut Context<Self>, operable: bool) -> impl IntoElement {
        let Some(index) = self.expanded else {
            return empty_card("请选择左侧课程").into_any_element();
        };
        let Some(course) = self.course_page.courses.get(index) else {
            return empty_card("请选择左侧课程").into_any_element();
        };
        let mut panel = div().flex().flex_col().gap_3().child(
            GroupBox::new().fill().title(course.name.clone()).child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(Tag::secondary().child(course.number.clone()))
                            .when(!course.department.is_empty(), |this| {
                                this.child(Tag::info().child(course.department.clone()))
                            })
                            .child(
                                Tag::warning()
                                    .outline()
                                    .child(format!("学分 {}", course.credit)),
                            ),
                    )
                    .when(
                        !course.category.is_empty() || !course.nature.is_empty(),
                        |this| {
                            this.child(
                                div()
                                    .text_color(rgb(TEXT))
                                    .child(format!("{}  {}", course.category, course.nature)),
                            )
                        },
                    )
                    .child(
                        div()
                            .text_color(rgb(HINT))
                            .child(format!("共 {} 个教学班", course.classes.len())),
                    ),
            ),
        );
        if course.classes.is_empty() {
            panel = panel.child(empty_card("这门课没有教学班"));
        } else {
            for class in &course.classes {
                panel = panel.child(self.class_card(class, cx, operable));
            }
        }
        panel.into_any_element()
    }

    fn class_card(
        &self,
        class: &TeachingClass,
        cx: &mut Context<Self>,
        operable: bool,
    ) -> impl IntoElement {
        let class_id = class.id.clone();
        let title = format!("{} {}", class.course_name, class.teacher);
        let chosen = class.chosen;
        let phase = self.phase();
        GroupBox::new()
            .outline()
            .title(format!("{}  {}", class.teacher, class.course_index))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_color(rgb(TEXT)).child(class.place.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Tag::secondary()
                                    .child(format!("课容量 {}", empty_zero(&class.capacity))),
                            )
                            .child(
                                Tag::info().outline().child(format!(
                                    "第一志愿 {}",
                                    empty_zero(&class.first_volunteer)
                                )),
                            )
                            .child(
                                Tag::success()
                                    .outline()
                                    .child(format!("已选中 {}", empty_zero(&class.selected_count))),
                            )
                            .when(chosen, |this| this.child(Tag::primary().child("已选")))
                            .when(!class.volunteer.is_empty(), |this| {
                                this.child(
                                    Tag::warning().child(format!("志愿 {}", class.volunteer)),
                                )
                            }),
                    )
                    .when(!class.credit.is_empty(), |this| {
                        this.child(
                            div()
                                .text_color(rgb(HINT))
                                .child(format!("学分 {}", class.credit)),
                        )
                    })
                    .child(
                        div()
                            .text_color(rgb(HINT))
                            .child(format!("教学班编号 {}", class.id)),
                    )
                    .when(class.conflict, |this| {
                        this.child(conflict_list(&class.conflict_desc))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new(SharedString::from(format!("copy-{}", class.id)))
                                    .ghost()
                                    .small()
                                    .label("复制编号")
                                    .on_click(cx.listener({
                                        let class_id = class_id.clone();
                                        move |this, _, _, cx| this.copy_text(class_id.clone(), cx)
                                    })),
                            )
                            .when(operable && !chosen, |this| {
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
                            .when(operable && chosen, |this| {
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
                    ),
            )
    }

    fn confirm_bar(&self, action: ConfirmAction, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.phase();
        let text = match &action {
            ConfirmAction::Add { title, .. } => format!("确认{} {title}?", phase.choose_label()),
            ConfirmAction::Delete { title, .. } => format!("确认{} {title}?", phase.drop_label()),
        };
        div().absolute().bottom_4().left_4().right_4().child(
            GroupBox::new().fill().child(
                div()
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
                    ),
            ),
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
            .child(TitleBar::new())
            .child(body)
    }
}

pub fn run() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        theme::apply_dracula(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1480.), px(900.)), cx)),
            ..TitleBar::window_options()
        };
        open_window(options, cx, |window, cx| {
            cx.new(|cx| AppView::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
}

fn metric_card(label: &'static str, value: &str, color: u32) -> impl IntoElement {
    GroupBox::new().fill().w(px(180.)).child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(rgb(HINT)).child(label))
            .child(
                div()
                    .text_xl()
                    .text_color(rgb(color))
                    .child(value.to_string()),
            ),
    )
}

fn conflict_list(desc: &str) -> impl IntoElement {
    let items = conflict_items(desc);
    let mut list = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_color(rgb(RED)).child("冲突"));
    for item in items {
        list = list.child(
            div()
                .pl_3()
                .text_color(rgb(RED))
                .child(format!("•  {item}")),
        );
    }
    list
}

fn conflict_items(desc: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = desc;
    while let Some(start) = rest.find('[') {
        rest = &rest[start..];
        let Some((name, after_name)) = take_bracket(rest) else {
            break;
        };
        let Some((index, after_index)) = take_bracket(after_name) else {
            rest = after_name;
            continue;
        };
        let after_index = after_index.trim_start();
        let after_label = after_index
            .strip_prefix("上课时间")
            .unwrap_or(after_index)
            .trim_start();
        if let Some((time, after_time)) = take_bracket(after_label) {
            items.push(format!("{name}  {index}  {time}"));
            rest = after_time;
        } else {
            items.push(format!("{name}  {index}"));
            rest = after_index;
        }
    }
    if items.is_empty() {
        let text = desc.trim().trim_end_matches("冲突").trim();
        if !text.is_empty() {
            items.push(text.to_string());
        }
    }
    items
}

fn take_bracket(input: &str) -> Option<(&str, &str)> {
    let input = input.strip_prefix('[')?;
    let end = input.find(']')?;
    Some((&input[..end], &input[end + 1..]))
}

fn empty_card(text: &'static str) -> impl IntoElement {
    GroupBox::new()
        .outline()
        .child(div().text_color(rgb(HINT)).child(text))
}

fn clock_label() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() + 8 * 3600)
        .unwrap_or(0);
    let hours = (secs / 3600) % 24;
    let minutes = (secs / 60) % 60;
    let seconds = secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

fn conflict_label(value: &str) -> &'static str {
    match value {
        "1" => "冲突",
        "0" => "不冲突",
        _ => "全部",
    }
}

fn nature_label(value: &str) -> &'static str {
    match value {
        "1" => "必修课",
        "2" => "选修课",
        _ => "全部",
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
        _ => "全部",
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
