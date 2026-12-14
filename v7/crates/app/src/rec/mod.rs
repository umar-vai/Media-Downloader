//! Media Downloader's own recorders, written in Rust (version 6 had them in Python).

pub mod audio;

pub mod audiowin;
#[allow(unsafe_code)] // the screens' list (EnumDisplayMonitors)
pub mod screen;
#[allow(unsafe_code)] // the area picker's own Win32 window
pub mod pick;
pub mod screenwin;
pub mod editor;
pub mod editorwin;
