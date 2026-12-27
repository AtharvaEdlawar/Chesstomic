use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            "move-icons/best.svg" => Some(include_bytes!("../assets/move-icons/best.svg")),
            "move-icons/excellent.svg" => {
                Some(include_bytes!("../assets/move-icons/excellent.svg"))
            }
            "move-icons/good.svg" => Some(include_bytes!("../assets/move-icons/good.svg")),
            "move-icons/inaccuracy.svg" => {
                Some(include_bytes!("../assets/move-icons/inaccuracy.svg"))
            }
            "move-icons/mistake.svg" => Some(include_bytes!("../assets/move-icons/mistake.svg")),
            "move-icons/miss.svg" => Some(include_bytes!("../assets/move-icons/miss.svg")),
            "move-icons/blunder.svg" => Some(include_bytes!("../assets/move-icons/blunder.svg")),
            "move-icons/book.svg" => Some(include_bytes!("../assets/move-icons/book.svg")),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let names: &[&str] = if path == "move-icons" {
            &[
                "best.svg",
                "excellent.svg",
                "good.svg",
                "inaccuracy.svg",
                "mistake.svg",
                "miss.svg",
                "blunder.svg",
                "book.svg",
            ]
        } else {
            &[]
        };
        Ok(names
            .iter()
            .map(|name| SharedString::from(format!("move-icons/{name}")))
            .collect())
    }
}
