//! The toolbar's and the list's icons: version 7's outline pictures (Lucide shapes), each inked
//! with its own two-colour gradient, drawn from SVG so they stay sharp at any screen scale.

use egui::{Image, ImageSource};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    AddUrl,
    Resume,
    Stop,
    StopAll,
    Delete,
    DeleteCompleted,
    Options,
    Batch,
    ScreenRecorder,
    AudioRecorder,
    MediaEditor,
    Browser,
    DragOut,
    Folder,
    FolderOpen,
    Update,
    // File types (the list and the category tree).
    All,
    Compressed,
    Documents,
    Music,
    Programs,
    Video,
    General,
    Unfinished,
    Finished,
    // The media editor's own (drawn in one colour).
    ToolSelect,
    ToolBlade,
    Snap,
    Magnetic,
    Play,
    Pause,
    ToStart,
    ToEnd,
    FrameBack,
    FrameForward,
    Crop,
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    Trash,
    Split,
    // The screen recorder's.
    Area,
    Screen,
    Window,
    Around,
    Webcam,
    Sound,
    Speaker,
    SpeakerOff,
    MicOff,
    Pointer,
    Camera,
    Pencil,
    Menu,
    Close,
    Home,
    Picture,
    Pin,
    Hide,
    Highlighter,
    Line,
    Arrow,
    Box,
    Ellipse,
    Number,
    Letters,
    Eraser,
    Board,
    Copy,
    Back,
    Move,
}

