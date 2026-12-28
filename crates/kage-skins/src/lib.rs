//! Skins do Rainmeter no Kage.
//!
//! Este crate não desenha nada e não depende do Windows: lê o INI da skin (com `@include`,
//! variáveis e fórmulas), atualiza as medidas e monta um [`Frame`], a lista de textos, imagens e
//! formas com posição e estilo. O motor do Kage desenha esse frame na GPU.

pub mod bundled;
mod color;
mod draw;
pub mod formula;
pub mod ini;
pub mod moon;
pub mod path;
pub mod rainmeter;
mod skin;
pub mod strftime;
pub mod system;
mod vars;

pub use color::Color;
pub use draw::{
    Align, BackgroundFit, BackgroundImage, Clip, Effect, Frame, ImageItem, Item, LineItem, PathItem, ShapeItem,
    ShapeKind, TextItem, TextStyle,
};
pub use path::Seg;
pub use skin::{Action, DEFAULT_LANGUAGE, InputBox, MouseEvent, OptionKind, Skin, SkinOption, TextMeasurer, parse_actions};
pub use strftime::DateTime;
pub use system::{
    Battery, Demo, Drive, Forecast, Gpu, Info, NoSystem, NowPlaying, Process, SystemProbe, Volume, Weather, WeatherState,
};
pub use vars::Variables;
