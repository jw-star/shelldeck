//! Application start-up.

use gpui_kit::{
    App, Bounds, KeyBinding, Menu, MenuItem, OsAction, WindowBounds, WindowOptions, actions,
    component::{TitleBar, input, set_locale},
    prelude::*,
    px, size,
};

use crate::{
    assets::AppAssets,
    files, preferences, shortcuts,
    ssh::{AuthMethod, Target, hostkeys::HostKeyStore},
    settings::SettingsStore,
    store::Store,
    term, themes, updates,
    ui::{
        self, connections::NewConnection,
        session::parse_address,
        workspace::{
            CloseTab, FindInTerminal, NextTab, PreviousTab, Quit, ShowConnections, ToggleBar, ToggleFiles,
            ToggleFullScreen, ToggleHistory, ToggleVitals, OpenSettings, Workspace,
        },
    },
};

actions!(shelldeck, [HideApp]);

const USAGE: &str = "usage: shelldeck [[user@]host[:port] [-i private_key]]";

/// `Ok(None)` when started without arguments.
fn parse_arguments(mut arguments: impl Iterator<Item = String>) -> Result<Option<Target>, ()> {
    let Some(address) = arguments.next() else {
        return Ok(None);
    };
    let mut target = parse_address(&address).ok_or(())?;
    match (arguments.next().as_deref(), arguments.next()) {
        (None, _) => {}
        (Some("-i"), Some(path)) => target.auth = AuthMethod::KeyFile(path.into()),
        _ => return Err(()),
    }
    Ok(Some(target))
}

pub fn run() {
    let Ok(target) = parse_arguments(std::env::args().skip(1)) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    gpui_kit::application().with_assets(AppAssets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        // For what the library writes itself, such as "replace".
        set_locale("zh-CN");
        term::view::init(cx);
        ui::init(cx);
        let settings = SettingsStore::new(files::data_dir().join("settings.json"));
        preferences::init(settings.clone(), cx);
        themes::init(settings, cx);
        updates::init(cx);
        cx.bind_keys([
            KeyBinding::new(shortcuts::QUIT.keys(), Quit, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-h", HideApp, None),
        ]);
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.set_menus(menus());
        // Closing the main window quits. This is for when it goes another way.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let hosts = HostKeyStore::new(files::data_dir().join("known_hosts"));
        let store = Store::new(files::data_dir().join("connections.json"));
        let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(640.), px(420.))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Workspace::new(store, hosts, target, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new("ShellDeck").items([
            MenuItem::action("设置…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("隐藏 ShellDeck", HideApp),
            MenuItem::separator(),
            MenuItem::action("退出 ShellDeck", Quit),
        ]),
        Menu::new("连接").items([
            MenuItem::action("新建连接…", NewConnection),
            MenuItem::action("连接管理器", ShowConnections),
            MenuItem::separator(),
            MenuItem::action("关闭标签页", CloseTab),
        ]),
        Menu::new("编辑").items([
            MenuItem::os_action("拷贝", input::Copy, OsAction::Copy),
            MenuItem::os_action("粘贴", input::Paste, OsAction::Paste),
            MenuItem::os_action("全选", input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("在终端里查找", FindInTerminal),
        ]),
        Menu::new("显示").items([
            MenuItem::action("显示或隐藏监控栏", ToggleVitals),
            MenuItem::action("显示或隐藏文件区", ToggleFiles),
            MenuItem::action("显示或隐藏底栏", ToggleBar),
            MenuItem::action("历史命令", ToggleHistory),
            MenuItem::action("终端全屏", ToggleFullScreen),
            MenuItem::separator(),
            MenuItem::action("上一个标签页", PreviousTab),
            MenuItem::action("下一个标签页", NextTab),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Option<Target>, ()> {
        parse_arguments(arguments.iter().map(|text| text.to_string()))
    }

    #[test]
    fn arguments_are_optional_but_must_be_valid() {
        assert!(matches!(parse(&[]), Ok(None)));
        let target = parse(&["me@host", "-i", "/key"]).unwrap().unwrap();
        assert_eq!(target.auth, AuthMethod::KeyFile("/key".into()));
        assert!(parse(&["me@"]).is_err());
        assert!(parse(&["me@host", "-i"]).is_err());
        assert!(parse(&["me@host", "what"]).is_err());
    }
}