impl Icon {
    fn body(self) -> &'static str {
        match self {
            Icon::AddUrl => r#"<path d="M9.5 2.5h5v7h7v5h-7v7h-5v-7h-7v-5h7z"/>"#,
            Icon::Resume => r#"<circle cx="12" cy="12" r="10"/><path d="M12 7v10"/><path d="m8 13 4 4 4-4"/>"#,
            Icon::Stop => r#"<circle cx="12" cy="12" r="10"/><rect x="8.5" y="8.5" width="7" height="7" rx="1.5"/>"#,
            Icon::StopAll => concat!(
                r#"<path d="M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2"/>"#,
                r#"<path d="M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2"/>"#,
                r#"<path d="M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8"/>"#,
                r#"<path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/>"#,
            ),
            Icon::Delete => concat!(
                r#"<path d="M10 11v6"/><path d="M14 11v6"/>"#,
                r#"<path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/>"#,
                r#"<path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#,
            ),
            Icon::DeleteCompleted => concat!(
                r#"<path d="m9 14 2 2 4-4.5"/>"#,
                r#"<path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/>"#,
                r#"<path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#,
            ),
            Icon::Options => concat!(
                r#"<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/>"#,
                r#"<circle cx="12" cy="12" r="3"/>"#,
            ),
            Icon::Batch => concat!(
                r#"<path d="M20 7h-3a2 2 0 0 1-2-2V2"/><path d="M9 18a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h7l4 4v10a2 2 0 0 1-2 2Z"/>"#,
                r#"<path d="M3 7.6v12.8A1.6 1.6 0 0 0 4.6 22h9.8"/>"#,
            ),
            Icon::ScreenRecorder => concat!(
                r#"<rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/>"#,
                r#"<circle cx="12" cy="10" r="3"/>"#,
            ),
            Icon::AudioRecorder => concat!(
                r#"<path d="M12 19v3"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/>"#,
                r#"<rect x="9" y="2" width="6" height="13" rx="3"/>"#,
            ),
            Icon::MediaEditor => concat!(
                r#"<path d="M20.2 6 3 11l-.9-2.4c-.3-1.1.3-2.2 1.3-2.5l13.5-4c1.1-.3 2.2.3 2.5 1.3Z"/>"#,
                r#"<path d="m6.2 5.3 3.1 3.9"/><path d="m12.4 3.4 3.1 4"/>"#,
                r#"<path d="M3 11h18v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>"#,
            ),
            Icon::Browser => concat!(
                r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/>"#,
                r#"<path d="M2 12h20"/>"#,
            ),
            Icon::DragOut => concat!(
                r#"<path d="M12 2v20"/><path d="m15 19-3 3-3-3"/><path d="m19 9 3 3-3 3"/>"#,
                r#"<path d="M2 12h20"/><path d="m5 9-3 3 3 3"/><path d="m9 5 3-3 3 3"/>"#,
            ),
            Icon::Folder | Icon::All => {
                r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
            }
            Icon::FolderOpen => {
                r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
            }
            Icon::Update => concat!(
                r#"<path d="M12 13v8l-4-4"/><path d="m12 21 4-4"/>"#,
                r#"<path d="M4.393 15.269A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.436 8.284"/>"#,
            ),
            Icon::Compressed => concat!(
                r#"<path d="M10 12v-1"/><path d="M10 18v-2"/><path d="M10 7V6"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>"#,
                r#"<path d="M15.5 22H18a2 2 0 0 0 2-2V7l-5-5H6a2 2 0 0 0-2 2v16a2 2 0 0 0 .274 1.01"/><circle cx="10" cy="20" r="2"/>"#,
            ),
            Icon::Documents => concat!(
                r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>"#,
                r#"<path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#,
            ),
            Icon::Music => r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#,
            Icon::Programs => concat!(
                r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="M10 4v4"/><path d="M2 8h20"/><path d="M6 4v4"/>"#,
            ),
            Icon::Video => r#"<rect x="2" y="4" width="20" height="16" rx="3"/><path d="M10 8.5v7l6-3.5z"/>"#,
            Icon::General => r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>"#,
            Icon::Unfinished => r#"<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>"#,
            Icon::Finished => r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#,
            Icon::ToolSelect => r#"<path d="M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z"/>"#,
            Icon::ToolBlade => r#"<circle cx="6" cy="6" r="3"/><path d="M8.12 8.12 12 12"/><path d="M20 4 8.12 15.88"/><circle cx="6" cy="18" r="3"/><path d="M14.8 14.8 20 20"/>"#,
            Icon::Snap => r#"<path d="m6 15-4-4 6.75-6.77a7.79 7.79 0 0 1 11 11L13 22l-4-4 6.39-6.36a2.14 2.14 0 0 0-3-3L6 15"/><path d="m5 8 4 4"/><path d="m12 15 4 4"/>"#,
            Icon::Magnetic => r#"<path d="M2 12h6"/><path d="M22 12h-6"/><path d="M12 2v2"/><path d="M12 8v2"/><path d="M12 14v2"/><path d="M12 20v2"/><path d="m19 9-3 3 3 3"/><path d="m5 15 3-3-3-3"/>"#,
            Icon::Play => r#"<path d="M6 4.5v15a1 1 0 0 0 1.5.86l12.5-7.5a1 1 0 0 0 0-1.72L7.5 3.64A1 1 0 0 0 6 4.5z"/>"#,
            Icon::Pause => r#"<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>"#,
            Icon::ToStart => r#"<path d="M18 19 9 12l9-7z"/><path d="M5 19V5"/>"#,
            Icon::ToEnd => r#"<path d="m6 5 9 7-9 7z"/><path d="M19 5v14"/>"#,
            Icon::FrameBack => r#"<path d="m15 18-6-6 6-6"/>"#,
            Icon::FrameForward => r#"<path d="m9 18 6-6-6-6"/>"#,
            Icon::Crop => r#"<path d="M6 2v14a2 2 0 0 0 2 2h14"/><path d="M18 22V8a2 2 0 0 0-2-2H2"/>"#,
            Icon::Undo => r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>"#,
            Icon::Redo => r#"<path d="m15 14 5-5-5-5"/><path d="M20 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13"/>"#,
            Icon::ZoomIn => r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.35-4.35"/><path d="M11 8v6"/><path d="M8 11h6"/>"#,
            Icon::ZoomOut => r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.35-4.35"/><path d="M8 11h6"/>"#,
            Icon::ZoomFit => r#"<path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/>"#,
            Icon::Trash => r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#,
            Icon::Split => r#"<path d="M8 19H5c-1 0-2-1-2-2V7c0-1 1-2 2-2h3"/><path d="M16 5h3c1 0 2 1 2 2v10c0 1-1 2-2 2h-3"/><path d="M12 4v16"/>"#,
            Icon::Area => r#"<path d="M5 3a2 2 0 0 0-2 2"/><path d="M19 3a2 2 0 0 1 2 2"/><path d="M21 19a2 2 0 0 1-2 2"/><path d="M5 21a2 2 0 0 1-2-2"/><path d="M9 3h1"/><path d="M9 21h1"/><path d="M14 3h1"/><path d="M14 21h1"/><path d="M3 9v1"/><path d="M21 9v1"/><path d="M3 14v1"/><path d="M21 14v1"/>"#,
            Icon::Screen => r#"<rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/>"#,
            Icon::Window => r#"<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M2 9h20"/><path d="M5.5 6.5h.01"/><path d="M8.5 6.5h.01"/>"#,
            Icon::Around => r#"<path d="M12.034 12.681a.498.498 0 0 1 .647-.647l9 3.5a.5.5 0 0 1-.033.943l-3.444 1.068a1 1 0 0 0-.66.66l-1.067 3.443a.5.5 0 0 1-.943.033z"/><path d="M5 3a2 2 0 0 0-2 2"/><path d="M19 3a2 2 0 0 1 2 2"/><path d="M5 21a2 2 0 0 1-2-2"/><path d="M9 3h1"/><path d="M9 21h2"/><path d="M14 3h1"/><path d="M3 9v1"/><path d="M21 9v2"/><path d="M3 14v1"/>"#,
            Icon::Webcam => r#"<circle cx="12" cy="10" r="8"/><circle cx="12" cy="10" r="3"/><path d="M7 22h10"/><path d="M12 22v-4"/>"#,
            Icon::Sound => r#"<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>"#,
            Icon::Speaker => r#"<path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/><path d="M19.364 18.364a9 9 0 0 0 0-12.728"/>"#,
            Icon::SpeakerOff => r#"<path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="m22 9-6 6"/><path d="m16 9 6 6"/>"#,
            Icon::MicOff => r#"<path d="m2 2 20 20"/><path d="M18.89 13.23A7 7 0 0 0 19 12v-2"/><path d="M5 10v2a7 7 0 0 0 12 5"/><path d="M15 9.34V5a3 3 0 0 0-5.68-1.33"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12"/><path d="M12 19v3"/>"#,
            Icon::Pointer => r#"<path d="M14 4.1 12 6"/><path d="m5.1 8-2.9-.8"/><path d="m6 12-1.9 2"/><path d="M7.2 2.2 8 5.1"/><path d="M9.037 9.69a.498.498 0 0 1 .653-.653l11 4.5a.5.5 0 0 1-.074.949l-4.349 1.041a1 1 0 0 0-.74.739l-1.04 4.35a.5.5 0 0 1-.95.074z"/>"#,
            Icon::Camera => r#"<path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3z"/><circle cx="12" cy="13" r="3"/>"#,
            Icon::Pencil => r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#,
            Icon::Menu => r#"<path d="M4 6h16"/><path d="M4 12h16"/><path d="M4 18h16"/>"#,
            Icon::Close => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
            Icon::Home => r#"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
            Icon::Picture => r#"<rect width="18" height="18" x="3" y="3" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#,
            Icon::Pin => r#"<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"#,
            Icon::Hide => r#"<path d="m18 15-6-6-6 6"/>"#,
            Icon::Highlighter => r#"<path d="m9 11-6 6v3h9l3-3"/><path d="m22 12-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4"/>"#,
            Icon::Line => r#"<path d="M4 20 20 4"/>"#,
            Icon::Arrow => r#"<path d="M5 19 19 5"/><path d="M9 5h10v10"/>"#,
            Icon::Box => r#"<rect x="3" y="5" width="18" height="14" rx="1"/>"#,
            Icon::Ellipse => r#"<ellipse cx="12" cy="12" rx="10" ry="7.5"/>"#,
            Icon::Number => r#"<circle cx="12" cy="12" r="10"/><path d="M9.8 8.6 12.4 7v10"/>"#,
            Icon::Letters => r#"<path d="M4 7V4h16v3"/><path d="M9 20h6"/><path d="M12 4v16"/>"#,
            Icon::Eraser => r#"<path d="m7 21-4.3-4.3c-1-1-1-2.5 0-3.4l9.6-9.6c1-1 2.5-1 3.4 0l5.6 5.6c1 1 1 2.5 0 3.4L13 21"/><path d="M22 21H7"/><path d="m5 11 9 9"/>"#,
            Icon::Board => r#"<path d="M2 3h20"/><path d="M21 3v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V3"/><path d="m7 21 5-5 5 5"/>"#,
            Icon::Copy => r#"<rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#,
            Icon::Move => r#"<path d="M12 2v20"/><path d="m15 19-3 3-3-3"/><path d="m19 9 3 3-3 3"/><path d="M2 12h20"/><path d="m5 9-3 3 3 3"/><path d="m9 5 3-3 3 3"/>"#,
            Icon::Back => r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#,
        }
    }

    fn gradient(self) -> (&'static str, &'static str) {
        match self {
            Icon::AddUrl => ("#3fae6a", "#2f8fa0"),
            Icon::Resume => ("#3d8ee6", "#2bb3a3"),
            Icon::Stop | Icon::StopAll => ("#e0a020", "#d0602a"),
            Icon::Delete => ("#e05a5a", "#b03a6a"),
            Icon::DeleteCompleted => ("#df6a9c", "#8180c0"),
            Icon::Options => ("#5b6fd6", "#8a5fd0"),
            Icon::Batch => ("#3d8ee6", "#5b6fd6"),
            Icon::ScreenRecorder => ("#f06a6a", "#c04a8a"),
            Icon::AudioRecorder => ("#4fc3a1", "#2f8fcf"),
            Icon::MediaEditor => ("#f5a623", "#d9661c"),
            Icon::Browser => ("#2f7fcf", "#3fa864"),
            Icon::DragOut => ("#f5a623", "#d9661c"),
            Icon::Folder | Icon::FolderOpen | Icon::All => ("#e6a817", "#c77a12"),
            Icon::Update => ("#2bb3a3", "#3d8ee6"),
            Icon::Compressed => ("#c77a12", "#8a5fd0"),
            Icon::Documents => ("#2f7fcf", "#5b6fd6"),
            Icon::Music => ("#d05f9a", "#8a5fd0"),
            Icon::Programs => ("#3d8ee6", "#2bb3a3"),
            Icon::Video => ("#df6a9c", "#b07ad9"),
            Icon::General => ("#7a8794", "#56616c"),
            Icon::Unfinished => ("#e0a020", "#d0602a"),
            Icon::Finished => ("#3fa864", "#2f7fcf"),
            _ => ("#7a8794", "#56616c"),
        }
    }

    fn svg(self, a: &str, b: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="url(#g)" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="2" y1="2" x2="22" y2="22"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient></defs>{}</svg>"#,
            self.body()
        )
    }

    /// As SVG in one colour ("#rrggbb"), for the recorder's own windows.
    pub fn drawn(self, ink: &str) -> String {
        self.svg(ink, ink)
    }

    /// Drawn with a gradient from `a` to `b`, each made once.
    fn inked(self, a: &str, b: &str) -> Image<'static> {
        use std::cell::RefCell;
        use std::collections::HashMap;
        type Made = HashMap<(Icon, String), ImageSource<'static>>;
        thread_local! {
            static MADE: RefCell<Made> = RefCell::default();
        }
        let source = MADE.with(|m| {
            m.borrow_mut()
                .entry((self, format!("{a}{b}")))
                .or_insert_with(|| {
                    let uri = format!("bytes://md/{self:?}-{}{}.svg", &a[1..], &b[1..]);
                    ImageSource::Bytes { uri: uri.into(), bytes: egui::load::Bytes::Shared(self.svg(a, b).into_bytes().into()) }
                })
                .clone()
        });
        Image::new(source)
    }

    /// In its own colours, or greyed as the theme greys.
    pub fn image(self, enabled: bool) -> Image<'static> {
        if enabled {
            let (a, b) = self.gradient();
            self.inked(a, b)
        } else {
            // The settled theme's grey: while one fades to another a new picture a frame would pile up.
            self.plain(crate::ui::theme::target().disabled)
        }
    }

    /// In one colour.
    pub fn plain(self, c: egui::Color32) -> Image<'static> {
        let ink = format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        self.inked(&ink, &ink)
    }

    pub fn of_category(c: crate::util::Category) -> Icon {
        use crate::util::Category;
        match c {
            Category::Compressed => Icon::Compressed,
            Category::Documents => Icon::Documents,
            Category::Music => Icon::Music,
            Category::Programs => Icon::Programs,
            Category::Video => Icon::Video,
            Category::Other => Icon::General,
        }
    }
}
