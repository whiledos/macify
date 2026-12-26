//! The materials to choose from, and the sliders that change them.

use macify_glass::material::{MACIFY, Material, PLAIN};

pub const PRESETS: [(&str, Material); 12] = [
    ("Сейчас", MACIFY),
    ("Из macOS 27", PLAIN),
    ("Твоё", Material { magnify: -0.22, volume: 0.6, lens: 1.4, lens_width: 1.4, dispersion: 0.34, frost: 0.16, body: 0.5, rim: 0.95, rim_width: 1.56, shadow: 1.35, ..PLAIN }),
    ("Чистое", Material { lens: 0.8, dispersion: 0.02, frost: -2.6, body: 0.15, saturation: 0.9, rim: 1.1, shadow: 0.7, ..PLAIN }),
    ("Выпуклое", Material { magnify: 0.16, volume: 0.6, lens: 1.4, lens_width: 1.4, frost: -1.4, body: 0.5, rim: 1.2, rim_width: 1.5, shadow: 1.4, ..PLAIN }),
    ("Вогнутое", Material { magnify: -0.16, volume: -0.75, lens: -0.9, lens_width: 1.3, frost: -1.4, body: 0.5, rim: 0.7, shadow: 0.3, ..PLAIN }),
    ("Радужное", Material { iridescence: 0.7, lens: 1.2, dispersion: 0.35, frost: -1.6, body: 0.4, rim: 1.2, rim_width: 1.4, ..PLAIN }),
    ("Капля", Material { magnify: 0.24, volume: 0.35, lens: 2.0, lens_width: 1.7, frost: -3.0, body: 0.0, saturation: 1.05, rim: 1.4, rim_width: 2.0, shadow: 1.2, ..PLAIN }),
    ("Призма", Material { lens: 1.8, lens_width: 1.2, dispersion: 0.95, frost: -2.4, body: 0.2, saturation: 1.1, rim: 1.1, ..PLAIN }),
    ("Толстое", Material { volume: 0.25, lens: 2.6, lens_width: 0.9, frost: -1.6, body: 0.5, rim: 1.5, rim_width: 2.6, shadow: 1.4, ..PLAIN }),
    ("Матовое", Material { lens: 0.7, frost: 1.8, body: 1.5, rim: 0.7, ..PLAIN }),
    ("Лёд", Material { volume: 0.3, iridescence: 0.14, dispersion: 0.15, frost: 0.5, body: 1.6, saturation: 0.45, rim: 1.7, rim_width: 2.0, ..PLAIN }),
];

pub struct Knob {
    pub id: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub value: fn(&mut Material) -> &mut f32,
}

pub const KNOBS: [Knob; 12] = [
    Knob { id: "magnify", label: "Вогнутое ↔ выпуклое", min: -0.4, max: 0.4, value: |m| &mut m.magnify },
    Knob { id: "volume", label: "Объём: внутрь ↔ наружу", min: -1.0, max: 1.0, value: |m| &mut m.volume },
    Knob { id: "lens", label: "Преломление края", min: -3.0, max: 3.0, value: |m| &mut m.lens },
    Knob { id: "lens-width", label: "Ширина преломления", min: 0.2, max: 3.0, value: |m| &mut m.lens_width },
    Knob { id: "iridescence", label: "Радуга", min: 0.0, max: 1.0, value: |m| &mut m.iridescence },
    Knob { id: "dispersion", label: "Цветные края", min: 0.0, max: 1.2, value: |m| &mut m.dispersion },
    Knob { id: "frost", label: "Чистое ↔ матовое", min: -3.0, max: 3.0, value: |m| &mut m.frost },
    Knob { id: "body", label: "Плотность", min: 0.0, max: 3.0, value: |m| &mut m.body },
    Knob { id: "saturation", label: "Насыщенность", min: 0.0, max: 2.0, value: |m| &mut m.saturation },
    Knob { id: "rim", label: "Блик", min: 0.0, max: 3.0, value: |m| &mut m.rim },
    Knob { id: "rim-width", label: "Толщина блика", min: 0.5, max: 5.0, value: |m| &mut m.rim_width },
    Knob { id: "shadow", label: "Тень", min: 0.0, max: 3.0, value: |m| &mut m.shadow },
];
