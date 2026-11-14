//! Tiling, Hot Corners and Mission Control (PLAN.md phase 7).
//!
//! * `geometry` - zones and tile rectangles (pure, tested)
//! * `corners`  - the Hot Corners dwell machine (pure, tested)
//! * `layout`   - Mission Control's grid (pure, tested)
//! * `mission`, `preview`, `watch` - the Windows side: the overlay with DWM thumbnails, the glass
//!   preview of a tile zone, and the hook that reports window drags.

pub mod corners;
pub mod geometry;
pub mod layout;
pub mod mission;
pub mod preview;
pub mod watch;
