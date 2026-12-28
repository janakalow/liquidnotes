//! LiquidNote's project model. Nothing here knows about screens, PDF engines
//! or operating systems, so it is shared unchanged by every platform.

pub mod container;
pub mod disk;
pub mod export;
pub mod fold;
pub mod format;
pub mod geom;
pub mod library;
pub mod model;
pub mod picture;
pub mod recent;
pub mod recovery;
pub mod search;
pub mod settings;
pub mod store;
pub mod text;
pub mod undo;
pub mod versions;

pub use fold::{FoldLayout, Segment};
pub use format::{Format, Style};
pub use geom::Rect;
pub use library::{Content, Library};
pub use model::*;
pub use picture::Picture;
pub use settings::{LinkColor, Settings};
pub use text::{PageText, TextChar, TextPos};
pub use undo::History;
