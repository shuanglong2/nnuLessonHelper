use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeSet};

const DRACULA: &str = r##"
{
  "name": "Dracula",
  "author": "Dracula Theme",
  "url": "https://draculatheme.com",
  "themes": [
    {
      "name": "Dracula",
      "mode": "dark",
      "radius": 10,
      "radius.lg": 14,
      "colors": {
        "background": "#282a36",
        "foreground": "#f8f8f2",
        "border": "#44475a",
        "window_border": "#44475a",
        "ring": "#bd93f9",
        "accent.background": "#44475a",
        "accent.foreground": "#f8f8f2",
        "muted.background": "#44475a66",
        "muted.foreground": "#6272a4",
        "panel.background": "#21222c",
        "popover.background": "#282a36",
        "popover.foreground": "#f8f8f2",
        "primary.background": "#bd93f9",
        "primary.foreground": "#282a36",
        "primary.hover.background": "#caa8fa",
        "primary.active.background": "#a679f0",
        "secondary.background": "#44475a",
        "secondary.foreground": "#f8f8f2",
        "secondary.hover.background": "#565970",
        "secondary.active.background": "#6272a4",
        "danger.background": "#ff5555",
        "danger.foreground": "#f8f8f2",
        "success.background": "#50fa7b",
        "success.foreground": "#282a36",
        "warning.background": "#ffb86c",
        "warning.foreground": "#282a36",
        "info.background": "#8be9fd",
        "info.foreground": "#282a36",
        "input.border": "#6272a4",
        "list.active.background": "#bd93f933",
        "list.active.border": "#bd93f9",
        "list.even.background": "#21222c",
        "list.hover.background": "#44475a",
        "scrollbar.background": "#282a3600",
        "scrollbar.thumb.background": "#6272a4",
        "title_bar.background": "#21222c",
        "title_bar.border": "#44475a",
        "sidebar": "#21222c",
        "sidebar.foreground": "#f8f8f2",
        "sidebar.border": "#44475a",
        "sidebar.accent": "#44475a",
        "sidebar.accent.foreground": "#f8f8f2",
        "sidebar.primary": "#bd93f9",
        "sidebar.primary.foreground": "#282a36",
        "link.foreground": "#8be9fd",
        "link.hover.foreground": "#bd93f9",
        "link.active.foreground": "#ff79c6",
        "base.red": "#ff5555",
        "base.green": "#50fa7b",
        "base.yellow": "#f1fa8c",
        "base.blue": "#8be9fd",
        "base.magenta": "#ff79c6",
        "base.cyan": "#8be9fd"
      }
    }
  ]
}
"##;

pub fn apply_dracula(cx: &mut App) {
    let set: ThemeSet = serde_json::from_str(DRACULA).expect("Dracula 主题无法解析");
    let config = set.themes.into_iter().next().expect("Dracula 主题是空的");
    Theme::update(cx, |theme| theme.apply_config(&Rc::new(config)));
}
