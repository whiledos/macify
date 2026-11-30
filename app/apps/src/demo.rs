//! `macify-apps --demo gallery|prototype`: the UI engine's screens on their own, without the shell, to check them
//! on a real screen (IME, screen readers, scales, moving between monitors).

use macify_core::settings::Settings;
use macify_ui::{App, Hooks, Lang, Size, Spec, Theme, Ui, demo, render::Driver};

pub fn run(which: &str) -> Result<(), String> {
    let (app, size): (Box<dyn App>, Size) = match which {
        "gallery" => (Box::new(demo::Gallery::new()), Size::new(760.0, 800.0)),
        "prototype" => (Box::new(demo::Prototype::new()), Size::new(1100.0, 700.0)),
        other => return Err(format!("--demo knows gallery and prototype, not {other}")),
    };
    let settings = Settings::default();
    let lang = Lang::of(settings.general.language);
    let ui = Ui::new(Driver::Hardware).map_err(|error| error.message())?;
    let hooks = Hooks { closed: Some(Box::new(Ui::quit)), ..Hooks::default() };
    let window = ui.open(Spec::window("Macify UI", size), app, Theme::current(&settings), lang, hooks).map_err(|error| error.message())?;
    ui.on_system_change(move |ui| ui.set_theme(&Theme::current(&settings), lang));
    ui.show(window);
    ui.run();
    Ok(())
}
