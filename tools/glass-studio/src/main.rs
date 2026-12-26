//! Glass Studio: Macify's own glass (the same shader and UI engine) made of other materials, to choose one by
//! looking at it before it goes into Macify. `cargo run --profile quick -p macify-glass-studio`.

#![windows_subsystem = "windows"]

mod presets;
mod studio;

use std::{cell::Cell, rc::Rc};

use macify_ui::{Hooks, Lang, Material, Spec, Theme, Ui, render::Driver};
use studio::Studio;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ui = Ui::new(Driver::Hardware)?;
    let window = Rc::new(Cell::new(0));
    let app = Studio::new(studio::wallpaper(), true, Some(ui.proxy()), window.clone());
    let spec = Spec { material: Material::Solid, min: studio::MIN, ..Spec::window("Glass Studio", studio::SIZE) };
    let hooks = Hooks { created: Some(Box::new(move |hwnd| window.set(hwnd))), closed: Some(Box::new(Ui::quit)), ..Hooks::default() };
    let id = ui.open(spec, Box::new(app), Theme::new(true, studio::accent()), Lang::Russian, hooks)?;
    ui.show(id);
    ui.run();
    Ok(())
}
