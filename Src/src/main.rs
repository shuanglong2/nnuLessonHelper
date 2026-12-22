#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui_kit::component::{
    ActiveTheme, TitleBar,
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::*;

struct AppView;

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().child(Label::new("选课助手")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(Label::new("NNU 选课助手"))
                    .child(
                        Button::new("ready")
                            .primary()
                            .label("开始")
                            .on_click(|_, _, _| {}),
                    ),
            )
    }
}

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(640.)), cx)),
            ..TitleBar::window_options()
        };

        open_window(options, cx, |_, cx| cx.new(|_| AppView)).detach_and_log_err(cx);
    });
}
