//! Daedalus Plain: the platform with no plugins at all. It is not a product. It is
//! built and started with every check, so the core can never come to need an edition:
//! a new edition starts from here and adds its own plugins.

use daedalus_ui::ext::Product;
use egui::Color32;

fn main() {
    let product = Product {
        name: "Daedalus Plain",
        folder: "Plain1.0",
        version: env!("CARGO_PKG_VERSION"),
        releases: "",
        about: "The Daedalus Platform alone: text, Git, the Terminal, no languages.",
        accent: Color32::from_rgb(0x8a, 0x8f, 0x98),
        tile: include_bytes!("../../../assets/brand/symbol.svg"),
        tile_small: include_bytes!("../../../assets/brand/symbol-small.svg"),
        plugins: Vec::new(),
    };
    if let Err(e) = daedalus_ui::launch(product) {
        eprintln!("Daedalus Plain did not start: {e}");
        std::process::exit(1);
    }
}
