//! justCNC engine: geometry, toolpaths, simulation and G-code.
//! Units are mm and mm/min. Z = 0 is the top of the blank, X0 Y0 its lower left corner.
pub mod app;
pub mod gcode;
pub mod grid;
pub mod lang;
pub mod listing;
pub mod mesh;
pub mod ops;
pub mod player;
pub mod project;
pub mod settings;
pub mod sim;
pub mod tool;
pub mod vcarve;
pub mod vector;
pub mod view;
pub mod worker;

pub type P2 = [f64; 2];
pub type P3 = [f64; 3];
