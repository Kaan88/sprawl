//! Sprawl's map with no window, shared by the WinUI front end (`crates/sprawl`) and the port
//! (`crates/sprawl-next`): the Direct3D 11 renderer (`gpu`), the treemap and city scene
//! (`scene`), the galaxy (`galaxy`), the other 17 views (`views`), the file-type and risk
//! colours (`paint`), what is laid out for a frame (`tiles`) and the scan panel's model (`hud`).
//!
//! The code was moved here from `crates/sprawl` with its tests, bodies unchanged but for
//! visibility and imports; where a function of the WinUI front end mixed the map's rules with
//! XAML, the rules came here and the front end calls them. The renderer makes its own device
//! and a composition swap chain; who shows that swap chain (a XAML `SwapChainPanel`, a
//! DirectComposition visual) is the front end's business.
//!
//! Deliberately not here: anything of a window (XAML, the toolkit), the History panel's state
//! (`sprawl_shell::history_logic`), and the Advisor's report (the front ends hand its lens
//! codes in).

pub mod galaxy;
pub mod gpu;
pub mod hud;
pub mod paint;
pub mod scene;
pub mod tiles;
pub mod views;
